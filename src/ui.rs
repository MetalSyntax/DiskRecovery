use ratatui::{
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Gauge, List, ListItem, Paragraph, Wrap},
    Frame,
};
use std::time::Duration;

use crate::app::{App, Screen, ACTION_MENU_ITEMS};
use crate::disk::{human_size_gb, looks_like_target_toshiba, DiskInfo};

/// Tras cuántos segundos sin novedades de progreso avisamos de un posible
/// estancamiento (disco lento/con sectores dañados que no responde).
const STALL_WARNING_SECS: u64 = 5;

const ACCENT: Color = Color::Cyan;
const DANGER: Color = Color::Red;
const OK: Color = Color::Green;
const MUTED: Color = Color::DarkGray;
const WARN: Color = Color::Yellow;

pub fn draw(frame: &mut Frame, app: &App) {
    let area = frame.area();
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(3), Constraint::Length(3)])
        .split(area);

    draw_header(frame, chunks[0], app);
    match &app.screen {
        Screen::Loading => draw_loading(frame, chunks[1]),
        Screen::DiskList => draw_disk_list(frame, chunks[1], app),
        Screen::ActionMenu => draw_action_menu(frame, chunks[1], app),
        Screen::FormatOptions { scheme } => draw_format_options(frame, chunks[1], app, *scheme),
        Screen::Confirm { action, error } => draw_confirm(frame, chunks[1], app, action, *error),
        Screen::Executing { action } => draw_executing(frame, chunks[1], app, action),
        Screen::Result => draw_result(frame, chunks[1], app),
        Screen::FatalError(message) => draw_fatal_error(frame, chunks[1], message),
    }
    draw_footer(frame, chunks[2], app);
}

fn title_block(title: &str) -> Block<'static> {
    Block::default()
        .title(Span::styled(
            format!(" {title} "),
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(MUTED))
}

fn draw_header(frame: &mut Frame, area: Rect, app: &App) {
    let mode = if app.dry_run {
        Span::styled(
            " MODO SIMULACIÓN (--dry-run) ",
            Style::default().fg(Color::Black).bg(WARN).add_modifier(Modifier::BOLD),
        )
    } else {
        Span::styled(
            " MODO REAL — los cambios son irreversibles ",
            Style::default()
                .fg(Color::White)
                .bg(DANGER)
                .add_modifier(Modifier::BOLD),
        )
    };
    let line = Line::from(vec![
        Span::styled(
            " DiskRecovery ",
            Style::default()
                .fg(Color::Black)
                .bg(ACCENT)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw("  "),
        mode,
    ]);
    let p = Paragraph::new(line).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(MUTED)),
    );
    frame.render_widget(p, area);
}

fn draw_footer(frame: &mut Frame, area: Rect, app: &App) {
    let hint = match &app.screen {
        Screen::DiskList => "↑/↓ mover · Enter elegir disco · r refrescar · q salir",
        Screen::ActionMenu => "↑/↓ mover · Enter seleccionar · Esc volver",
        Screen::FormatOptions { .. } => "↑/↓ mover · Enter seleccionar · Esc volver",
        Screen::Confirm { .. } => "escribe el identificador del disco y Enter · Esc cancelar",
        Screen::Executing { .. } => "ejecutando, por favor espera...",
        Screen::Result => "Enter/Esc volver a la lista · q salir",
        Screen::FatalError(_) => "q salir",
        Screen::Loading => "cargando...",
    };
    let p = Paragraph::new(Line::from(Span::styled(hint, Style::default().fg(MUTED)))).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(MUTED)),
    );
    frame.render_widget(p, area);
}

fn draw_loading(frame: &mut Frame, area: Rect) {
    let text = vec![
        Line::from(""),
        Line::from(Span::styled("Buscando discos conectados...", Style::default().fg(ACCENT))),
        Line::from(Span::styled(
            "Los discos con sectores defectuosos (como el Toshiba de 320GB) pueden tardar más: aquí no esperamos a Finder ni a Disk Utility.",
            Style::default().fg(MUTED),
        )),
    ];
    let p = Paragraph::new(text)
        .alignment(Alignment::Center)
        .block(title_block("Cargando"));
    frame.render_widget(p, area);
}

