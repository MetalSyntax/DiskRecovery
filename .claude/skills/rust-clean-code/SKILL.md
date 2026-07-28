---
name: rust-clean-code
description: Clean code, KISS y SOLID aplicados a este proyecto Rust (DiskRecovery). Úsala antes de añadir una función, módulo o abstracción nueva, o al revisar si un cambio "se siente" demasiado complicado para lo que hace.
---

# Clean code, KISS y SOLID en DiskRecovery

DiskRecovery es una TUI Rust pequeña (~2500 líneas) con una separación de capas ya establecida
(`disk` → `executor` → `safety`/`app` → `ui` → `main`). Esta skill resume cómo mantener ese nivel
de simplicidad al escalar la herramienta, no cómo introducir patrones nuevos.

## Principios que ya sigue el código (mantenerlos)

- **KISS por defecto**: funciones puras y pequeñas (`compute_quick_wipe_plan`, `confirmation_matches`,
  `format_duration_secs`) en vez de clases con estado oculto. Antes de añadir una abstracción
  (trait, builder, generic), pregúntate si una función libre ya resuelve el problema.
- **Un trait, una responsabilidad**: `DiskExecutor` (src/executor.rs) es la única frontera de I/O
  real (procesos, dispositivos de bloque). Todo lo demás (`app.rs`, `safety.rs`, `ui.rs`) es lógica
  pura sobre datos, sin llamar a `Command::new` ni tocar el filesystem directamente. Si necesitas
  ejecutar algo nuevo contra el sistema, añade un método al trait — no llames a `std::process::Command`
  desde `app.rs` o `ui.rs`.
- **Sin comentarios que expliquen el "qué"**: los nombres ya dicen qué hace una función
  (`looks_like_target_toshiba`, `filter_selectable_disks`). Los comentarios existentes explican
  el "por qué" no obvio (p. ej. por qué `fsync` puede colgarse, por qué MBR excluye HFS+). Sigue
  ese patrón: si el comentario solo repite el nombre de la función, bórralo.
- **Sin flags de compatibilidad hacia atrás**: no hay `#[deprecated]` ni ramas "legacy" — cuando
  cambia una firma, se actualiza en todos los call sites (compilador de por medio).

## SOLID, en términos concretos de este código

- **S (responsabilidad única)**: `disk.rs` = parseo de datos; `safety.rs` = reglas de negocio de
  seguridad; `app.rs` = máquina de estados; `ui.rs` = render; `executor.rs` = I/O real vs. simulada.
  Una función nueva debe encajar en una sola de estas capas. Si no encaja, probablemente falta una
  capa nueva (o la función hace dos cosas).
- **O (abierto/cerrado)**: para añadir una acción nueva (p. ej. "borrado seguro con verificación"),
  añade una variante a `PendingAction` (app.rs) + un método al trait `DiskExecutor` + su rama en
  `execute_pending_action` — no bifurques la lógica existente con `if action_type == "nuevo"`.
- **L (sustitución de Liskov)**: `MockExecutor` (executor.rs, `#[cfg(test)] pub mod testing`) debe
  seguir siendo intercambiable 1:1 con `RealExecutor` sin que el código de `app.rs` sepa cuál es
  cuál. Si una acción nueva necesita comportarse diferente en tests, hazlo en el mock, no con
  parámetros extra en el trait.
- **I (segregación de interfaces)**: si una acción nueva no aplica a todos los discos (p. ej. solo
  discos SSD), no fuerces un método más en `DiskExecutor` que la mayoría implementa como no-op;
  considera un trait aparte.
- **D (inversión de dependencias)**: `app.rs` depende de `dyn DiskExecutor`, nunca de
  `RealExecutor` directamente (ver `execute_pending_action(executor: &dyn DiskExecutor, ...)`).
  Cualquier función nueva que ejecute una acción debe recibir el trait, no el tipo concreto.

## Antes de añadir código nuevo, pregúntate

1. ¿Ya existe una función pura que hace el 80% de esto? (revisa `disk.rs`/`safety.rs`/`executor.rs`
   antes de escribir una nueva).
2. ¿Esta lógica necesita tocar hardware/procesos? Si sí, va en `executor.rs` detrás del trait.
   Si no, es una función pura testeable sin mocks.
3. ¿La función tiene más de un "y" en su nombre implícito? (p. ej. "desmonta y formatea y reporta")
   — si es así, probablemente deba dividirse como ya hace `erase_disk` (desmontar, luego formatear,
   reportando progreso en cada paso).

Ver también [[testing-strategy]] (cómo testear cada capa) y [[software-architecture]] (por qué la
frontera está donde está).
