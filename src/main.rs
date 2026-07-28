mod app;
mod disk;
mod executor;
mod safety;
mod ui;

use anyhow::Result;
use app::{App, PendingAction, Screen};
use clap::Parser;
use crossterm::{
    event::{self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEventKind},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use disk::DiskInfo;
use executor::{CommandOutput, DiskExecutor, ProgressSink, ProgressUpdate, RealExecutor};
use ratatui::{backend::CrosstermBackend, Terminal};
use std::io;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

/// DiskRecovery: TUI de recuperación y formateo de bajo nivel de discos (macOS).
///
/// ADVERTENCIA: formatear y hacer "wipe" son operaciones IRREVERSIBLES.
/// La aplicación pide confirmación explícita (teclear el identificador del
/// disco) antes de ejecutar cualquier acción destructiva.
#[derive(Parser, Debug)]
#[command(name = "diskrecovery", version, about)]
struct Cli {
    /// No ejecuta ningún comando real (diskutil/dd): solo simula y muestra qué haría.
    #[arg(long)]
    dry_run: bool,
}

enum LoadResult {
    Ok(Vec<DiskInfo>, String),
    Err(String),
}

enum ExecResult {
    Ok(CommandOutput),
    Err(String),
}

/// Intención resultante de procesar una tecla, separada de `App` para que
/// la lógica de despacho de hilos (spawn) quede fuera de la máquina de
/// estados pura y esta última siga siendo trivialmente testeable.
#[derive(Debug, PartialEq)]
enum UiAction {
    None,
    Quit,
    Refresh,
    StartExecution(DiskInfo, PendingAction),
}

fn main() -> Result<()> {
    let cli = Cli::parse();

    if !cli.dry_run && !executor::is_root() {
        eprintln!(
            "DiskRecovery necesita privilegios de administrador para operaciones de bajo nivel (formatear/wipe)."
        );
        eprintln!("Ejecuta de nuevo con: sudo diskrecovery");
        eprintln!("(o usa --dry-run para explorar la interfaz sin tocar ningún disco)");
        std::process::exit(1);
    }

    let executor: Arc<dyn DiskExecutor + Send + Sync> = Arc::new(RealExecutor::new(cli.dry_run));

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let mut app = App::new(cli.dry_run);
    let mut loading_rx = spawn_loading(Arc::clone(&executor));
    let mut exec_rx: Option<Receiver<ExecResult>> = None;
    let mut progress_rx: Option<Receiver<ProgressUpdate>> = None;

    let result = run_loop(
        &mut terminal,
        &mut app,
        &executor,
        &mut loading_rx,
        &mut exec_rx,
        &mut progress_rx,
    );

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen, DisableMouseCapture)?;
    terminal.show_cursor()?;

    result
}

fn spawn_loading(executor: Arc<dyn DiskExecutor + Send + Sync>) -> Receiver<LoadResult> {
    let (tx, rx) = channel();
    thread::spawn(move || {
        let result = (|| -> Result<(Vec<DiskInfo>, String)> {
            let disks = executor.list_whole_disks()?;
            let boot = executor.boot_disk_identifier().unwrap_or_default();
            Ok((disks, boot))
        })();
        let _ = tx.send(match result {
            Ok((disks, boot)) => LoadResult::Ok(disks, boot),
            Err(e) => LoadResult::Err(e.to_string()),
        });
    });
    rx
}

fn spawn_execution(
    executor: Arc<dyn DiskExecutor + Send + Sync>,
    disk: DiskInfo,
    action: PendingAction,
) -> (Receiver<ExecResult>, Receiver<ProgressUpdate>) {
    let (tx, rx) = channel();
    let (progress_tx, progress_rx) = channel();
    thread::spawn(move || {
        let sink = ProgressSink::new(progress_tx);
        let result = app::execute_pending_action(executor.as_ref(), &disk, &action, &sink);
        let _ = tx.send(match result {
            Ok(output) => ExecResult::Ok(output),
            Err(e) => ExecResult::Err(e.to_string()),
        });
    });
    (rx, progress_rx)
}