fn disk_line(disk: &DiskInfo) -> Line<'static> {
    let gb = human_size_gb(disk.size_bytes);
    let badge = if looks_like_target_toshiba(disk) {
        Span::styled(
            " ★ TOSHIBA 320GB ",
            Style::default().fg(Color::Black).bg(WARN).add_modifier(Modifier::BOLD),
        )
    } else {
        Span::raw("")
    };
    let content = if disk.content.is_empty() {
        "sin formato".to_string()
    } else {
        disk.content.clone()
    };
    Line::from(vec![
        Span::styled(
            format!("{:<8}", disk.identifier),
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        ),
        Span::raw(format!("{:<24}", disk.media_name)),
        Span::styled(format!("{:>8.1} GB  ", gb), Style::default().fg(Color::White)),
        Span::styled(format!("{:<5}", disk.bus_protocol), Style::default().fg(MUTED)),
        Span::styled(format!(" {content}  "), Style::default().fg(MUTED)),
        badge,
    ])
}

fn draw_disk_list(frame: &mut Frame, area: Rect, app: &App) {
    let items: Vec<ListItem> = app
        .disks
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let line = disk_line(d);
            let style = if i == app.selected_disk_index {
                Style::default().bg(Color::DarkGray)
            } else {
                Style::default()
            };
            ListItem::new(line).style(style)
        })
        .collect();
    let list = List::new(items).block(title_block("Discos disponibles (el disco de arranque no se muestra)"));
    frame.render_widget(list, area);
}

fn draw_action_menu(frame: &mut Frame, area: Rect, app: &App) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(4), Constraint::Min(3)])
        .split(area);

    if let Some(disk) = app.selected_disk() {
        let summary = Paragraph::new(disk_line(disk)).block(title_block("Disco seleccionado"));
        frame.render_widget(summary, chunks[0]);
    }

    let items: Vec<ListItem> = ACTION_MENU_ITEMS
        .iter()
        .enumerate()
        .map(|(i, item)| {
            let style = if i == app.action_menu_index {
                Style::default().bg(Color::DarkGray)
            } else {
                Style::default()
            };
            let color = match item {
                crate::app::ActionMenuItem::QuickWipe | crate::app::ActionMenuItem::FullWipe => DANGER,
                crate::app::ActionMenuItem::SmartCheck => OK,
                _ => Color::White,
            };
            ListItem::new(Line::from(Span::styled(item.label(), Style::default().fg(color)))).style(style)
        })
        .collect();
    let list = List::new(items).block(title_block("Acciones"));
    frame.render_widget(list, chunks[1]);
}

fn draw_format_options(frame: &mut Frame, area: Rect, app: &App, scheme: crate::executor::PartitionScheme) {
    let formats = app.current_scheme_formats();
    let items: Vec<ListItem> = formats
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let style = if i == app.format_options_index {
                Style::default().bg(Color::DarkGray)
            } else {
                Style::default()
            };
            ListItem::new(Line::from(f.label())).style(style)
        })
        .collect();
    let list = List::new(items).block(title_block(&format!("Sistema de archivos para {}", scheme.label())));
    frame.render_widget(list, area);
}

fn draw_confirm(frame: &mut Frame, area: Rect, app: &App, action: &crate::app::PendingAction, error: bool) {
    let disk = app.selected_disk();
    let identifier = disk.map(|d| d.identifier.clone()).unwrap_or_default();
    let media = disk.map(|d| d.media_name.clone()).unwrap_or_default();

    let mut lines = vec![
        Line::from(Span::styled(
            "⚠ ACCIÓN IRREVERSIBLE ⚠",
            Style::default().fg(DANGER).add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(vec![
            Span::raw("Disco: "),
            Span::styled(format!("{identifier} — {media}"), Style::default().fg(ACCENT)),
        ]),
        Line::from(vec![
            Span::raw("Acción: "),
            Span::styled(action.description(), Style::default().fg(WARN)),
        ]),
        Line::from(""),
        Line::from("Todos los datos del disco se perderán y NO podrán recuperarse."),
        Line::from(vec![
            Span::raw("Para confirmar, escribe exactamente el identificador "),
            Span::styled(
                identifier.clone(),
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
            ),
            Span::raw(" y pulsa Enter:"),
        ]),
        Line::from(""),
        Line::from(Span::styled(
            format!("> {}", app.confirmation_input),
            Style::default().fg(Color::White).add_modifier(Modifier::BOLD),
        )),
    ];
    if error {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            "El texto no coincide con el identificador del disco. Inténtalo de nuevo.",
            Style::default().fg(DANGER),
        )));
    }

    let p = Paragraph::new(lines)
        .wrap(Wrap { trim: false })
        .block(title_block("Confirmar").border_style(Style::default().fg(DANGER)));
    frame.render_widget(p, area);
}

