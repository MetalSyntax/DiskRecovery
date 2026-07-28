use crate::disk::{parse_disk_info, parse_disk_list, DiskInfo};
use anyhow::{anyhow, Context, Result};
use std::fs::{File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::process::Command;
use std::sync::mpsc::Sender;

const MIB: u64 = 1024 * 1024;
/// Cubre el MBR protector + cabecera GPT primaria + hasta 128 entradas de partición.
const HEAD_WIPE_MIB: u64 = 40;
/// Cubre la cabecera GPT de respaldo al final del disco.
const TAIL_WIPE_MIB: u64 = 8;
/// Tamaño de cada escritura de ceros: suficientemente grande para no ser
/// lento, suficientemente pequeño para reportar progreso con granularidad.
const CHUNK_BYTES: u64 = MIB;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartitionScheme {
    Gpt,
    Mbr,
}

impl PartitionScheme {
    pub fn diskutil_arg(&self) -> &'static str {
        match self {
            PartitionScheme::Gpt => "GPT",
            PartitionScheme::Mbr => "MBR",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            PartitionScheme::Gpt => "GPT (GUID Partition Table)",
            PartitionScheme::Mbr => "MBR (Master Boot Record)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormatOption {
    ExFat,
    Fat32,
    MacOsExtendedJournaled,
}

impl FormatOption {
    pub fn diskutil_name(&self) -> &'static str {
        match self {
            FormatOption::ExFat => "ExFAT",
            FormatOption::Fat32 => "MS-DOS FAT32",
            FormatOption::MacOsExtendedJournaled => "Journaled HFS+",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            FormatOption::ExFat => "ExFAT (recomendado, compatible Mac/Win)",
            FormatOption::Fat32 => "FAT32 (máxima compatibilidad, límite 4GB/archivo)",
            FormatOption::MacOsExtendedJournaled => "Mac OS Extended journaled (solo macOS)",
        }
    }
}

/// Formatos ofrecidos según el esquema de particiones elegido. MBR se
/// restringe a formatos ampliamente compatibles (uso típico: discos
/// legacy o compartidos con Windows); HFS+ queda reservado a GPT.
pub fn formats_for_scheme(scheme: PartitionScheme) -> Vec<FormatOption> {
    match scheme {
        PartitionScheme::Gpt => vec![
            FormatOption::ExFat,
            FormatOption::MacOsExtendedJournaled,
            FormatOption::Fat32,
        ],
        PartitionScheme::Mbr => vec![FormatOption::ExFat, FormatOption::Fat32],
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommandOutput {
    pub success: bool,
    pub command_line: String,
    pub stdout: String,
    pub stderr: String,
}

/// Aviso de progreso emitido durante una operación larga. `total == 0`
/// significa "indeterminado" (no hay una magnitud de bytes que reportar,
/// p.ej. mientras `diskutil` formatea): la UI debe mostrar un spinner con
/// el tiempo transcurrido en vez de una barra con porcentaje.
#[derive(Debug, Clone)]
pub struct ProgressUpdate {
    pub stage: String,
    pub current: u64,
    pub total: u64,
}

/// Extremo emisor de progreso. Envolver el `Sender` permite pasar
/// `ProgressSink::none()` en pruebas o llamadas que no necesitan reportar
/// nada, sin tener que ramificar la lógica de negocio con `Option`.
#[derive(Clone, Default)]
pub struct ProgressSink(Option<Sender<ProgressUpdate>>);

impl ProgressSink {
    pub fn new(sender: Sender<ProgressUpdate>) -> Self {
        ProgressSink(Some(sender))
    }

    /// Sumidero que descarta el progreso: útil en pruebas o llamadas que no
    /// necesitan reportar nada a una UI.
    #[allow(dead_code)]
    pub fn none() -> Self {
        ProgressSink(None)
    }

    pub fn report(&self, stage: impl Into<String>, current: u64, total: u64) {
        if let Some(tx) = &self.0 {
            let _ = tx.send(ProgressUpdate {
                stage: stage.into(),
                current,
                total,
            });
        }
    }
}

/// Plan de "wipe rápido": qué rangos de bytes poner a cero para invalidar
/// la tabla de particiones sin reescribir el disco completo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuickWipePlan {
    pub head_mib: u64,
    pub tail_seek_mib: u64,
    pub tail_mib: u64,
}

impl QuickWipePlan {
    pub fn total_bytes(&self) -> u64 {
        (self.head_mib + self.tail_mib) * MIB
    }
}

pub fn compute_quick_wipe_plan(size_bytes: u64) -> QuickWipePlan {
    let size_mib = size_bytes / MIB;
    if size_mib <= HEAD_WIPE_MIB + TAIL_WIPE_MIB {
        // Disco minúsculo: lo cubrimos entero con la "cabecera".
        return QuickWipePlan {
            head_mib: size_mib,
            tail_seek_mib: 0,
            tail_mib: 0,
        };
    }
    QuickWipePlan {
        head_mib: HEAD_WIPE_MIB,
        tail_seek_mib: size_mib - TAIL_WIPE_MIB,
        tail_mib: TAIL_WIPE_MIB,
    }
}

pub fn raw_device_path(identifier: &str) -> String {
    format!("/dev/r{identifier}")
}

pub fn build_unmount_args(identifier: &str) -> Vec<String> {
    vec!["unmountDisk".to_string(), identifier.to_string()]
}

pub fn build_erase_disk_args(
    scheme: PartitionScheme,
    format: FormatOption,
    volume_name: &str,
    identifier: &str,
) -> Vec<String> {
    vec![
        "eraseDisk".to_string(),
        format.diskutil_name().to_string(),
        volume_name.to_string(),
        scheme.diskutil_arg().to_string(),
        identifier.to_string(),
    ]
}

/// Pone a cero cabecera y (si aplica) cola del disco/archivo en `path`,
/// reportando progreso real en bytes a través de `progress`. Separada de
/// `RealExecutor::quick_wipe` para poder probarla contra un archivo común
/// en vez de un dispositivo de bloque real.
pub fn write_zero_regions(path: &str, plan: QuickWipePlan, progress: &ProgressSink) -> Result<u64> {
    let total = plan.total_bytes();
    let mut file = OpenOptions::new()
        .write(true)
        .open(path)
        .with_context(|| format!("no se pudo abrir {path} para escritura (¿faltan privilegios de root? usa sudo)"))?;

    let chunk = vec![0u8; CHUNK_BYTES as usize];
    let mut done: u64 = 0;

    let head_stage = "Borrando cabecera (MBR protector + GPT primario)";
    progress.report(head_stage, done, total);
    write_zero_span(
        &mut file,
        plan.head_mib * MIB,
        &chunk,
        &mut done,
        total,
        head_stage,
        progress,
    )?;

    if plan.tail_mib > 0 {
        file.seek(SeekFrom::Start(plan.tail_seek_mib * MIB))
            .with_context(|| format!("no se pudo posicionar al final de {path}"))?;
        let tail_stage = "Borrando respaldo de la tabla de particiones (final del disco)";
        progress.report(tail_stage, done, total);
        write_zero_span(
            &mut file,
            plan.tail_mib * MIB,
            &chunk,
            &mut done,
            total,
            tail_stage,
            progress,
        )?;
    }

    // Llegar aquí solo significa que los bytes ya se encolaron en el SO.
    // sync_all() fuerza al kernel a confirmar que quedaron físicamente en
    // el disco: en un disco con sectores dañados, ESTE es el paso que
    // puede colgarse (mismo bloqueo a nivel de kernel que un `diskutil
    // unmountDisk`), con la barra ya en 100% pero la operación sin
    // terminar de verdad. Reportamos la etapa para que quede claro.
    progress.report(
        "Sincronizando con el disco (fsync)... puede tardar si el disco falla",
        total,
        total,
    );
    file.sync_all().ok();
    progress.report("Wipe completado", total, total);
    Ok(total)
}

/// Pone a cero el disco COMPLETO, a diferencia de `write_zero_regions` (que
/// solo toca cabecera/cola). Forzar una escritura en cada sector hace que,
/// si el firmware del disco encuentra uno que no puede escribir de forma
/// fiable, lo reasigne a un sector de repuesto — siempre que aún le queden
/// sectores de repuesto disponibles. Esto NO "repara" sectores cuando ya no
/// hay repuestos, ni arregla fallos mecánicos (cabezal, motor).
pub fn write_zero_full_disk(path: &str, total_bytes: u64, progress: &ProgressSink) -> Result<u64> {
    let mut file = OpenOptions::new()
        .write(true)
        .open(path)
        .with_context(|| format!("no se pudo abrir {path} para escritura (¿faltan privilegios de root? usa sudo)"))?;

    let chunk = vec![0u8; CHUNK_BYTES as usize];
    let mut done: u64 = 0;
    let stage = "Escribiendo ceros en todo el disco (forzando reasignación de sectores dañados)";
    progress.report(stage, done, total_bytes);
    write_zero_span(&mut file, total_bytes, &chunk, &mut done, total_bytes, stage, progress)?;

    // Mismo matiz que en el wipe rápido: llegar al 100% solo significa que
    // los bytes ya se encolaron; fsync es el paso que puede colgarse si el
    // disco falla al confirmar la escritura de verdad.
    progress.report(
        "Sincronizando con el disco (fsync)... puede tardar si el disco falla",
        total_bytes,
        total_bytes,
    );
    file.sync_all().ok();
    progress.report("Barrido completo terminado", total_bytes, total_bytes);
    Ok(total_bytes)
}

fn write_zero_span(
    file: &mut File,
    mut remaining: u64,
    chunk: &[u8],
    done: &mut u64,
    total: u64,
    stage: &str,
    progress: &ProgressSink,
) -> Result<()> {
    while remaining > 0 {
        let n = remaining.min(chunk.len() as u64) as usize;
        file.write_all(&chunk[..n])
            .context("error escribiendo ceros en el disco")?;
        remaining -= n as u64;
        *done += n as u64;
        progress.report(stage, *done, total);
    }
    Ok(())
}

pub trait DiskExecutor {
    fn list_whole_disks(&self) -> Result<Vec<DiskInfo>>;
    fn boot_disk_identifier(&self) -> Result<String>;
    fn unmount_disk(&self, identifier: &str) -> Result<CommandOutput>;
    fn erase_disk(
        &self,
        identifier: &str,
        scheme: PartitionScheme,
        format: FormatOption,
        volume_name: &str,
        progress: &ProgressSink,
    ) -> Result<CommandOutput>;
    fn quick_wipe(&self, identifier: &str, size_bytes: u64, progress: &ProgressSink) -> Result<CommandOutput>;
    /// Operación de solo lectura: no modifica el disco. Combina el
    /// `SMARTStatus` que ya reporta `diskutil info` con los atributos SMART
    /// detallados de `smartctl` (sectores reasignados/pendientes) cuando
    /// smartmontools está instalado.
    fn smart_check(&self, identifier: &str) -> Result<CommandOutput>;
    /// Pone a cero el disco completo (a diferencia de `quick_wipe`, que solo
    /// toca cabecera/cola) para forzar al firmware a intentar reasignar
    /// sectores dañados a la zona de repuesto, si aún le queda.
    fn full_zero_wipe(&self, identifier: &str, size_bytes: u64, progress: &ProgressSink) -> Result<CommandOutput>;
}

pub struct RealExecutor {
    pub dry_run: bool,
}

impl RealExecutor {
    pub fn new(dry_run: bool) -> Self {
        Self { dry_run }
    }

    fn run(&self, program: &str, args: &[String]) -> Result<CommandOutput> {
        let command_line = format!("{program} {}", args.join(" "));
        if self.dry_run {
            return Ok(CommandOutput {
                success: true,
                command_line: command_line.clone(),
                stdout: format!("[SIMULACIÓN] no se ejecutó: {command_line}"),
                stderr: String::new(),
            });
        }
        let output = Command::new(program)
            .args(args)
            .output()
            .with_context(|| format!("no se pudo ejecutar: {command_line}"))?;
        Ok(CommandOutput {
            success: output.status.success(),
            command_line,
            stdout: String::from_utf8_lossy(&output.stdout).to_string(),
            stderr: String::from_utf8_lossy(&output.stderr).to_string(),
        })
    }
}

impl DiskExecutor for RealExecutor {
    fn list_whole_disks(&self) -> Result<Vec<DiskInfo>> {
        let list_output = Command::new("diskutil")
            .args(["list", "-plist"])
            .output()
            .context("no se pudo ejecutar 'diskutil list -plist'")?;
        if !list_output.status.success() {
            return Err(anyhow!(
                "'diskutil list -plist' falló: {}",
                String::from_utf8_lossy(&list_output.stderr)
            ));
        }
        let parsed = parse_disk_list(&list_output.stdout).context("no se pudo parsear el plist de diskutil list")?;

        let mut disks = Vec::new();
        for identifier in parsed.whole_disks {
            let info_output = Command::new("diskutil")
                .args(["info", "-plist", &identifier])
                .output()
                .with_context(|| format!("no se pudo ejecutar 'diskutil info -plist {identifier}'"))?;
            if !info_output.status.success() {
                continue;
            }
            if let Ok(info) = parse_disk_info(&info_output.stdout) {
                disks.push(info);
            }
        }
        Ok(disks)
    }

    fn boot_disk_identifier(&self) -> Result<String> {
        let output = Command::new("diskutil")
            .args(["info", "-plist", "/"])
            .output()
            .context("no se pudo ejecutar 'diskutil info -plist /'")?;
        let info = parse_disk_info(&output.stdout).context("no se pudo parsear el disco de arranque")?;
        if info.parent_whole_disk.is_empty() {
            return Err(anyhow!("no se pudo determinar el disco de arranque"));
        }
        Ok(info.parent_whole_disk)
    }

    fn unmount_disk(&self, identifier: &str) -> Result<CommandOutput> {
        self.run("diskutil", &build_unmount_args(identifier))
    }

    fn erase_disk(
        &self,
        identifier: &str,
        scheme: PartitionScheme,
        format: FormatOption,
        volume_name: &str,
        progress: &ProgressSink,
    ) -> Result<CommandOutput> {
        // diskutil no expone un porcentaje de avance para eraseDisk, así que
        // reportamos progreso "indeterminado" (total = 0) por etapas: la UI
        // muestra un spinner + tiempo transcurrido en vez de una barra falsa.
        progress.report("Paso 1/2: Desmontando disco", 0, 0);
        self.unmount_disk(identifier)?;

        progress.report(
            format!(
                "Paso 2/2: Formateando como {} ({})",
                scheme.label(),
                format.diskutil_name()
            ),
            0,
            0,
        );
        let result = self.run(
            "diskutil",
            &build_erase_disk_args(scheme, format, volume_name, identifier),
        )?;
        progress.report("Formateo completado", 0, 0);
        Ok(result)
    }

    fn quick_wipe(&self, identifier: &str, size_bytes: u64, progress: &ProgressSink) -> Result<CommandOutput> {
        self.unmount_disk(identifier)?;
        let plan = compute_quick_wipe_plan(size_bytes);
        let raw = raw_device_path(identifier);

        if self.dry_run {
            progress.report("Simulación: wipe completado", plan.total_bytes(), plan.total_bytes());
            return Ok(CommandOutput {
                success: true,
                command_line: format!("[SIMULACIÓN] escribiría {} bytes de ceros en {raw}", plan.total_bytes()),
                stdout: "No se ejecutó ninguna escritura real (--dry-run).".to_string(),
                stderr: String::new(),
            });
        }

        let total = write_zero_regions(&raw, plan, progress)?;
        Ok(CommandOutput {
            success: true,
            command_line: format!("escribir ceros -> {raw}"),
            stdout: format!(
                "Se escribieron {total} bytes de ceros en {raw} (cabecera + respaldo de la tabla de particiones)."
            ),
            stderr: String::new(),
        })
    }

    fn smart_check(&self, identifier: &str) -> Result<CommandOutput> {
        if self.dry_run {
            return Ok(CommandOutput {
                success: true,
                command_line: format!(
                    "[SIMULACIÓN] no se ejecutó: diskutil info {identifier} / smartctl -a /dev/{identifier}"
                ),
                stdout: "No se ejecutó ningún chequeo real (--dry-run).".to_string(),
                stderr: String::new(),
            });
        }

        let diskutil_out = self.run("diskutil", &["info".to_string(), identifier.to_string()])?;
        let smartctl_target = format!("/dev/{identifier}");
        let mut stdout = format!("=== diskutil info {identifier} ===\n{}\n", diskutil_out.stdout);
        match Command::new("smartctl").args(["-a", &smartctl_target]).output() {
            Ok(o) => {
                stdout.push_str(&format!(
                    "\n=== smartctl -a {smartctl_target} ===\n{}",
                    String::from_utf8_lossy(&o.stdout)
                ));
                if !o.stderr.is_empty() {
                    stdout.push_str(&format!("\n{}", String::from_utf8_lossy(&o.stderr)));
                }
            }
            Err(_) => stdout.push_str(
                "\n(smartctl no está instalado: instala smartmontools con 'brew install smartmontools' \
                 para ver atributos SMART detallados como sectores reasignados/pendientes. \
                 Sin él, solo se muestra el SMARTStatus resumido de diskutil.)",
            ),
        }

        Ok(CommandOutput {
            success: diskutil_out.success,
            command_line: format!("diskutil info {identifier} && smartctl -a {smartctl_target}"),
            stdout,
            stderr: diskutil_out.stderr,
        })
    }

    fn full_zero_wipe(&self, identifier: &str, size_bytes: u64, progress: &ProgressSink) -> Result<CommandOutput> {
        self.unmount_disk(identifier)?;
        let raw = raw_device_path(identifier);

        if self.dry_run {
            progress.report("Simulación: barrido completo terminado", size_bytes, size_bytes);
            return Ok(CommandOutput {
                success: true,
                command_line: format!("[SIMULACIÓN] escribiría {size_bytes} bytes de ceros en {raw}"),
                stdout: "No se ejecutó ninguna escritura real (--dry-run).".to_string(),
                stderr: String::new(),
            });
        }

        let total = write_zero_full_disk(&raw, size_bytes, progress)?;
        Ok(CommandOutput {
            success: true,
            command_line: format!("escribir ceros (disco completo) -> {raw}"),
            stdout: format!(
                "Se escribieron {total} bytes de ceros en {raw}. Si el disco tenía sectores de repuesto \
                 disponibles, este paso pudo forzar su reasignación. Ejecuta el chequeo SMART para \
                 confirmarlo (busca 'Reallocated_Sector_Ct' / 'Current_Pending_Sector'); si ya no hay \
                 repuestos o el fallo es mecánico, esto no lo arregla."
            ),
            stderr: String::new(),
        })
    }
}

/// Comprueba si el proceso corre como root, requisito para escribir en
/// dispositivos de disco crudo (`/dev/rdiskN`) durante el wipe rápido.
pub fn is_root() -> bool {
    Command::new("id")
        .arg("-u")
        .output()
        .ok()
        .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<u32>().ok())
        .map(|uid| uid == 0)
        .unwrap_or(false)
}

/// Executor en memoria para pruebas unitarias: no toca hardware real,
/// registra qué se hubiera llamado y permite fijar resultados/errores.
#[cfg(test)]
pub mod testing {
    use super::*;
    use std::cell::RefCell;

    #[derive(Debug, Clone)]
    pub enum Call {
        ListWholeDisks,
        BootDiskIdentifier,
        UnmountDisk(String),
        EraseDisk {
            identifier: String,
            scheme: PartitionScheme,
            format: FormatOption,
            volume_name: String,
        },
        QuickWipe {
            identifier: String,
            size_bytes: u64,
        },
        SmartCheck {
            identifier: String,
        },
        FullWipe {
            identifier: String,
            size_bytes: u64,
        },
    }

    pub struct MockExecutor {
        pub disks: Vec<DiskInfo>,
        pub boot_disk: String,
        pub calls: RefCell<Vec<Call>>,
        pub fail_next: RefCell<bool>,
    }

    impl MockExecutor {
        pub fn new(disks: Vec<DiskInfo>, boot_disk: &str) -> Self {
            Self {
                disks,
                boot_disk: boot_disk.to_string(),
                calls: RefCell::new(Vec::new()),
                fail_next: RefCell::new(false),
            }
        }

        pub fn calls(&self) -> Vec<Call> {
            self.calls.borrow().clone()
        }
    }

    impl DiskExecutor for MockExecutor {
        fn list_whole_disks(&self) -> Result<Vec<DiskInfo>> {
            self.calls.borrow_mut().push(Call::ListWholeDisks);
            Ok(self.disks.clone())
        }

        fn boot_disk_identifier(&self) -> Result<String> {
            self.calls.borrow_mut().push(Call::BootDiskIdentifier);
            Ok(self.boot_disk.clone())
        }

        fn unmount_disk(&self, identifier: &str) -> Result<CommandOutput> {
            self.calls.borrow_mut().push(Call::UnmountDisk(identifier.to_string()));
            Ok(CommandOutput {
                success: true,
                command_line: format!("diskutil unmountDisk {identifier}"),
                stdout: "Unmount OK".to_string(),
                stderr: String::new(),
            })
        }

        fn erase_disk(
            &self,
            identifier: &str,
            scheme: PartitionScheme,
            format: FormatOption,
            volume_name: &str,
            _progress: &ProgressSink,
        ) -> Result<CommandOutput> {
            self.calls.borrow_mut().push(Call::EraseDisk {
                identifier: identifier.to_string(),
                scheme,
                format,
                volume_name: volume_name.to_string(),
            });
            if *self.fail_next.borrow() {
                return Ok(CommandOutput {
                    success: false,
                    command_line: "diskutil eraseDisk ...".to_string(),
                    stdout: String::new(),
                    stderr: "simulated failure".to_string(),
                });
            }
            Ok(CommandOutput {
                success: true,
                command_line: format!(
                    "diskutil eraseDisk {} {} {} {}",
                    format.diskutil_name(),
                    volume_name,
                    scheme.diskutil_arg(),
                    identifier
                ),
                stdout: "Erase OK".to_string(),
                stderr: String::new(),
            })
        }

        fn quick_wipe(&self, identifier: &str, size_bytes: u64, _progress: &ProgressSink) -> Result<CommandOutput> {
            self.calls.borrow_mut().push(Call::QuickWipe {
                identifier: identifier.to_string(),
                size_bytes,
            });
            if *self.fail_next.borrow() {
                return Ok(CommandOutput {
                    success: false,
                    command_line: "dd ...".to_string(),
                    stdout: String::new(),
                    stderr: "simulated failure".to_string(),
                });
            }
            Ok(CommandOutput {
                success: true,
                command_line: "dd if=/dev/zero ...".to_string(),
                stdout: "Wipe OK".to_string(),
                stderr: String::new(),
            })
        }

        fn smart_check(&self, identifier: &str) -> Result<CommandOutput> {
            self.calls.borrow_mut().push(Call::SmartCheck {
                identifier: identifier.to_string(),
            });
            if *self.fail_next.borrow() {
                return Ok(CommandOutput {
                    success: false,
                    command_line: "diskutil info ... && smartctl ...".to_string(),
                    stdout: String::new(),
                    stderr: "simulated failure".to_string(),
                });
            }
            Ok(CommandOutput {
                success: true,
                command_line: format!("diskutil info {identifier} && smartctl -a /dev/{identifier}"),
                stdout: "SMART OK".to_string(),
                stderr: String::new(),
            })
        }

        fn full_zero_wipe(&self, identifier: &str, size_bytes: u64, _progress: &ProgressSink) -> Result<CommandOutput> {
            self.calls.borrow_mut().push(Call::FullWipe {
                identifier: identifier.to_string(),
                size_bytes,
            });
            if *self.fail_next.borrow() {
                return Ok(CommandOutput {
                    success: false,
                    command_line: "dd if=/dev/zero (full) ...".to_string(),
                    stdout: String::new(),
                    stderr: "simulated failure".to_string(),
                });
            }
            Ok(CommandOutput {
                success: true,
                command_line: "dd if=/dev/zero (full) ...".to_string(),
                stdout: "Full wipe OK".to_string(),
                stderr: String::new(),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::sync::mpsc::channel;

    #[test]
    fn erase_disk_args_for_gpt_exfat() {
        let args = build_erase_disk_args(PartitionScheme::Gpt, FormatOption::ExFat, "TOSHIBA", "disk4");
        assert_eq!(args, vec!["eraseDisk", "ExFAT", "TOSHIBA", "GPT", "disk4"]);
    }

    #[test]
    fn erase_disk_args_for_mbr_fat32() {
        let args = build_erase_disk_args(PartitionScheme::Mbr, FormatOption::Fat32, "OLDDISK", "disk4");
        assert_eq!(args, vec!["eraseDisk", "MS-DOS FAT32", "OLDDISK", "MBR", "disk4"]);
    }

    #[test]
    fn mbr_scheme_excludes_hfs_plus() {
        let formats = formats_for_scheme(PartitionScheme::Mbr);
        assert!(!formats.contains(&FormatOption::MacOsExtendedJournaled));
    }

    #[test]
    fn gpt_scheme_includes_hfs_plus() {
        let formats = formats_for_scheme(PartitionScheme::Gpt);
        assert!(formats.contains(&FormatOption::MacOsExtendedJournaled));
    }

    #[test]
    fn quick_wipe_plan_for_320gb_disk() {
        let plan = compute_quick_wipe_plan(320_072_933_376);
        assert_eq!(plan.head_mib, HEAD_WIPE_MIB);
        assert_eq!(plan.tail_mib, TAIL_WIPE_MIB);
        let size_mib = 320_072_933_376 / MIB;
        assert_eq!(plan.tail_seek_mib, size_mib - TAIL_WIPE_MIB);
        assert!(plan.tail_seek_mib > plan.head_mib);
        assert_eq!(plan.total_bytes(), (HEAD_WIPE_MIB + TAIL_WIPE_MIB) * MIB);
    }

    #[test]
    fn quick_wipe_plan_for_tiny_disk_covers_whole_disk() {
        let tiny_bytes = 10 * MIB; // menor que HEAD+TAIL
        let plan = compute_quick_wipe_plan(tiny_bytes);
        assert_eq!(plan.head_mib, 10);
        assert_eq!(plan.tail_mib, 0);
        assert_eq!(plan.tail_seek_mib, 0);
        assert_eq!(plan.total_bytes(), 10 * MIB);
    }

    #[test]
    fn raw_device_path_prefixes_r() {
        assert_eq!(raw_device_path("disk4"), "/dev/rdisk4");
    }

    #[test]
    fn dry_run_executor_does_not_touch_real_commands() {
        let executor = RealExecutor::new(true);
        let result = executor
            .erase_disk(
                "disk99",
                PartitionScheme::Gpt,
                FormatOption::ExFat,
                "TEST",
                &ProgressSink::none(),
            )
            .unwrap();
        assert!(result.success);
        assert!(result.stdout.contains("SIMULACIÓN"));
    }

    #[test]
    fn dry_run_quick_wipe_reports_instant_completion_without_touching_disk() {
        let executor = RealExecutor::new(true);
        let (tx, rx) = channel();
        let sink = ProgressSink::new(tx);
        let result = executor.quick_wipe("disk99", 320_072_933_376, &sink).unwrap();
        assert!(result.success);
        let updates: Vec<_> = rx.try_iter().collect();
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].current, updates[0].total);
    }

    #[test]
    fn dry_run_full_zero_wipe_reports_instant_completion_without_touching_disk() {
        let executor = RealExecutor::new(true);
        let (tx, rx) = channel();
        let sink = ProgressSink::new(tx);
        let result = executor.full_zero_wipe("disk99", 320_072_933_376, &sink).unwrap();
        assert!(result.success);
        let updates: Vec<_> = rx.try_iter().collect();
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].current, updates[0].total);
    }

    #[test]
    fn dry_run_smart_check_does_not_run_smartctl() {
        let executor = RealExecutor::new(true);
        let result = executor.smart_check("disk99").unwrap();
        assert!(result.success);
        assert!(result.stdout.contains("dry-run") || result.stdout.contains("no se ejecutó"));
    }

    /// A diferencia de `write_zero_regions` (solo cabecera/cola), esta pasada
    /// debe dejar el archivo entero a cero.
    #[test]
    fn write_zero_full_disk_zeroes_the_whole_file() {
        let size_mib = 20u64;
        let pattern = vec![0xCDu8; (size_mib * MIB) as usize];

        let mut tmp = tempfile::NamedTempFile::new().unwrap();
        tmp.write_all(&pattern).unwrap();
        tmp.flush().unwrap();
        let path = tmp.path().to_str().unwrap().to_string();

        let total_bytes = size_mib * MIB;
        let (tx, rx) = channel();
        let sink = ProgressSink::new(tx);
        let written = write_zero_full_disk(&path, total_bytes, &sink).unwrap();
        assert_eq!(written, total_bytes);

        let mut buf = Vec::new();
        File::open(&path).unwrap().read_to_end(&mut buf).unwrap();
        assert!(buf.iter().all(|b| *b == 0), "el disco completo debe quedar a cero");

        let updates: Vec<_> = rx.try_iter().collect();
        assert!(
            updates.windows(2).all(|w| w[0].current <= w[1].current),
            "el progreso no debe retroceder"
        );
        assert_eq!(updates.last().unwrap().current, total_bytes);
        assert!(updates.iter().any(|u| u.stage.contains("Sincronizando")));
    }

    #[test]
    fn mock_executor_records_unmount_calls() {
        use testing::{Call, MockExecutor};
        let mock = MockExecutor::new(Vec::new(), "disk0");
        mock.unmount_disk("disk4").unwrap();
        let calls = mock.calls();
        assert!(matches!(&calls[0], Call::UnmountDisk(id) if id == "disk4"));
    }

    /// Zonas de un disco de 100MiB simuladas con un archivo normal: la
    /// cabecera y la cola deben quedar a cero; el medio, intacto.
    #[test]
    fn write_zero_regions_only_touches_head_and_tail() {
        let size_mib = 100u64;
        let pattern = vec![0xABu8; (size_mib * MIB) as usize];

        let mut tmp = tempfile::NamedTempFile::new().unwrap();
        tmp.write_all(&pattern).unwrap();
        tmp.flush().unwrap();
        let path = tmp.path().to_str().unwrap().to_string();

        let plan = compute_quick_wipe_plan(size_mib * MIB);
        let (tx, rx) = channel();
        let sink = ProgressSink::new(tx);
        let total = write_zero_regions(&path, plan, &sink).unwrap();
        assert_eq!(total, plan.total_bytes());

        let mut buf = Vec::new();
        File::open(&path).unwrap().read_to_end(&mut buf).unwrap();

        let head_end = (plan.head_mib * MIB) as usize;
        assert!(
            buf[0..head_end].iter().all(|b| *b == 0),
            "la cabecera debe quedar a cero"
        );

        let middle = head_end + 10;
        assert_eq!(buf[middle], 0xAB, "el medio del disco no debe tocarse");

        let tail_start = (plan.tail_seek_mib * MIB) as usize;
        assert!(
            buf[tail_start..].iter().all(|b| *b == 0),
            "la cola (respaldo GPT) debe quedar a cero"
        );

        let updates: Vec<_> = rx.try_iter().collect();
        assert!(!updates.is_empty());
        assert!(
            updates.windows(2).all(|w| w[0].current <= w[1].current),
            "el progreso no debe retroceder"
        );
        assert_eq!(updates.last().unwrap().current, plan.total_bytes());
        assert_eq!(updates.last().unwrap().total, plan.total_bytes());
    }

    #[test]
    fn write_zero_regions_reports_stage_labels_for_head_and_tail() {
        let size_mib = 100u64;
        let mut tmp = tempfile::NamedTempFile::new().unwrap();
        tmp.write_all(&vec![0u8; (size_mib * MIB) as usize]).unwrap();
        tmp.flush().unwrap();
        let path = tmp.path().to_str().unwrap().to_string();

        let plan = compute_quick_wipe_plan(size_mib * MIB);
        let (tx, rx) = channel();
        let sink = ProgressSink::new(tx);
        write_zero_regions(&path, plan, &sink).unwrap();

        let updates: Vec<_> = rx.try_iter().collect();
        assert!(updates.iter().any(|u| u.stage.contains("cabecera")));
        assert!(updates.iter().any(|u| u.stage.contains("respaldo")));

        // Debe existir una etapa explícita de sincronización ANTES del
        // "Wipe completado" final: es el paso que puede colgarse en un
        // disco con sectores dañados, incluso con el 100% ya alcanzado.
        let sync_index = updates.iter().position(|u| u.stage.contains("Sincronizando"));
        let done_index = updates.iter().position(|u| u.stage == "Wipe completado");
        assert!(
            sync_index.is_some(),
            "falta la etapa de sincronización antes de terminar"
        );
        assert!(
            sync_index.unwrap() < done_index.unwrap(),
            "sincronizar debe reportarse antes de completar"
        );
        assert_eq!(updates[sync_index.unwrap()].current, plan.total_bytes());
    }
}