fn run_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut App,
    executor: &Arc<dyn DiskExecutor + Send + Sync>,
    loading_rx: &mut Receiver<LoadResult>,
    exec_rx: &mut Option<Receiver<ExecResult>>,
    progress_rx: &mut Option<Receiver<ProgressUpdate>>,
) -> Result<()> {
    loop {
        if let Ok(msg) = loading_rx.try_recv() {
            match msg {
                LoadResult::Ok(disks, boot) => app.set_disks(disks, boot),
                LoadResult::Err(e) => app.fail_loading(e),
            }
        }

        if let Some(rx) = progress_rx.as_ref() {
            while let Ok(update) = rx.try_recv() {
                app.update_progress(update);
            }
        }

        if let Some(rx) = exec_rx.as_ref() {
            if let Ok(msg) = rx.try_recv() {
                match msg {
                    ExecResult::Ok(output) => app.complete_execution(output),
                    ExecResult::Err(e) => app.fail_execution(e),
                }
                *exec_rx = None;
                *progress_rx = None;
            }
        }

        terminal.draw(|f| ui::draw(f, app))?;

        if app.should_quit {
            return Ok(());
        }

        if event::poll(Duration::from_millis(120))? {
            if let Event::Key(key) = event::read()? {
                if key.kind != KeyEventKind::Press {
                    continue;
                }
                match handle_key(app, key.code) {
                    UiAction::None => {}
                    UiAction::Quit => app.should_quit = true,
                    UiAction::Refresh => {
                        app.screen = Screen::Loading;
                        *loading_rx = spawn_loading(Arc::clone(executor));
                    }
                    UiAction::StartExecution(disk, action) => {
                        let (rx, prx) = spawn_execution(Arc::clone(executor), disk, action);
                        *exec_rx = Some(rx);
                        *progress_rx = Some(prx);
                    }
                }
            }
        }
    }
}

