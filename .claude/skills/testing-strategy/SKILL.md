---
name: testing-strategy
description: Estrategia de pruebas unitarias para DiskRecovery (mocking del executor, pruebas de render con TestBackend, pruebas de la máquina de estados). Úsala al añadir una funcionalidad nueva para decidir qué nivel de prueba escribir, o al revisar cobertura antes de un PR.
---

# Estrategia de pruebas en DiskRecovery

El proyecto usa `cargo test` con **cero mocks de librerías externas**: en su lugar, el trait
`DiskExecutor` (src/executor.rs) es el único punto de I/O real, y `testing::MockExecutor` lo
sustituye en pruebas. Esto permite testear toda la lógica de negocio (parseo, seguridad, máquina
de estados, render) sin tocar disco ni ejecutar `diskutil`/`dd` de verdad.

## Las cuatro capas de prueba (y dónde viven)

1. **Funciones puras de dominio** (`disk.rs`, `safety.rs`, `executor.rs` fuera del trait): pruebas
   directas input → output. Ejemplo: `compute_quick_wipe_plan`, `confirmation_matches`,
   `looks_like_target_toshiba`. Sin async, sin mocks, sin `Instant::now()` real cuando se pueda evitar.
2. **Efectos de I/O simulados con `MockExecutor`**: cuando la lógica llama al trait `DiskExecutor`
   (p. ej. `execute_pending_action` en app.rs), usa `MockExecutor::new(disks, boot_disk)` y verifica
   `.calls()` para confirmar qué se hubiera ejecutado, con qué argumentos exactos.
3. **Máquina de estados de la UI (`app.rs`, `main.rs::handle_key`)**: pruebas de transición de
   pantalla puras sobre `App`, sin terminal real. `App::new(true)` + helpers `make_disk(...)` +
   aserciones sobre `app.screen`.
4. **Render (`ui.rs`)**: `ratatui::backend::TestBackend` + `Terminal::new(backend)` para dibujar en
   memoria y aserciones de texto plano sobre el buffer (ver `render()` helper en `ui.rs::tests`).
   Sirve para detectar pánics de layout y confirmar que un texto/etiqueta clave aparece en pantalla,
   **no** para pixel-perfect testing — no hace falta comparar buffers completos.

## Reglas concretas

- **Nunca ejecutes `diskutil`/`dd`/`smartctl` reales en un test.** Todo lo que toque hardware pasa
  por `DiskExecutor`; en tests, siempre `MockExecutor` o `RealExecutor::new(true)` (dry-run).
- **Toda escritura de bytes a disco (`write_zero_regions`, `write_zero_full_disk`) se prueba contra
  un `tempfile::NamedTempFile`**, nunca contra un dispositivo real, y siempre verificando: (a) las
  zonas que debían tocarse quedaron a cero, (b) las zonas que NO debían tocarse quedaron intactas,
  (c) el progreso reportado es monótono creciente y termina en el total.
- **Toda acción destructiva nueva necesita al menos 2 pruebas**: una que confirme que
  `execute_pending_action` llama al método correcto del executor con los argumentos correctos, y
  otra de seguridad (¿la confirmación la protege? ¿el disco de arranque queda excluido?).
- **Cuando añadas una pantalla nueva a `Screen` (app.rs)**, añade: (a) una prueba de transición
  hacia/desde esa pantalla en `app::tests`, (b) una prueba de render en `ui::tests` que confirme que
  no hace panic y que muestra el texto esperado, (c) si acepta teclas, una prueba en
  `main.rs::tests::handle_key`.
- **Antes de mandar una tarea por "terminada", corre `cargo test`** (no basta con que compile:
  `cargo build`) y confirma que el conteo total de tests subió, no solo que los viejos siguen en verde.

## Qué NO hacer

- No introduzcas un framework de mocking de terceros (`mockall`, etc.) — el patrón manual con
  `RefCell<Vec<Call>>` en `MockExecutor` es suficiente para el tamaño de este proyecto y evita una
  dependencia nueva solo por comodidad de tests (ver [[rust-clean-code]], KISS).
- No agregues pruebas de integración que dependan de un disco USB físico conectado — esas solo se
  documentan en README como pasos manuales, nunca en `cargo test`.
- No uses `Instant::now()` real dentro de aserciones de tiempo exacto — solo compara relaciones
  (`sync_index < done_index`, `last_duration.is_some()`), como ya hacen las pruebas existentes.

Ver también [[software-architecture]] para entender por qué el trait `DiskExecutor` es la frontera
que hace todo esto testeable.
