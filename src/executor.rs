use crate::disk::{parse_disk_info, parse_disk_list, DiskInfo};
use anyhow::{anyhow, Context, Result};
use std::process::Command;

const MIB: u64 = 1024 * 1024;
/// Cubre el MBR protector + cabecera GPT primaria + hasta 128 entradas de partición.
const HEAD_WIPE_MIB: u64 = 40;
/// Cubre la cabecera GPT de respaldo al final del disco.
const TAIL_WIPE_MIB: u64 = 8;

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

/// Plan de "wipe rápido": qué rangos de bytes poner a cero para invalidar
/// la tabla de particiones sin reescribir el disco completo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuickWipePlan {
    pub head_mib: u64,
    pub tail_seek_mib: u64,
    pub tail_mib: u64,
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

pub fn build_quick_wipe_dd_args(identifier: &str, plan: QuickWipePlan) -> Vec<Vec<String>> {
    let raw = raw_device_path(identifier);
    let mut calls = vec![vec![
        "if=/dev/zero".to_string(),
        format!("of={raw}"),
        "bs=1m".to_string(),
        format!("count={}", plan.head_mib),
    ]];
    if plan.tail_mib > 0 {
        calls.push(vec![
            "if=/dev/zero".to_string(),
            format!("of={raw}"),
            "bs=1m".to_string(),
            format!("seek={}", plan.tail_seek_mib),
            format!("count={}", plan.tail_mib),
        ]);
    }
    calls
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
    ) -> Result<CommandOutput>;
    fn quick_wipe(&self, identifier: &str, size_bytes: u64) -> Result<CommandOutput>;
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
    ) -> Result<CommandOutput> {
        self.unmount_disk(identifier)?;
        self.run(
            "diskutil",
            &build_erase_disk_args(scheme, format, volume_name, identifier),
        )
    }

    fn quick_wipe(&self, identifier: &str, size_bytes: u64) -> Result<CommandOutput> {
        self.unmount_disk(identifier)?;
        let plan = compute_quick_wipe_plan(size_bytes);
        let mut combined = CommandOutput {
            success: true,
            command_line: String::new(),
            stdout: String::new(),
            stderr: String::new(),
        };
        for args in build_quick_wipe_dd_args(identifier, plan) {
            let result = self.run("dd", &args)?;
            combined.success &= result.success;
            combined.command_line.push_str(&result.command_line);
            combined.command_line.push('\n');
            combined.stdout.push_str(&result.stdout);
            combined.stdout.push('\n');
            combined.stderr.push_str(&result.stderr);
            combined.stderr.push('\n');
            if !result.success {
                break;
            }
        }
        Ok(combined)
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
        QuickWipe { identifier: String, size_bytes: u64 },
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
                command_line: format!("diskutil eraseDisk {} {} {} {}", format.diskutil_name(), volume_name, scheme.diskutil_arg(), identifier),
                stdout: "Erase OK".to_string(),
                stderr: String::new(),
            })
        }

        fn quick_wipe(&self, identifier: &str, size_bytes: u64) -> Result<CommandOutput> {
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn erase_disk_args_for_gpt_exfat() {
        let args = build_erase_disk_args(PartitionScheme::Gpt, FormatOption::ExFat, "TOSHIBA", "disk4");
        assert_eq!(args, vec!["eraseDisk", "ExFAT", "TOSHIBA", "GPT", "disk4"]);
    }

    #[test]
    fn erase_disk_args_for_mbr_fat32() {
        let args = build_erase_disk_args(PartitionScheme::Mbr, FormatOption::Fat32, "OLDDISK", "disk4");
        assert_eq!(
            args,
            vec!["eraseDisk", "MS-DOS FAT32", "OLDDISK", "MBR", "disk4"]
        );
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
    }

    #[test]
    fn quick_wipe_plan_for_tiny_disk_covers_whole_disk() {
        let tiny_bytes = 10 * MIB; // menor que HEAD+TAIL
        let plan = compute_quick_wipe_plan(tiny_bytes);
        assert_eq!(plan.head_mib, 10);
        assert_eq!(plan.tail_mib, 0);
        assert_eq!(plan.tail_seek_mib, 0);
    }

    #[test]
    fn quick_wipe_dd_args_produce_two_calls_for_normal_disk() {
        let plan = compute_quick_wipe_plan(320_072_933_376);
        let calls = build_quick_wipe_dd_args("disk4", plan);
        assert_eq!(calls.len(), 2);
        assert!(calls[0].contains(&"of=/dev/rdisk4".to_string()));
        assert!(calls[0].contains(&format!("count={HEAD_WIPE_MIB}")));
        assert!(calls[1].iter().any(|a| a.starts_with("seek=")));
    }

    #[test]
    fn quick_wipe_dd_args_single_call_for_tiny_disk() {
        let plan = compute_quick_wipe_plan(5 * MIB);
        let calls = build_quick_wipe_dd_args("disk9", plan);
        assert_eq!(calls.len(), 1);
    }

    #[test]
    fn raw_device_path_prefixes_r() {
        assert_eq!(raw_device_path("disk4"), "/dev/rdisk4");
    }

    #[test]
    fn mock_executor_records_unmount_calls() {
        use testing::{Call, MockExecutor};
        let mock = MockExecutor::new(Vec::new(), "disk0");
        mock.unmount_disk("disk4").unwrap();
        let calls = mock.calls();
        assert!(matches!(&calls[0], Call::UnmountDisk(id) if id == "disk4"));
    }

    #[test]
    fn dry_run_executor_does_not_touch_real_commands() {
        let executor = RealExecutor::new(true);
        let result = executor
            .erase_disk("disk99", PartitionScheme::Gpt, FormatOption::ExFat, "TEST")
            .unwrap();
        assert!(result.success);
        assert!(result.stdout.contains("SIMULACIÓN"));
    }
}
