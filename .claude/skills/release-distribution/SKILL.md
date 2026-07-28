---
name: release-distribution
description: Cómo empaquetar y publicar releases de DiskRecovery (build del .app, GitHub Actions, checksums, versionado). Úsala al preparar un nuevo tag/release, o al modificar scripts/build-macos-app.sh o .github/workflows/release.yml.
---

# Empaquetado y distribución (GitHub releases, FOSS)

DiskRecovery se distribuye como código fuente (crate Rust, `cargo build --release`) y, para quien no
quiera compilar, como un `.app` empaquetado adjunto a cada GitHub Release. Esta skill documenta cómo
se genera ese paquete y qué mantener al evolucionar el pipeline.

## Dónde vive cada pieza

- `scripts/build-macos-app.sh` — compila en modo release y arma `dist/DiskRecovery.app` +
  `dist/DiskRecovery-<version>-macos.zip`.
- `.github/workflows/ci.yml` — corre `cargo test` + `cargo clippy` + `cargo fmt --check` en cada
  push/PR (ver [[testing-strategy]]: ningún release debe salir de un commit con tests en rojo).
- `.github/workflows/release.yml` — al pushear un tag `vX.Y.Z`, compila, empaqueta y adjunta el
  `.zip` (+ su checksum SHA-256) al GitHub Release correspondiente.

## Por qué el `.app` es un wrapper, no un binario GUI

DiskRecovery es una TUI: necesita una terminal real (stdin/stdout TTY) para `crossterm`/`ratatui`.
Un `.app` de macOS lanzado con doble clic **no** tiene terminal adjunta. Por eso
`Contents/MacOS/DiskRecovery` dentro del bundle no es el binario Rust directamente, sino un script
que abre `Terminal.app` y ejecuta el binario ahí dentro (ver `scripts/build-macos-app.sh`). Si se
cambia este mecanismo (p. ej. por `iTerm.app` o una app Swift nativa con pty embebido), debe seguir
garantizando una TTY real — sin eso, `crossterm::terminal::enable_raw_mode()` falla.

## Versionado

- La versión única de verdad es `Cargo.toml::version`. El tag de git (`vX.Y.Z`) y el nombre del
  `.zip` deben derivarse de ahí, no fijarse a mano en el workflow — evita que build y `Cargo.toml`
  se desincronicen.
- Sigue [SemVer](https://semver.org/): incrementa MAJOR solo si cambia un comportamiento destructivo
  de forma incompatible (p. ej. qué se le pide al usuario para confirmar), MINOR para funcionalidad
  nueva (una acción nueva en el menú), PATCH para fixes que no cambian el comportamiento visible.

## Checklist antes de crear un tag de release

1. `cargo test` y `cargo clippy --all-targets -- -D warnings` en verde (ver [[testing-strategy]]).
2. `CHANGELOG.md` actualizado con los cambios visibles al usuario (no solo refactors internos).
3. Ambos README (`README.md` en inglés, `README.es.md` en español) reflejan cualquier
   funcionalidad/flag nueva (ver [[i18n-l10n]] sobre mantenerlos sincronizados).
4. `scripts/build-macos-app.sh` corrido localmente al menos una vez para confirmar que el `.app`
   arranca y abre una Terminal con la TUI funcionando (ver [[tui-design-system]] para qué probar:
   navegación completa en `--dry-run`).
5. Publicar el SHA-256 del `.zip` en las notas del release (ver [[security-and-encryption]]) para
   que quien lo descargue pueda verificar integridad.

## Gatekeeper / firma

Sin cuenta de desarrollador de Apple (identidad de firma paga), el `.app` no notarizado disparará el
aviso de Gatekeeper "no se puede verificar el desarrollador". Documenta en el README cómo abrirlo
igualmente (clic derecho → Abrir la primera vez, o `xattr -d com.apple.quarantine
DiskRecovery.app`), en vez de pedir desactivar Gatekeeper globalmente (`spctl --master-disable`) —
eso último debilita la seguridad de todo el sistema del usuario, no solo de esta app.

Ver también [[security-and-encryption]] para la sección de firma/checksums, y
[[software-architecture]] para dónde encaja el CLI (`clap`) que este build empaqueta.
