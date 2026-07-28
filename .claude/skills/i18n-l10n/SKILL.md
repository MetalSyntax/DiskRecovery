---
name: i18n-l10n
description: Cómo internacionalizar los strings de la TUI y del CLI de DiskRecovery (hoy hardcodeados en español). Úsala antes de añadir texto visible nuevo, o cuando se decida soportar un segundo idioma en la interfaz.
---

# Internacionalización (i18n) de DiskRecovery

Hoy **todo el texto visible está hardcodeado en español** directamente en `ui.rs`, `app.rs` y
`main.rs` (labels, mensajes de error, ayuda de teclas). Los README ya son bilingües
(README.md en inglés, README.es.md en español), pero la propia interfaz de la app todavía no lo es.
Esta skill define cómo migrar a strings localizables sin reescribir la app, y qué hacer mientras
tanto.

## Estado actual y por qué importa

- Los textos de usuario están dispersos en:
  - `app.rs`: `ActionMenuItem::label()`, `PendingAction::description()`, mensajes de
    `fail_loading`/`set_disks` (p. ej. "No se encontraron discos disponibles...").
  - `ui.rs`: literalmente todos los `Line`/`Span` de cada `draw_xxx`, además del footer
    (`draw_footer`) y los mensajes de estancamiento/progreso.
  - `main.rs`: mensajes de error de arranque (falta de privilegios root).
- Mezclar lógica y texto visible en el mismo `match` (como hoy) es aceptable mientras solo haya un
  idioma (KISS, ver [[rust-clean-code]]) — pero **no añadas un segundo idioma con `if lang == "en"`
  disperso por 7 archivos**: eso es exactamente el tipo de bifurcación que SOLID (principio
  abierto/cerrado) busca evitar.

## Cómo migrar cuando se soporte un segundo idioma

1. **Introduce un catálogo de mensajes**, no fstrings inline. Opciones razonables para este
   tamaño de proyecto (evita sobre-ingeniería, ver KISS):
   - Una crate como `rust-i18n` o `fluent` (Project Fluent) con archivos `.ftl`/`.yml` por idioma
     (`locales/es.yml`, `locales/en.yml`), o
   - Si el catálogo es pequeño, un enum `MessageKey` + función `t(key, locale) -> &'static str` a
     mano, sin dependencia nueva.
   Cualquiera de las dos debe vivir en un módulo nuevo (`src/i18n.rs`), nunca mezclado con `ui.rs`.
2. **El locale se detecta una vez, en `main.rs`**, a partir de `LANG`/`LC_ALL` del entorno (con
   fallback a español, que es el idioma "nativo" del dominio: `diskutil`/discos en macOS
   configurado en español para el usuario original) o de un flag `--lang es|en` explícito en el
   `Cli` de `clap`. Pásalo como parte del estado de `App`, no como variable global.
2b. **No traduzcas los argumentos que se pasan a `diskutil`/`dd`** (p. ej. `"ExFAT"`, `"GPT"`,
   `"eraseDisk"`) — esos son literales del comando externo, no texto de usuario. Solo se traducen
   los `label()` que ve la persona en pantalla (`FormatOption::label()`,
   `PartitionScheme::label()`), nunca `diskutil_name()`/`diskutil_arg()`.
3. **Prioriza traducir, en este orden**: (a) pantalla de confirmación (`draw_confirm`) — es la más
   crítica para evitar errores de un hablante no nativo, (b) mensajes de error/resultado
   (`draw_result`, `draw_fatal_error`), (c) footer de ayuda de teclas, (d) el resto.
4. **Prueba cada string nuevo en ambos idiomas** con el helper `render()` de `ui::tests` (ver
   [[testing-strategy]]): una prueba parametrizada por locale que confirme que el texto clave
   aparece en pantalla en cada idioma, no solo en el que se estaba escribiendo en ese momento.

## Mientras no haya i18n implementado

- Si añades una pantalla o mensaje nuevo, escríbelo en español para consistencia con el resto de la
  app (no mezcles inglés suelto en medio de una oración en español, ni viceversa).
- Los **README ya están separados por idioma** (README.md en inglés, README.es.md en español) —
  cualquier funcionalidad nueva documentada ahí debe actualizarse en ambos archivos a la vez, no
  solo en uno.
- Los mensajes de commit y comentarios de código pueden seguir en español, como el resto del
  historial del repo — la migración de i18n es sobre texto *visible al usuario final*, no sobre el
  idioma del código fuente.
