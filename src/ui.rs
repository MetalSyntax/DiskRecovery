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
        .title(Span::styled(format!(" {title} "), Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(MUTED))
}

fn draw_header(frame: &mut Frame, area: Rect, app: &App) {
    let mode = if app.dry_run {
        Span::styled(" MODO SIMULACIÓN (--dry-run) ", Style::default().fg(Color::Black).bg(WARN).add_modifier(Modifier::BOLD))
    } else {
        Span::styled(" MODO REAL — los cambios son irreversibles ", Style::default().fg(Color::White).bg(DANGER).add_modifier(Modifier::BOLD))
    };
    let line = Line::from(vec![
        Span::styled(" DiskRecovery ", Style::default().fg(Color::Black).bg(ACCENT).add_modifier(Modifier::BOLD)),
        Span::raw("  "),
        mode,
    ]);
    let p = Paragraph::new(line).block(Block::default().borders(Borders::ALL).border_style(Style::default().fg(MUTED)));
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
    let p = Paragraph::new(Line::from(Span::styled(hint, Style::default().fg(MUTED))))
        .block(Block::default().borders(Borders::ALL).border_style(Style::default().fg(MUTED)));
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
    let p = Paragraph::new(text).alignment(Alignment::Center).block(title_block("Cargando"));
    frame.render_widget(p, area);
}

fn disk_line(disk: &DiskInfo) -> Line<'static> {
    let gb = human_size_gb(disk.size_bytes);
    let badge = if looks_like_target_toshiba(disk) {
        Span::styled(" ★ TOSHIBA 320GB ", Style::default().fg(Color::Black).bg(WARN).add_modifier(Modifier::BOLD))
    } else {
        Span::raw("")
    };
    let content = if disk.content.is_empty() { "sin formato".to_string() } else { disk.content.clone() };
    Line::from(vec![
        Span::styled(format!("{:<8}", disk.identifier), Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)),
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
        Line::from(Span::styled("⚠ ACCIÓN IRREVERSIBLE ⚠", Style::default().fg(DANGER).add_modifier(Modifier::BOLD))),
        Line::from(""),
        Line::from(vec![Span::raw("Disco: "), Span::styled(format!("{identifier} — {media}"), Style::default().fg(ACCENT))]),
        Line::from(vec![Span::raw("Acción: "), Span::styled(action.description(), Style::default().fg(WARN))]),
        Line::from(""),
        Line::from("Todos los datos del disco se perderán y NO podrán recuperarse."),
        Line::from(vec![
            Span::raw("Para confirmar, escribe exactamente el identificador "),
            Span::styled(identifier.clone(), Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)),
            Span::raw(" y pulsa Enter:"),
        ]),
        Line::from(""),
        Line::from(Span::styled(format!("> {}", app.confirmation_input), Style::default().fg(Color::White).add_modifier(Modifier::BOLD))),
    ];
    if error {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled("El texto no coincide con el identificador del disco. Inténtalo de nuevo.", Style::default().fg(DANGER))));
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
        Line::from(Span::styled("No desconectes el disco.", Style::default().fg(ACCENT).add_modifier(Modifier::BOLD))),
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

    let p = Paragraph::new(lines).wrap(Wrap { trim: false }).block(title_block("Detalle"));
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
            ("Éxito".to_string(), OK, format!("{duration_line}{}\n\n{}", output.command_line, output.stdout))
        } else {
            (
                "Falló el comando".to_string(),
                DANGER,
                format!("{duration_line}{}\n\n{}\n{}", output.command_line, output.stdout, output.stderr),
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