fn draw_executing(frame: &mut Frame, area: Rect, app: &App, action: &crate::app::PendingAction) {
    let elapsed = app.executing_started_at.map(|t| t.elapsed()).unwrap_or_default();
    let stale = app
        .last_progress_at
        .map(|t| t.elapsed() > Duration::from_secs(STALL_WARNING_SECS))
        .unwrap_or(false);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(3)])
        .split(area);

    if app.progress_total > 0 {
        let percent = ((app.progress_current as f64 / app.progress_total as f64) * 100.0).clamp(0.0, 100.0) as u16;
        let elapsed_secs = elapsed.as_secs_f64().max(0.001);
        let bytes_per_sec = app.progress_current as f64 / elapsed_secs;
        let remaining_bytes = app.progress_total.saturating_sub(app.progress_current) as f64;
        let eta = if bytes_per_sec > 1.0 {
            format_duration_secs(remaining_bytes / bytes_per_sec)
        } else {
            "calculando...".to_string()
        };
        let label = format!(
            "{percent}% · {:.1}/{:.1} MB · {:.2} MB/s · restante ~{eta}",
            app.progress_current as f64 / 1_000_000.0,
            app.progress_total as f64 / 1_000_000.0,
            bytes_per_sec / 1_000_000.0,
        );
        let gauge = Gauge::default()
            .block(title_block("Progreso"))
            .gauge_style(Style::default().fg(if stale { DANGER } else { ACCENT }))
            .label(label)
            .percent(percent);
        frame.render_widget(gauge, chunks[0]);
    } else {
        let spinner = spinner_frame(elapsed);
        let line = Line::from(vec![
            Span::styled(format!("{spinner} "), Style::default().fg(ACCENT)),
            Span::styled(
                format!("transcurrido {}", format_duration_secs(elapsed.as_secs_f64())),
                Style::default().fg(MUTED),
            ),
        ]);
        let p = Paragraph::new(line).block(title_block("Progreso"));
        frame.render_widget(p, chunks[0]);
    }

    let mut lines = vec![
        Line::from(""),
        Line::from(Span::styled(action.description(), Style::default().fg(Color::White))),
        Line::from(""),
        Line::from(Span::styled(app.progress_stage.clone(), Style::default().fg(WARN))),
        Line::from(""),
        Line::from(Span::styled(
            "No desconectes el disco.",
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        )),
    ];
    if app.progress_total == 0 {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            "El formateo no reporta avance por bytes: normalmente tarda segundos, no minutos, sin importar el tamaño del disco.",
            Style::default().fg(MUTED),
        )));
    }
    if stale {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            format!(
                "⚠ Sin novedades hace {}s: el disco podría tener sectores dañados o estar respondiendo muy lento.",
                app.last_progress_at.map(|t| t.elapsed().as_secs()).unwrap_or(0)
            ),
            Style::default().fg(DANGER).add_modifier(Modifier::BOLD),
        )));
    }

    let p = Paragraph::new(lines)
        .wrap(Wrap { trim: false })
        .block(title_block("Detalle"));
    frame.render_widget(p, chunks[1]);
}

fn spinner_frame(elapsed: Duration) -> char {
    const FRAMES: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
    let idx = ((elapsed.as_millis() / 100) as usize) % FRAMES.len();
    FRAMES[idx]
}