/// Traduce una tecla al efecto que produce sobre `app`, devolviendo la
/// intención resultante (arrancar un hilo, refrescar, salir). Es una
/// función pura sobre `App` + `KeyCode`: no toca hilos ni el executor.
fn handle_key(app: &mut App, code: KeyCode) -> UiAction {
    if matches!(code, KeyCode::Char('q')) && !matches!(app.screen, Screen::Confirm { .. }) {
        return UiAction::Quit;
    }

    match app.screen.clone() {
        Screen::Loading => UiAction::None,
        Screen::DiskList => match code {
            KeyCode::Up => {
                app.move_disk_selection(-1);
                UiAction::None
            }
            KeyCode::Down => {
                app.move_disk_selection(1);
                UiAction::None
            }
            KeyCode::Enter => {
                app.open_disk_actions();
                UiAction::None
            }
            KeyCode::Char('r') => UiAction::Refresh,
            _ => UiAction::None,
        },
        Screen::ActionMenu => match code {
            KeyCode::Up => {
                app.move_action_menu_selection(-1);
                UiAction::None
            }
            KeyCode::Down => {
                app.move_action_menu_selection(1);
                UiAction::None
            }
            KeyCode::Enter => match app.confirm_action_menu_selection() {
                app::ActionMenuOutcome::StartExecution(action) => match app.selected_disk().cloned() {
                    Some(disk) => UiAction::StartExecution(disk, action),
                    None => UiAction::None,
                },
                app::ActionMenuOutcome::Stayed | app::ActionMenuOutcome::WentBack => UiAction::None,
            },
            KeyCode::Esc => {
                app.go_back();
                UiAction::None
            }
            _ => UiAction::None,
        },
        Screen::FormatOptions { .. } => match code {
            KeyCode::Up => {
                app.move_format_options_selection(-1);
                UiAction::None
            }
            KeyCode::Down => {
                app.move_format_options_selection(1);
                UiAction::None
            }
            KeyCode::Enter => {
                app.confirm_format_options_selection();
                UiAction::None
            }
            KeyCode::Esc => {
                app.go_back();
                UiAction::None
            }
            _ => UiAction::None,
        },
        Screen::Confirm { .. } => match code {
            KeyCode::Enter => {
                if let Some(action) = app.try_confirm() {
                    if let Some(disk) = app.selected_disk().cloned() {
                        return UiAction::StartExecution(disk, action);
                    }
                }
                UiAction::None
            }
            KeyCode::Esc => {
                app.go_back();
                UiAction::None
            }
            KeyCode::Backspace => {
                app.pop_confirmation_char();
                UiAction::None
            }
            KeyCode::Char(c) => {
                app.push_confirmation_char(c);
                UiAction::None
            }
            _ => UiAction::None,
        },
        Screen::Executing { .. } => UiAction::None,
        Screen::Result => match code {
            KeyCode::Enter | KeyCode::Esc => {
                app.go_back();
                UiAction::None
            }
            _ => UiAction::None,
        },
        Screen::FatalError(_) => UiAction::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{ActionMenuItem, ACTION_MENU_ITEMS};

    fn make_disk(identifier: &str) -> DiskInfo {
        DiskInfo {
            identifier: identifier.to_string(),
            media_name: "TOSHIBA MQ01ABD032".to_string(),
            size_bytes: 320_072_933_376,
            bus_protocol: "USB".to_string(),
            internal: false,
            removable: false,
            content: String::new(),
            whole_disk: true,
            writable: true,
            solid_state: false,
            smart_status: String::new(),
            parent_whole_disk: identifier.to_string(),
        }
    }

    #[test]
    fn q_quits_from_disk_list() {
        let mut app = App::new(true);
        app.set_disks(vec![make_disk("disk4")], String::new());
        assert_eq!(handle_key(&mut app, KeyCode::Char('q')), UiAction::Quit);
    }

    #[test]
    fn q_does_not_quit_while_typing_confirmation() {
        let mut app = App::new(true);
        app.set_disks(vec![make_disk("disk4")], String::new());
        app.open_disk_actions();
        app.action_menu_index = ACTION_MENU_ITEMS
            .iter()
            .position(|i| *i == ActionMenuItem::QuickWipe)
            .unwrap();
        app.confirm_action_menu_selection();
        assert_eq!(handle_key(&mut app, KeyCode::Char('q')), UiAction::None);
        assert_eq!(app.confirmation_input, "q");
    }

    #[test]
    fn r_triggers_refresh_from_disk_list() {
        let mut app = App::new(true);
        app.set_disks(vec![make_disk("disk4")], String::new());
        assert_eq!(handle_key(&mut app, KeyCode::Char('r')), UiAction::Refresh);
    }

    #[test]
    fn enter_on_confirm_with_correct_identifier_starts_execution() {
        let mut app = App::new(true);
        app.set_disks(vec![make_disk("disk4")], String::new());
        app.open_disk_actions();
        app.action_menu_index = ACTION_MENU_ITEMS
            .iter()
            .position(|i| *i == ActionMenuItem::QuickWipe)
            .unwrap();
        app.confirm_action_menu_selection();
        for c in "disk4".chars() {
            handle_key(&mut app, KeyCode::Char(c));
        }
        match handle_key(&mut app, KeyCode::Enter) {
            UiAction::StartExecution(disk, PendingAction::QuickWipe) => assert_eq!(disk.identifier, "disk4"),
            other => panic!("acción inesperada: {other:?}"),
        }
    }

    #[test]
    fn enter_on_smart_check_starts_execution_without_confirmation() {
        let mut app = App::new(true);
        app.set_disks(vec![make_disk("disk4")], String::new());
        app.open_disk_actions();
        app.action_menu_index = ACTION_MENU_ITEMS
            .iter()
            .position(|i| *i == ActionMenuItem::SmartCheck)
            .unwrap();
        match handle_key(&mut app, KeyCode::Enter) {
            UiAction::StartExecution(disk, PendingAction::SmartCheck) => assert_eq!(disk.identifier, "disk4"),
            other => panic!("acción inesperada: {other:?}"),
        }
    }

    #[test]
    fn enter_on_confirm_with_wrong_identifier_does_not_start_execution() {
        let mut app = App::new(true);
        app.set_disks(vec![make_disk("disk4")], String::new());
        app.open_disk_actions();
        app.action_menu_index = ACTION_MENU_ITEMS
            .iter()
            .position(|i| *i == ActionMenuItem::QuickWipe)
            .unwrap();
        app.confirm_action_menu_selection();
        for c in "nope".chars() {
            handle_key(&mut app, KeyCode::Char(c));
        }
        assert_eq!(handle_key(&mut app, KeyCode::Enter), UiAction::None);
    }
}
