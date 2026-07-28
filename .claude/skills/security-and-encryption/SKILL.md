---
name: security-and-encryption
description: Prácticas de seguridad para una herramienta que escribe a bajo nivel en dispositivos de bloque — protección del disco de arranque, confirmación explícita, borrado seguro vs. cifrado, y firma/notarización de binarios para distribución. Úsala antes de añadir cualquier acción que escriba en disco, ejecute un comando nuevo, o antes de publicar un release.
---

# Seguridad en una herramienta de borrado de bajo nivel

DiskRecovery ejecuta operaciones **irreversibles** sobre dispositivos de bloque (`/dev/rdiskN`) con
privilegios root. El modelo de amenaza principal no es "atacante externo" sino **error humano**
(borrar el disco equivocado) y **integridad del binario que se distribuye**. Esta skill cubre ambos.

## Guardas de seguridad ya existentes (no las debilites)

- **Disco de arranque siempre protegido**: `safety::is_protected_disk` + `filter_selectable_disks`
  (safety.rs) excluyen el disco de arranque de la lista seleccionable *antes* de que llegue a la UI.
  Cualquier fuente nueva de discos (p. ej. listar volúmenes de red, discos APFS anidados) debe pasar
  por este mismo filtro, no uno nuevo.
- **Confirmación por identificador exacto, no s/n**: `safety::confirmation_matches` exige teclear
  `disk4` literal (case-sensitive, solo recorta espacios). Cualquier acción destructiva nueva debe
  reutilizar esta función — no inventes una confirmación "más simple" para una acción "menos
  peligrosa": todo lo que escribe en el dispositivo crudo es igual de irreversible.
  Ver también [[tui-design-system]] para el patrón de pantalla de confirmación.
- **`--dry-run` cubre el 100% de las acciones**: cada método de `RealExecutor` (executor.rs) tiene
  una rama `if self.dry_run` que no toca hardware. Una acción nueva que no soporte `--dry-run` es un
  bug de seguridad, no un detalle menor — el modo simulación es la forma principal de practicar sin
  riesgo (ver README).
- **Root solo cuando hace falta**: `main.rs` exige privilegios (`executor::is_root()`) únicamente
  fuera de `--dry-run`. No subas ese chequeo más arriba (rompería la exploración segura) ni lo quites
  (rompería la escritura real en `/dev/rdiskN`).

## Borrado seguro vs. cifrado: qué aplica aquí

- **`quick_wipe`/`full_zero_wipe` son borrado por sobrescritura (zero-fill)**, no cifrado. Ceros en
  cabecera/cola invalidan la tabla de particiones; ceros en el disco completo fuerzan reasignación de
  sectores dañados (ver comentarios en `executor.rs::write_zero_full_disk`). Esto **no** es un
  "secure erase" certificado (no cumple NIST 800-88 purge) ni recupera discos con fallo mecánico —
  si se documenta como tal en README o UI, debe quedar igual de explícito que ahora.
- **Si en el futuro se añade cifrado** (p. ej. ofrecer FileVault/APFS encriptado al formatear, o un
  modo "wipe criptográfico" que sobrescribe con datos aleatorios en vez de ceros):
  - Usa un generador de números aleatorios criptográficamente seguro (`rand::rngs::OsRng` o
    equivalente), nunca un PRNG determinista, para el patrón de sobrescritura.
  - Si se maneja una passphrase de cifrado (p. ej. para habilitar FileVault vía `diskutil`), nunca la
    guardes en el `CommandOutput` que se muestra en pantalla ni en logs — estos ya se imprimen tal
    cual en `draw_result` (ui.rs).
  - Cualquier flag `--encrypt`/passphrase debe pasarse a `diskutil`/procesos hijos como argumento de
    proceso o variable de entorno de vida corta, nunca embebida en un string que se loguee.
- **Checksums, no cifrado, para verificar integridad del wipe**: el chequeo SMART ya existente
  (`smart_check`) es la forma correcta de verificar que un `full_zero_wipe` realmente reasignó
  sectores (`Reallocated_Sector_Ct`) — no necesita cifrado, necesita lectura de atributos SMART antes
  y después, como ya documenta el README.

## Ejecución de comandos externos

- **Nunca construyas un comando con `sh -c "..."` ni interpolación de string** para pasar a
  `Command`. Todo el código actual usa `Command::new(program).args(&[...])` con argumentos como
  `Vec<String>` separados (ver `build_erase_disk_args`, `build_unmount_args`) — esto evita inyección
  de shell incluso si un campo viniera de datos externos (nombre de volumen, identificador de disco).
  Mantén ese patrón para cualquier comando nuevo (`smartctl`, `diskutil`, o futuras herramientas).
- **Sanea nombres derivados de datos externos** antes de usarlos como argumento sensible: ver
  `default_volume_name` (app.rs), que filtra a alfanumérico y trunca a 11 caracteres el nombre de
  volumen derivado de `MediaName` (un campo que reporta el firmware del disco, no controlado por
  esta app). Cualquier dato nuevo que venga de `diskutil info -plist` y se use como argumento de
  comando debe pasar por un saneo similar antes de interpolarse.

## Distribución segura del binario (release / FOSS)

- **Firma y notarización de Apple** para el `.app`/binario distribuido en GitHub Releases: sin
  firma, Gatekeeper bloqueará la app en máquinas de terceros con un mensaje de "desarrollador no
  identificado". Como proyecto FOSS sin cuenta de desarrollador pagada, documenta claramente en el
  README cómo abrir la app pese al aviso de Gatekeeper (clic derecho → Abrir, o
  `xattr -d com.apple.quarantine`), en vez de pedir a los usuarios que desactiven Gatekeeper global.
- **Checksums del release**: publica el SHA-256 del `.zip`/`.app` en cada GitHub Release (ver
  [[release-distribution]]) para que quien lo descargue pueda verificar que no fue alterado en
  tránsito o en un mirror.
- **`Cargo.lock` committeado** (ya lo está): fija versiones exactas de dependencias — no lo borres
  del repo ni lo pongas en `.gitignore`; es lo que da builds reproducibles para un binario que la
  gente ejecuta como root.