fn format_duration_secs(secs: f64) -> String {
    if !secs.is_finite() || secs < 0.0 {
        return "?".to_string();
    }
    let total = secs.round() as u64;
    if total < 60 {
        format!("{total}s")
    } else {
        format!("{}m{:02}s", total / 60, total % 60)
    }
}

fn draw_result(frame: &mut Frame, area: Rect, app: &App) {
    let duration_line = app
        .last_duration
        .map(|d| format!("Duración: {}\n\n", format_duration_secs(d.as_secs_f64())))
        .unwrap_or_default();
    let (title, color, body) = if let Some(output) = &app.last_output {
        if output.success {
            (
                "Éxito".to_string(),
                OK,
                format!("{duration_line}{}\n\n{}", output.command_line, output.stdout),
            )
        } else {
            (
                "Falló el comando".to_string(),
                DANGER,
                format!(
                    "{duration_line}{}\n\n{}\n{}",
                    output.command_line, output.stdout, output.stderr
                ),
            )
        }
    } else if let Some(err) = &app.last_error {
        ("Error".to_string(), DANGER, format!("{duration_line}{err}"))
    } else {
        ("Sin resultado".to_string(), MUTED, String::new())
    };
    let p = Paragraph::new(body)
        .wrap(Wrap { trim: false })
        .block(title_block(&title).border_style(Style::default().fg(color)));
    frame.render_widget(p, area);
}

