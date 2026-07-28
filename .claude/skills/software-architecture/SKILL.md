---
name: software-architecture
description: Arquitectura en capas de DiskRecovery (disk/executor/safety/app/ui/main), reglas de dependencia entre módulos, y cómo documentar decisiones de arquitectura (ADR) al escalar la herramienta. Úsala antes de decidir en qué archivo/módulo va código nuevo, o al evaluar una dependencia nueva.
---

# Arquitectura de software de DiskRecovery

Seis módulos, cada uno con una única razón para cambiar, y una dirección de dependencia estricta.
Escalar la herramienta significa añadir dentro de esta forma, no romperla.

## Los seis módulos y su regla de dependencia

```
main.rs   → cablea todo: terminal, hilos, CLI (clap), bucle de eventos
   ↓ depende de
ui.rs     → renderiza `App` con ratatui (sin I/O, sin hilos)
   ↓ depende de
app.rs    → máquina de estados (`Screen`, `App`, `PendingAction`); pura, sin terminal
   ↓ depende de
safety.rs → reglas de negocio de seguridad (disco protegido, confirmación)
   ↓ depende de
executor.rs → trait `DiskExecutor` + `RealExecutor` (I/O real) + `testing::MockExecutor`
   ↓ depende de
disk.rs   → modelo de datos `DiskInfo` + parseo de `plist`
```

**Regla dura: la dependencia solo va hacia abajo.** `disk.rs` no sabe que `app.rs` existe;
`executor.rs` no importa `ui`; `app.rs` nunca hace `use crossterm` ni `use ratatui`. Si te
encuentras necesitando importar `ui.rs` desde `app.rs` (o `crossterm` desde `app.rs`), es una señal
de que la lógica pertenece en `main.rs` (cableado), no en la máquina de estados.

## Por qué existe cada frontera (y qué proteger al escalar)

- **`disk.rs` es el único lugar que sabe de `plist`.** Si `diskutil` empieza a exponer un campo
  nuevo, el cambio es: añadir el campo a `DiskInfo` con `#[serde(default)]` (nunca sin default —
  distintas versiones de macOS omiten claves) + una prueba de parseo con fixture. Nada fuera de
  `disk.rs` debería tocar bytes de plist directamente.
- **`executor.rs` es el único lugar que sabe ejecutar procesos o escribir bytes.** Es la frontera
  que hace todo lo demás testeable sin hardware (ver [[testing-strategy]]). Una funcionalidad nueva
  que "necesita llamar a un comando" siempre entra por un método nuevo del trait `DiskExecutor`,
  nunca por un `Command::new` suelto en `app.rs`/`main.rs`.
- **`safety.rs` es el único lugar con reglas de "qué está permitido".** Si se añade una regla nueva
  (p. ej. "no permitir formatear un disco montado como `/System/Volumes/Data`", o "bloquear discos
  de red"), va aquí como función pura `fn is_x_protected(...) -> bool`, testeada igual que
  `is_protected_disk`. `app.rs` la consume, no la reimplementa.
- **`app.rs` es el único lugar con transiciones de pantalla.** Toda la lógica de "qué pantalla sigue
  a cuál" vive en los métodos de `App` (`open_disk_actions`, `try_confirm`, `go_back`, etc.), nunca
  en `main.rs::handle_key` (que solo traduce teclas a llamadas a `App`) ni en `ui.rs` (que solo lee
  `app.screen` para decidir qué dibujar).
- **`ui.rs` nunca decide lógica de negocio.** Si te encuentras escribiendo un `if` en `ui.rs` que
  cambia el comportamiento de la app (no solo su apariencia), esa decisión debería vivir en `app.rs`
  y exponerse como un campo/método que `ui.rs` simplemente lee.

## Añadir una dependencia nueva (Cargo.toml)

Antes de añadir una crate:
1. ¿Resuelve algo que ya hace `std` razonablemente bien? (KISS, ver [[rust-clean-code]]) — el
   proyecto ya evita esto: no hay crate de logging, de async runtime, ni de CLI-menu cuando
   `ratatui`+`crossterm` bastan.
2. ¿Es mantenida y tiene pocas dependencias transitivas? Revisa `cargo tree` antes de añadirla —
   una TUI de disco no necesita un árbol de dependencias grande.
3. Actualiza `Cargo.lock` junto con `Cargo.toml` en el mismo commit, y corre `cargo test` +
   `cargo build --release` antes de dar por terminado el cambio.

## Documentar decisiones de arquitectura (ADR)

Para decisiones no obvias (p. ej. "por qué zero-fill y no TRIM/secure-erase", "por qué hilos +
`mpsc::channel` y no `async`/`tokio`", "por qué plist y no parsear texto de `diskutil list`"), añade
un ADR corto en `docs/adr/NNNN-titulo-corto.md` con: contexto, decisión, consecuencias. No hace
falta un ADR para cada función — solo para decisiones que alguien podría razonablemente querer
revertir sin conocer el motivo original (p. ej. la elección de hilos sobre async ya está justificada
implícitamente en el código de `main.rs`, pero un ADR explícito evita que alguien lo "arregle"
migrando a `tokio` sin entender por qué no hacía falta).

Ver también [[rust-clean-code]] (principios dentro de cada capa) y [[testing-strategy]] (cómo cada
capa se prueba de forma aislada gracias a esta arquitectura).
