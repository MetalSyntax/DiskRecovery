---
name: tui-design-system
description: Diseño atómico (átomos/moléculas/plantillas), usabilidad y accesibilidad aplicados a la TUI ratatui de DiskRecovery. Úsala al añadir una pantalla o widget nuevo en src/ui.rs, o al revisar contraste de color, navegación por teclado o mensajes de estado.
---

# Sistema de diseño para la TUI (atomic design + accesibilidad + usabilidad)

DiskRecovery no tiene GUI web, pero `src/ui.rs` ya sigue una jerarquía equivalente al "atomic
design" de Brad Frost, adaptada a widgets de terminal (`ratatui`). Formalizar esa jerarquía ayuda a
escalar la UI sin que cada pantalla nueva reinvente el estilo.

## Jerarquía (mapeo atomic design → ratatui)

- **Átomos**: constantes de estilo y helpers de un solo `Span`/color — `ACCENT`, `DANGER`, `OK`,
  `MUTED`, `WARN` (colores), `title_block(title)` (el `Block` con borde+título estandarizado que
  usan todas las pantallas). Nunca definas un color nuevo ad-hoc dentro de una función de pantalla:
  añade la constante al principio de `ui.rs` y reutilízala.
- **Moléculas**: composiciones pequeñas y reutilizables de átomos — `disk_line(&DiskInfo)` (una fila
  de disco con badge Toshiba), la etiqueta de progreso en `draw_executing`. Una molécula no dibuja
  por sí misma en el frame; devuelve un `Line`/`Span` que la plantilla decide dónde colocar.
- **Plantillas (organismos de pantalla)**: `draw_disk_list`, `draw_action_menu`,
  `draw_format_options`, `draw_confirm`, `draw_executing`, `draw_result`, `draw_fatal_error` — cada
  una corresponde 1:1 a una variante de `Screen` (app.rs). Una pantalla nueva = una función
  `draw_xxx` nueva + su rama en el `match` de `draw()`.
- **Layout raíz**: `draw()` fija el esqueleto de 3 franjas (header/contenido/footer) común a todas
  las pantallas — no lo dupliques dentro de una plantilla nueva.

## Reglas de usabilidad ya establecidas (mantenerlas al añadir pantallas)

- **El footer siempre explica las teclas disponibles** para la pantalla activa (`draw_footer`,
  match sobre `Screen`). Toda pantalla/tecla nueva debe añadir su propia línea de ayuda ahí — no
  asumas que el usuario adivina los atajos.
- **Las acciones destructivas siempre son rojas (`DANGER`) y piden el identificador exacto del
  disco**, nunca un simple s/n (ver `draw_confirm`, [[security-and-encryption]]). Cualquier acción
  nueva que borre datos debe seguir este mismo patrón de confirmación, no uno más corto.
- **Progreso determinado vs. indeterminado están claramente diferenciados**: barra con % + ETA
  cuando hay bytes que contar, spinner + tiempo transcurrido cuando no (`draw_executing`). No
  fabriques un porcentaje falso para una operación de duración desconocida (p. ej. `diskutil
  eraseDisk`) — usa el spinner, como ya hace el código.
- **Aviso de estancamiento**: tras `STALL_WARNING_SECS` (5s) sin progreso, la barra cambia a rojo y
  aparece un aviso explícito. Cualquier operación larga nueva debe reportar progreso vía
  `ProgressSink` con la frecuencia suficiente para que este mecanismo funcione (no calles el sink
  durante minutos).

## Accesibilidad en un entorno de terminal

- **No dependas solo del color para transmitir estado.** Todas las pantallas ya combinan color +
  texto explícito (p. ej. "⚠ ACCIÓN IRREVERSIBLE ⚠" en rojo, no solo un borde rojo). Si añades un
  estado nuevo, dale también una etiqueta de texto, para usuarios con terminales sin color
  (`TERM=dumb`, salida redirigida a archivo, lectores de pantalla sobre la terminal).
- **Todo es navegable solo con teclado** (↑/↓/Enter/Esc/Backspace) — no introduzcas atajos que
  requieran mouse. Si usas `EnableMouseCapture` (main.rs) para algo nuevo, debe ser un atajo
  adicional, nunca el único camino.
- **Contraste**: los colores usados (`Cyan`/`Red`/`Green`/`DarkGray`/`Yellow` sobre fondo por
  defecto de la terminal) ya dan buen contraste en temas claros y oscuros porque no fijan el color
  de fondo salvo en badges puntuales (`bg(WARN)`, `bg(DANGER)` con texto en negro/blanco explícito).
  Si añades un nuevo `Style::default().bg(...)`, fija también `.fg(...)` explícito — nunca dejes que
  dependa del fondo por defecto del usuario para verse legible.
- **Mensajes de error siempre en texto plano y completo** (`draw_result`, `draw_fatal_error`):
  nunca trunques el `stderr` de un comando fallido — el usuario necesita ese texto para diagnosticar
  un disco con sectores dañados.

## Antes de añadir una pantalla nueva

1. ¿Ya existe una molécula (`disk_line`, `title_block`) que cubra parte del contenido? Reutilízala.
2. ¿La pantalla es de solo lectura o destructiva? Si es destructiva, pasa por `Screen::Confirm`
   igual que `QuickWipe`/`FullWipe`/`Format` — no la saltes salvo que sea de solo lectura como
   `SmartCheck`.
3. Añade la prueba de render correspondiente (ver [[testing-strategy]]) usando el helper `render()`
   de `ui::tests` con `TestBackend`.

## Nota sobre PWA / web

Esta app es una TUI nativa de macOS: los conceptos de PWA (manifest, service worker, offline-first)
no aplican directamente. Si en el futuro se construye un panel web complementario (p. ej. para
monitorear el progreso de un wipe remoto), esa nueva superficie debería vivir en su propio
subproyecto y consumir este binario vía su salida/JSON, no mezclar dependencias web en este crate
TUI — mantiene el principio KISS de [[rust-clean-code]].