fn draw_fatal_error(frame: &mut Frame, area: Rect, message: &str) {
    let p = Paragraph::new(message)
        .wrap(Wrap { trim: false })
        .alignment(Alignment::Center)
        .block(title_block("Error").border_style(Style::default().fg(DANGER)));
    frame.render_widget(p, area);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{ActionMenuItem, PendingAction, ACTION_MENU_ITEMS};
    use crate::executor::{CommandOutput, FormatOption, ProgressUpdate};
    use ratatui::{backend::TestBackend, Terminal};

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

    /// Dibuja `app` en un backend en memoria y devuelve el contenido como
    /// texto plano, para poder aserciones simples sin acoplarse a estilos.
    fn render(app: &App) -> String {
        let backend = TestBackend::new(100, 30);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| draw(f, app)).unwrap();
        let buffer = terminal.backend().buffer().clone();
        buffer
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect::<Vec<_>>()
            .join("")
    }

    #[test]
    fn draw_disk_list_shows_identifier_and_toshiba_badge() {
        let mut app = App::new(true);
        app.set_disks(vec![make_disk("disk4")], String::new());
        let text = render(&app);
        assert!(text.contains("disk4"));
        assert!(text.contains("TOSHIBA 320GB"));
    }

    #[test]
    fn draw_loading_screen_does_not_panic() {
        let app = App::new(true);
        let text = render(&app);
        assert!(text.contains("Buscando discos"));
    }

    #[test]
    fn draw_fatal_error_shows_message() {
        let mut app = App::new(true);
        app.fail_loading("no hay discos".to_string());
        let text = render(&app);
        assert!(text.contains("no hay discos"));
    }

    #[test]
    fn draw_action_menu_lists_all_items() {
        let mut app = App::new(true);
        app.set_disks(vec![make_disk("disk4")], String::new());
        app.open_disk_actions();
        let text = render(&app);
        for item in ACTION_MENU_ITEMS {
            assert!(text.contains(item.label()), "falta la etiqueta: {}", item.label());
        }
    }

    #[test]
    fn draw_format_options_lists_formats_for_gpt() {
        let mut app = App::new(true);
        app.set_disks(vec![make_disk("disk4")], String::new());
        app.open_disk_actions();
        app.action_menu_index = ACTION_MENU_ITEMS
            .iter()
            .position(|i| *i == ActionMenuItem::FormatGpt)
            .unwrap();
        app.confirm_action_menu_selection();
        let text = render(&app);
        assert!(text.contains(FormatOption::ExFat.label()));
        assert!(text.contains(FormatOption::MacOsExtendedJournaled.label()));
    }

    #[test]
    fn draw_confirm_shows_identifier_and_error_message_when_flagged() {
        let mut app = App::new(true);
        app.set_disks(vec![make_disk("disk4")], String::new());
        app.open_disk_actions();
        app.action_menu_index = ACTION_MENU_ITEMS
            .iter()
            .position(|i| *i == ActionMenuItem::QuickWipe)
            .unwrap();
        app.confirm_action_menu_selection();
        for c in "wrong".chars() {
            app.push_confirmation_char(c);
        }
        app.try_confirm();
        let text = render(&app);
        assert!(text.contains("disk4"));
        assert!(text.contains("no coincide"));
    }

    #[test]
    fn draw_executing_with_determinate_progress_shows_percentage() {
        let mut app = App::new(true);
        app.set_disks(vec![make_disk("disk4")], String::new());
        app.open_disk_actions();
        app.action_menu_index = ACTION_MENU_ITEMS
            .iter()
            .position(|i| *i == ActionMenuItem::QuickWipe)
            .unwrap();
        app.confirm_action_menu_selection();
        for c in "disk4".chars() {
            app.push_confirmation_char(c);
        }
        app.try_confirm();
        app.update_progress(ProgressUpdate {
            stage: "Borrando cabecera".to_string(),
            current: 50,
            total: 100,
        });
        let text = render(&app);
        assert!(text.contains("50%"));
        assert!(text.contains("Borrando cabecera"));
    }

    #[test]
    fn draw_executing_with_indeterminate_progress_shows_spinner_hint() {
        let mut app = App::new(true);
        app.set_disks(vec![make_disk("disk4")], String::new());
        app.open_disk_actions();
        app.action_menu_index = ACTION_MENU_ITEMS
            .iter()
            .position(|i| *i == ActionMenuItem::FormatGpt)
            .unwrap();
        app.confirm_action_menu_selection();
        app.confirm_format_options_selection();
        for c in "disk4".chars() {
            app.push_confirmation_char(c);
        }
        app.try_confirm();
        let text = render(&app);
        assert!(text.contains("no reporta avance por bytes"));
    }

    #[test]
    fn draw_result_success_shows_stdout_and_duration() {
        let mut app = App::new(true);
        app.executing_started_at = Some(std::time::Instant::now());
        app.complete_execution(CommandOutput {
            success: true,
            command_line: "diskutil eraseDisk ...".to_string(),
            stdout: "todo salió bien".to_string(),
            stderr: String::new(),
        });
        let text = render(&app);
        assert!(text.contains("todo salió bien"));
        assert!(text.contains("Duración"));
    }

    #[test]
    fn draw_result_failure_shows_error_message() {
        let mut app = App::new(true);
        app.executing_started_at = Some(std::time::Instant::now());
        app.fail_execution("el disco no responde".to_string());
        let text = render(&app);
        assert!(text.contains("el disco no responde"));
    }

    #[test]
    fn header_shows_dry_run_banner_in_simulation_mode() {
        let app = App::new(true);
        let text = render(&app);
        assert!(text.contains("MODO SIMULACIÓN"));
    }

    #[test]
    fn header_shows_real_mode_banner_when_not_dry_run() {
        let app = App::new(false);
        let text = render(&app);
        assert!(text.contains("MODO REAL"));
    }

    #[test]
    fn format_duration_secs_switches_from_seconds_to_minutes() {
        assert_eq!(format_duration_secs(45.0), "45s");
        assert_eq!(format_duration_secs(65.0), "1m05s");
        assert_eq!(format_duration_secs(3661.0), "61m01s");
    }

    #[test]
    fn format_duration_secs_rejects_non_finite_values() {
        assert_eq!(format_duration_secs(f64::NAN), "?");
        assert_eq!(format_duration_secs(-1.0), "?");
    }

    #[test]
    fn spinner_frame_cycles_through_all_frames() {
        let frames: std::collections::HashSet<char> =
            (0..10).map(|i| spinner_frame(Duration::from_millis(i * 100))).collect();
        assert_eq!(frames.len(), 10, "cada intervalo de 100ms debe dar un frame distinto");
    }

    #[test]
    fn confirm_screen_without_selected_disk_does_not_panic() {
        let app = App {
            screen: Screen::Confirm {
                action: PendingAction::QuickWipe,
                error: false,
            },
            ..App::new(true)
        };
        render(&app);
    }
}
