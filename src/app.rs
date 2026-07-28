use crate::disk::DiskInfo;
use crate::executor::{
    formats_for_scheme, CommandOutput, DiskExecutor, FormatOption, PartitionScheme, ProgressSink, ProgressUpdate,
};
use crate::safety::{confirmation_matches, filter_selectable_disks};
use anyhow::Result;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionMenuItem {
    SmartCheck,
    FormatGpt,
    FormatMbr,
    QuickWipe,
    FullWipe,
    Back,
}

pub const ACTION_MENU_ITEMS: [ActionMenuItem; 6] = [
    ActionMenuItem::SmartCheck,
    ActionMenuItem::FormatGpt,
    ActionMenuItem::FormatMbr,
    ActionMenuItem::QuickWipe,
    ActionMenuItem::FullWipe,
    ActionMenuItem::Back,
];

impl ActionMenuItem {
    pub fn label(&self) -> &'static str {
        match self {
            ActionMenuItem::SmartCheck => "Chequeo SMART (solo lectura, no modifica el disco)",
            ActionMenuItem::FormatGpt => "Formatear como GPT",
            ActionMenuItem::FormatMbr => "Formatear como MBR",
            ActionMenuItem::QuickWipe => "Wipe rápido (borra tabla de particiones)",
            ActionMenuItem::FullWipe => "Barrido completo (fuerza reasignación de sectores dañados)",
            ActionMenuItem::Back => "Volver a la lista de discos",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum PendingAction {
    Format {
        scheme: PartitionScheme,
        format: FormatOption,
    },
    QuickWipe,
    FullWipe,
    SmartCheck,
}

impl PendingAction {
    pub fn description(&self) -> String {
        match self {
            PendingAction::Format { scheme, format } => {
                format!(
                    "Formatear disco como {} con sistema de archivos {}",
                    scheme.label(),
                    format.label()
                )
            }
            PendingAction::QuickWipe => {
                "Wipe rápido: pone a cero la tabla de particiones (cabecera y respaldo GPT/MBR)".to_string()
            }
            PendingAction::FullWipe => {
                "Barrido completo: escribe ceros en TODO el disco para forzar al firmware a reasignar \
                 sectores dañados a la zona de repuesto (operación larga; no repara sectores si ya no \
                 quedan repuestos o el fallo es mecánico)."
                    .to_string()
            }
            PendingAction::SmartCheck => {
                "Chequeo SMART: lee el estado de salud del disco (diskutil + smartctl si está instalado). \
                 No modifica nada."
                    .to_string()
            }
        }
    }
}

/// Resultado de confirmar una selección en el menú de acciones.
#[derive(Debug, Clone, PartialEq)]
pub enum ActionMenuOutcome {
    /// Se quedó en el menú de acciones o pasó a una subpantalla intermedia
    /// (opciones de formato, confirmación).
    Stayed,
    /// El usuario eligió "Volver a la lista de discos".
    WentBack,
    /// Acción de solo lectura: se saltó la confirmación y ya está lista
    /// para ejecutarse en un hilo aparte.
    StartExecution(PendingAction),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Screen {
    Loading,
    DiskList,
    ActionMenu,
    FormatOptions { scheme: PartitionScheme },
    Confirm { action: PendingAction, error: bool },
    Executing { action: PendingAction },
    Result,
    FatalError(String),
}

pub struct App {
    pub disks: Vec<DiskInfo>,
    pub boot_disk_identifier: String,
    pub selected_disk_index: usize,
    pub action_menu_index: usize,
    pub format_options_index: usize,
    pub screen: Screen,
    pub confirmation_input: String,
    pub last_output: Option<CommandOutput>,
    pub last_error: Option<String>,
    pub last_duration: Option<Duration>,
    pub should_quit: bool,
    pub dry_run: bool,
    /// Momento en que empezó a ejecutarse la acción pendiente actual (para
    /// calcular tiempo transcurrido / ETA en la pantalla de progreso).
    pub executing_started_at: Option<Instant>,
    /// Última vez que llegó una actualización de progreso: permite
    /// detectar "estancamiento" (el disco no responde) sin importar si el
    /// progreso es determinado (bytes) o indeterminado (por etapas).
    pub last_progress_at: Option<Instant>,
    pub progress_stage: String,
    pub progress_current: u64,
    pub progress_total: u64,
}

impl App {
    pub fn new(dry_run: bool) -> Self {
        Self {
            disks: Vec::new(),
            boot_disk_identifier: String::new(),
            selected_disk_index: 0,
            action_menu_index: 0,
            format_options_index: 0,
            screen: Screen::Loading,
            confirmation_input: String::new(),
            last_output: None,
            last_error: None,
            last_duration: None,
            should_quit: false,
            dry_run,
            executing_started_at: None,
            last_progress_at: None,
            progress_stage: String::new(),
            progress_current: 0,
            progress_total: 0,
        }
    }

    pub fn set_disks(&mut self, all_disks: Vec<DiskInfo>, boot_disk_identifier: String) {
        self.boot_disk_identifier = boot_disk_identifier;
        self.disks = filter_selectable_disks(&all_disks, &self.boot_disk_identifier);
        self.selected_disk_index = 0;
        if self.disks.is_empty() {
            self.screen = Screen::FatalError(
                "No se encontraron discos disponibles para operar (o solo está el disco de arranque).".to_string(),
            );
        } else {
            self.screen = Screen::DiskList;
        }
    }

    pub fn fail_loading(&mut self, message: String) {
        self.screen = Screen::FatalError(message);
    }

    pub fn selected_disk(&self) -> Option<&DiskInfo> {
        self.disks.get(self.selected_disk_index)
    }

    pub fn move_disk_selection(&mut self, delta: i32) {
        move_index(&mut self.selected_disk_index, self.disks.len(), delta);
    }

    pub fn move_action_menu_selection(&mut self, delta: i32) {
        move_index(&mut self.action_menu_index, ACTION_MENU_ITEMS.len(), delta);
    }

    pub fn current_scheme_formats(&self) -> Vec<FormatOption> {
        if let Screen::FormatOptions { scheme } = self.screen {
            formats_for_scheme(scheme)
        } else {
            Vec::new()
        }
    }

    pub fn move_format_options_selection(&mut self, delta: i32) {
        let len = self.current_scheme_formats().len();
        move_index(&mut self.format_options_index, len, delta);
    }

    pub fn open_disk_actions(&mut self) {
        if self.selected_disk().is_some() {
            self.action_menu_index = 0;
            self.screen = Screen::ActionMenu;
        }
    }

    /// Confirma la selección actual del menú de acciones.
    pub fn confirm_action_menu_selection(&mut self) -> ActionMenuOutcome {
        match ACTION_MENU_ITEMS[self.action_menu_index] {
            ActionMenuItem::SmartCheck => {
                self.start_executing(PendingAction::SmartCheck);
                ActionMenuOutcome::StartExecution(PendingAction::SmartCheck)
            }
            ActionMenuItem::FormatGpt => {
                self.format_options_index = 0;
                self.screen = Screen::FormatOptions {
                    scheme: PartitionScheme::Gpt,
                };
                ActionMenuOutcome::Stayed
            }
            ActionMenuItem::FormatMbr => {
                self.format_options_index = 0;
                self.screen = Screen::FormatOptions {
                    scheme: PartitionScheme::Mbr,
                };
                ActionMenuOutcome::Stayed
            }
            ActionMenuItem::QuickWipe => {
                self.confirmation_input.clear();
                self.screen = Screen::Confirm {
                    action: PendingAction::QuickWipe,
                    error: false,
                };
                ActionMenuOutcome::Stayed
            }
            ActionMenuItem::FullWipe => {
                self.confirmation_input.clear();
                self.screen = Screen::Confirm {
                    action: PendingAction::FullWipe,
                    error: false,
                };
                ActionMenuOutcome::Stayed
            }
            ActionMenuItem::Back => {
                self.screen = Screen::DiskList;
                ActionMenuOutcome::WentBack
            }
        }
    }

    pub fn confirm_format_options_selection(&mut self) {
        if let Screen::FormatOptions { scheme } = self.screen {
            let formats = formats_for_scheme(scheme);
            if let Some(format) = formats.get(self.format_options_index).copied() {
                self.confirmation_input.clear();
                self.screen = Screen::Confirm {
                    action: PendingAction::Format { scheme, format },
                    error: false,
                };
            }
        }
    }

    pub fn push_confirmation_char(&mut self, c: char) {
        if matches!(self.screen, Screen::Confirm { .. }) {
            self.confirmation_input.push(c);
        }
    }

    pub fn pop_confirmation_char(&mut self) {
        if matches!(self.screen, Screen::Confirm { .. }) {
            self.confirmation_input.pop();
        }
    }

    /// Intenta confirmar la acción pendiente. Requiere que el usuario haya
    /// tecleado exactamente el identificador del disco seleccionado.
    /// Devuelve la acción a ejecutar si la confirmación es válida.
    pub fn try_confirm(&mut self) -> Option<PendingAction> {
        let Screen::Confirm { action, .. } = self.screen.clone() else {
            return None;
        };
        let identifier = self.selected_disk()?.identifier.clone();
        if confirmation_matches(&self.confirmation_input, &identifier) {
            self.start_executing(action.clone());
            Some(action)
        } else {
            self.screen = Screen::Confirm { action, error: true };
            None
        }
    }

    /// Prepara el estado de progreso/tiempo y pasa a la pantalla de
    /// ejecución. Compartido por acciones destructivas ya confirmadas
    /// (`try_confirm`) y por acciones de solo lectura que no requieren
    /// confirmación (chequeo SMART).
    fn start_executing(&mut self, action: PendingAction) {
        let now = Instant::now();
        self.executing_started_at = Some(now);
        self.last_progress_at = Some(now);
        self.progress_stage = "Preparando...".to_string();
        self.progress_current = 0;
        self.progress_total = 0;
        self.screen = Screen::Executing { action };
    }

    pub fn go_back(&mut self) {
        self.screen = match &self.screen {
            Screen::ActionMenu => Screen::DiskList,
            Screen::FormatOptions { .. } => Screen::ActionMenu,
            Screen::Confirm { action, .. } => match action {
                PendingAction::Format { scheme, .. } => Screen::FormatOptions { scheme: *scheme },
                PendingAction::QuickWipe | PendingAction::FullWipe | PendingAction::SmartCheck => Screen::ActionMenu,
            },
            Screen::Result => Screen::DiskList,
            other => other.clone(),
        };
    }

    pub fn update_progress(&mut self, update: ProgressUpdate) {
        self.progress_stage = update.stage;
        self.progress_current = update.current;
        self.progress_total = update.total;
        self.last_progress_at = Some(Instant::now());
    }

    pub fn complete_execution(&mut self, output: CommandOutput) {
        self.last_duration = self.executing_started_at.map(|t| t.elapsed());
        self.last_error = None;
        self.last_output = Some(output);
        self.screen = Screen::Result;
    }

    pub fn fail_execution(&mut self, error: String) {
        self.last_duration = self.executing_started_at.map(|t| t.elapsed());
        self.last_output = None;
        self.last_error = Some(error);
        self.screen = Screen::Result;
    }
}

fn move_index(index: &mut usize, len: usize, delta: i32) {
    if len == 0 {
        *index = 0;
        return;
    }
    let current = *index as i32;
    let new = (current + delta).rem_euclid(len as i32);
    *index = new as usize;
}

/// Ejecuta una acción pendiente contra un executor concreto. Separado del
/// `App` para poder correrlo en un hilo aparte sin bloquear la UI, y para
/// poder probarlo con un `MockExecutor` sin tocar hardware real.
pub fn execute_pending_action(
    executor: &dyn DiskExecutor,
    disk: &DiskInfo,
    action: &PendingAction,
    progress: &ProgressSink,
) -> Result<CommandOutput> {
    match action {
        PendingAction::Format { scheme, format } => {
            let volume_name = default_volume_name(disk);
            executor.erase_disk(&disk.identifier, *scheme, *format, &volume_name, progress)
        }
        PendingAction::QuickWipe => executor.quick_wipe(&disk.identifier, disk.size_bytes, progress),
        PendingAction::FullWipe => executor.full_zero_wipe(&disk.identifier, disk.size_bytes, progress),
        PendingAction::SmartCheck => executor.smart_check(&disk.identifier),
    }
}

/// Nombre de volumen por defecto derivado del nombre del medio, saneado
/// para ser válido en FAT32/ExFAT/HFS+ (alfanumérico, mayúsculas, <=11).
pub fn default_volume_name(disk: &DiskInfo) -> String {
    let sanitized: String = disk
        .media_name
        .to_uppercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    let trimmed = if sanitized.is_empty() {
        "RECOVERED".to_string()
    } else {
        sanitized.chars().take(11).collect()
    };
    trimmed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::executor::testing::{Call, MockExecutor};

    fn make_disk(identifier: &str, media_name: &str, size_bytes: u64) -> DiskInfo {
        DiskInfo {
            identifier: identifier.to_string(),
            media_name: media_name.to_string(),
            size_bytes,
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
    fn set_disks_filters_boot_disk_and_shows_list() {
        let mut app = App::new(true);
        app.set_disks(
            vec![
                make_disk("disk0", "APPLE SSD", 500_000_000_000),
                make_disk("disk4", "TOSHIBA MQ01ABD032", 320_072_933_376),
            ],
            "disk0".to_string(),
        );
        assert_eq!(app.disks.len(), 1);
        assert_eq!(app.disks[0].identifier, "disk4");
        assert_eq!(app.screen, Screen::DiskList);
    }

    #[test]
    fn set_disks_shows_fatal_error_when_nothing_selectable() {
        let mut app = App::new(true);
        app.set_disks(
            vec![make_disk("disk0", "APPLE SSD", 500_000_000_000)],
            "disk0".to_string(),
        );
        assert!(matches!(app.screen, Screen::FatalError(_)));
    }

    #[test]
    fn disk_selection_wraps_around() {
        let mut app = App::new(true);
        app.set_disks(
            vec![
                make_disk("disk4", "A", 1),
                make_disk("disk5", "B", 1),
                make_disk("disk6", "C", 1),
            ],
            String::new(),
        );
        assert_eq!(app.selected_disk_index, 0);
        app.move_disk_selection(-1);
        assert_eq!(
            app.selected_disk_index, 2,
            "debe dar la vuelta hacia el último elemento"
        );
        app.move_disk_selection(1);
        assert_eq!(app.selected_disk_index, 0);
    }

    #[test]
    fn action_menu_back_returns_to_disk_list() {
        let mut app = App::new(true);
        app.set_disks(vec![make_disk("disk4", "TOSHIBA", 320_072_933_376)], String::new());
        app.open_disk_actions();
        assert_eq!(app.screen, Screen::ActionMenu);
        app.action_menu_index = ACTION_MENU_ITEMS
            .iter()
            .position(|i| *i == ActionMenuItem::Back)
            .unwrap();
        let outcome = app.confirm_action_menu_selection();
        assert_eq!(outcome, ActionMenuOutcome::WentBack);
        assert_eq!(app.screen, Screen::DiskList);
    }

    #[test]
    fn choosing_format_gpt_leads_to_format_options_then_confirm() {
        let mut app = App::new(true);
        app.set_disks(vec![make_disk("disk4", "TOSHIBA", 320_072_933_376)], String::new());
        app.open_disk_actions();
        app.action_menu_index = ACTION_MENU_ITEMS
            .iter()
            .position(|i| *i == ActionMenuItem::FormatGpt)
            .unwrap();
        app.confirm_action_menu_selection();
        assert_eq!(
            app.screen,
            Screen::FormatOptions {
                scheme: PartitionScheme::Gpt
            }
        );

        app.format_options_index = 0;
        app.confirm_format_options_selection();
        match app.screen {
            Screen::Confirm {
                action: PendingAction::Format { scheme, .. },
                error,
            } => {
                assert_eq!(scheme, PartitionScheme::Gpt);
                assert!(!error);
            }
            _ => panic!("se esperaba pantalla de confirmación"),
        }
    }

    #[test]
    fn quick_wipe_goes_straight_to_confirm() {
        let mut app = App::new(true);
        app.set_disks(vec![make_disk("disk4", "TOSHIBA", 320_072_933_376)], String::new());
        app.open_disk_actions();
        app.action_menu_index = ACTION_MENU_ITEMS
            .iter()
            .position(|i| *i == ActionMenuItem::QuickWipe)
            .unwrap();
        app.confirm_action_menu_selection();
        assert!(matches!(
            app.screen,
            Screen::Confirm {
                action: PendingAction::QuickWipe,
                ..
            }
        ));
    }

    #[test]
    fn full_wipe_goes_straight_to_confirm() {
        let mut app = App::new(true);
        app.set_disks(vec![make_disk("disk4", "TOSHIBA", 320_072_933_376)], String::new());
        app.open_disk_actions();
        app.action_menu_index = ACTION_MENU_ITEMS
            .iter()
            .position(|i| *i == ActionMenuItem::FullWipe)
            .unwrap();
        app.confirm_action_menu_selection();
        assert!(matches!(
            app.screen,
            Screen::Confirm {
                action: PendingAction::FullWipe,
                ..
            }
        ));
    }

    #[test]
    fn smart_check_skips_confirmation_and_starts_executing_immediately() {
        let mut app = App::new(true);
        app.set_disks(vec![make_disk("disk4", "TOSHIBA", 320_072_933_376)], String::new());
        app.open_disk_actions();
        app.action_menu_index = ACTION_MENU_ITEMS
            .iter()
            .position(|i| *i == ActionMenuItem::SmartCheck)
            .unwrap();
        let outcome = app.confirm_action_menu_selection();
        assert_eq!(outcome, ActionMenuOutcome::StartExecution(PendingAction::SmartCheck));
        assert!(matches!(
            app.screen,
            Screen::Executing {
                action: PendingAction::SmartCheck
            }
        ));
        assert!(app.executing_started_at.is_some());
    }

    #[test]
    fn confirm_rejects_wrong_identifier_and_marks_error() {
        let mut app = App::new(true);
        app.set_disks(vec![make_disk("disk4", "TOSHIBA", 320_072_933_376)], String::new());
        app.open_disk_actions();
        app.action_menu_index = ACTION_MENU_ITEMS
            .iter()
            .position(|i| *i == ActionMenuItem::QuickWipe)
            .unwrap();
        app.confirm_action_menu_selection();

        for c in "disk9".chars() {
            app.push_confirmation_char(c);
        }
        let result = app.try_confirm();
        assert!(result.is_none());
        assert!(matches!(app.screen, Screen::Confirm { error: true, .. }));
    }

    #[test]
    fn confirm_accepts_exact_identifier_and_moves_to_executing() {
        let mut app = App::new(true);
        app.set_disks(vec![make_disk("disk4", "TOSHIBA", 320_072_933_376)], String::new());
        app.open_disk_actions();
        app.action_menu_index = ACTION_MENU_ITEMS
            .iter()
            .position(|i| *i == ActionMenuItem::QuickWipe)
            .unwrap();
        app.confirm_action_menu_selection();

        for c in "disk4".chars() {
            app.push_confirmation_char(c);
        }
        let result = app.try_confirm();
        assert_eq!(result, Some(PendingAction::QuickWipe));
        assert!(matches!(app.screen, Screen::Executing { .. }));
    }

    #[test]
    fn backspace_removes_last_confirmation_char() {
        let mut app = App::new(true);
        app.set_disks(vec![make_disk("disk4", "TOSHIBA", 320_072_933_376)], String::new());
        app.open_disk_actions();
        app.action_menu_index = ACTION_MENU_ITEMS
            .iter()
            .position(|i| *i == ActionMenuItem::FormatGpt)
            .unwrap();
        app.confirm_action_menu_selection();
        app.confirm_format_options_selection();
        app.push_confirmation_char('x');
        app.push_confirmation_char('y');
        app.pop_confirmation_char();
        assert_eq!(app.confirmation_input, "x");
    }

    #[test]
    fn go_back_from_confirm_format_returns_to_format_options() {
        let mut app = App::new(true);
        app.set_disks(vec![make_disk("disk4", "TOSHIBA", 320_072_933_376)], String::new());
        app.open_disk_actions();
        app.action_menu_index = ACTION_MENU_ITEMS
            .iter()
            .position(|i| *i == ActionMenuItem::FormatMbr)
            .unwrap();
        app.confirm_action_menu_selection();
        app.confirm_format_options_selection();
        app.go_back();
        assert_eq!(
            app.screen,
            Screen::FormatOptions {
                scheme: PartitionScheme::Mbr
            }
        );
    }

    #[test]
    fn execute_pending_action_calls_erase_disk_with_expected_args() {
        let disk = make_disk("disk4", "TOSHIBA MQ01ABD032", 320_072_933_376);
        let executor = MockExecutor::new(vec![disk.clone()], "disk0");
        let action = PendingAction::Format {
            scheme: PartitionScheme::Gpt,
            format: FormatOption::ExFat,
        };
        let output = execute_pending_action(&executor, &disk, &action, &ProgressSink::none()).unwrap();
        assert!(output.success);
        let calls = executor.calls();
        assert!(matches!(
            &calls[0],
            Call::EraseDisk { identifier, scheme, format, volume_name }
                if identifier == "disk4"
                    && *scheme == PartitionScheme::Gpt
                    && *format == FormatOption::ExFat
                    && volume_name == "TOSHIBAMQ01"
        ));
    }

    #[test]
    fn execute_pending_action_calls_quick_wipe_with_disk_size() {
        let disk = make_disk("disk4", "TOSHIBA MQ01ABD032", 320_072_933_376);
        let executor = MockExecutor::new(vec![disk.clone()], "disk0");
        let output =
            execute_pending_action(&executor, &disk, &PendingAction::QuickWipe, &ProgressSink::none()).unwrap();
        assert!(output.success);
        let calls = executor.calls();
        assert!(matches!(&calls[0], Call::QuickWipe { identifier, size_bytes }
            if identifier == "disk4" && *size_bytes == 320_072_933_376));
    }

    #[test]
    fn execute_pending_action_calls_full_wipe_with_disk_size() {
        let disk = make_disk("disk4", "TOSHIBA MQ01ABD032", 320_072_933_376);
        let executor = MockExecutor::new(vec![disk.clone()], "disk0");
        let output = execute_pending_action(&executor, &disk, &PendingAction::FullWipe, &ProgressSink::none()).unwrap();
        assert!(output.success);
        let calls = executor.calls();
        assert!(matches!(&calls[0], Call::FullWipe { identifier, size_bytes }
            if identifier == "disk4" && *size_bytes == 320_072_933_376));
    }

    #[test]
    fn execute_pending_action_calls_smart_check() {
        let disk = make_disk("disk4", "TOSHIBA MQ01ABD032", 320_072_933_376);
        let executor = MockExecutor::new(vec![disk.clone()], "disk0");
        let output =
            execute_pending_action(&executor, &disk, &PendingAction::SmartCheck, &ProgressSink::none()).unwrap();
        assert!(output.success);
        let calls = executor.calls();
        assert!(matches!(&calls[0], Call::SmartCheck { identifier } if identifier == "disk4"));
    }

    #[test]
    fn update_progress_sets_stage_bytes_and_timestamp() {
        let mut app = App::new(true);
        app.executing_started_at = Some(Instant::now());
        app.update_progress(ProgressUpdate {
            stage: "Probando".to_string(),
            current: 10,
            total: 100,
        });
        assert_eq!(app.progress_stage, "Probando");
        assert_eq!(app.progress_current, 10);
        assert_eq!(app.progress_total, 100);
        assert!(app.last_progress_at.is_some());
    }

    #[test]
    fn complete_execution_records_elapsed_duration() {
        let mut app = App::new(true);
        app.executing_started_at = Some(Instant::now());
        app.complete_execution(CommandOutput::default());
        assert!(app.last_duration.is_some());
        assert!(matches!(app.screen, Screen::Result));
    }

    #[test]
    fn fail_execution_also_records_elapsed_duration() {
        let mut app = App::new(true);
        app.executing_started_at = Some(Instant::now());
        app.fail_execution("boom".to_string());
        assert!(app.last_duration.is_some());
        assert_eq!(app.last_error.as_deref(), Some("boom"));
    }

    #[test]
    fn confirming_action_resets_progress_state_and_starts_timer() {
        let mut app = App::new(true);
        app.set_disks(vec![make_disk("disk4", "TOSHIBA", 320_072_933_376)], String::new());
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
        assert!(app.executing_started_at.is_some());
        assert!(app.last_progress_at.is_some());
        assert_eq!(app.progress_current, 0);
        assert_eq!(app.progress_total, 0);
    }

    #[test]
    fn default_volume_name_is_sanitized_and_truncated() {
        assert_eq!(
            default_volume_name(&make_disk("disk4", "TOSHIBA MQ01ABD032", 1)),
            "TOSHIBAMQ01ABD".chars().take(11).collect::<String>()
        );
        assert_eq!(default_volume_name(&make_disk("disk4", "***", 1)), "RECOVERED");
    }
}
