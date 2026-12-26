use chrono::format::{Item as FormatItem, Numeric, StrftimeItems};
use chrono::{Datelike, Duration, Local, Months, NaiveDate, Weekday};
use crossterm::{
    event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers},
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
    ExecutableCommand,
};
use gantt_scheduling::{self as scheduling, ScheduleError};
use ratatui::{
    layout::Flex,
    prelude::*,
    widgets::{block::*, *},
};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::env;
use std::fs::{self, OpenOptions};
use std::io::{self, stdout, Write};
use std::panic;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use toml_edit::{DocumentMut, Item, Table as TomlTable, Value};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

// --- DATA STRUCTURES ---

#[derive(Debug, Clone, Serialize)]
struct Task {
    id: u32,
    name: String,
    assigned_to: String,
    progress: u8,
    start_date_constraint: Option<NaiveDate>,
    end_date_constraint: Option<NaiveDate>,
    duration_constraint: Option<Duration>,
    child_of_constraint: Option<u32>,
    depend_on_constraints: BTreeSet<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    link: Option<String>,
    #[serde(default)]
    comment: String,
    #[serde(skip)]
    start_date: Option<NaiveDate>,
    #[serde(skip)]
    end_date: Option<NaiveDate>,
    #[serde(skip)]
    legacy_duration: Option<i64>,
    #[serde(skip)]
    legacy_start_date: Option<NaiveDate>,
}

impl Task {
    fn new_blank(id: u32, name: &str, assigned_to: &str) -> Self {
        Self {
            id,
            name: name.to_string(),
            assigned_to: assigned_to.to_string(),
            progress: 0,
            start_date_constraint: None,
            end_date_constraint: None,
            duration_constraint: None,
            child_of_constraint: None,
            depend_on_constraints: BTreeSet::new(),
            link: None,
            comment: String::new(),
            start_date: None,
            end_date: None,
            legacy_duration: None,
            legacy_start_date: None,
        }
    }

    fn duration(&self) -> i64 {
        match (self.start_date, self.end_date) {
            (Some(start), Some(end)) => (end - start).num_days() + 1,
            _ => 0,
        }
    }
}

#[derive(Deserialize)]
struct TaskRaw {
    id: u32,
    name: String,
    assigned_to: String,
    #[serde(default)]
    progress: u8,
    #[serde(default)]
    start_date_constraint: Option<NaiveDate>,
    #[serde(default)]
    end_date_constraint: Option<NaiveDate>,
    #[serde(default)]
    duration_constraint: Option<Duration>,
    #[serde(default)]
    child_of_constraint: Option<u32>,
    #[serde(default)]
    depend_on_constraints: Option<BTreeSet<u32>>,
    #[serde(default)]
    manual_start_date: Option<NaiveDate>,
    #[serde(default)]
    duration: Option<i64>,
    #[serde(default)]
    dependencies: Vec<u32>,
    #[serde(default)]
    parent_id: Option<u32>,
    #[serde(default)]
    link: Option<String>,
    #[serde(default)]
    comment: String,
}

impl<'de> Deserialize<'de> for Task {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = TaskRaw::deserialize(deserializer)?;
        let legacy_start_date = if raw.start_date_constraint.is_some() { None } else { raw.manual_start_date };
        let legacy_duration = if raw.duration_constraint.is_none() { raw.duration } else { None };
        Ok(Task {
            id: raw.id,
            name: raw.name,
            assigned_to: raw.assigned_to,
            progress: raw.progress,
            start_date_constraint: raw.start_date_constraint.or(legacy_start_date),
            end_date_constraint: raw.end_date_constraint,
            duration_constraint: raw.duration_constraint,
            child_of_constraint: raw.child_of_constraint.or(raw.parent_id),
            depend_on_constraints: raw.depend_on_constraints
                .unwrap_or_else(|| raw.dependencies.into_iter().collect()),
            link: raw.link,
            comment: raw.comment,
            start_date: None,
            end_date: None,
            legacy_duration,
            legacy_start_date,
        })
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct ProjectData {
    project_name: String,
    project_start_date: NaiveDate,
    project_end_date: Option<NaiveDate>,
    #[serde(rename = "day_offset", alias = "week_to_show", default)]
    day_offset: i64,
    tasks: Vec<Task>,
    #[serde(default)]
    archived: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct SubTask {
    text: String,
    #[serde(default)]
    completed: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
struct TodoItem {
    text: String,
    #[serde(default)]
    completed: bool,
    #[serde(default)]
    subtasks: Vec<SubTask>,
}

// Intermediate struct for backward-compat deserialization (old `description` field)
#[derive(Deserialize)]
struct TodoItemRaw {
    text: String,
    #[serde(default)]
    completed: bool,
    #[serde(default)]
    description: String,
    #[serde(default)]
    subtasks: Vec<SubTask>,
}

impl<'de> Deserialize<'de> for TodoItem {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = TodoItemRaw::deserialize(deserializer)?;
        let mut subtasks = raw.subtasks;
        if subtasks.is_empty() && !raw.description.is_empty() {
            subtasks.push(SubTask { text: raw.description, completed: false });
        }
        Ok(TodoItem { text: raw.text, completed: raw.completed, subtasks })
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum TodoItemInput {
    String(String),
    Struct(TodoItem),
}

fn default_true() -> bool { true }

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ColumnVisibility {
    #[serde(default = "default_true")] assigned_to: bool,
    #[serde(default = "default_true")] start_date: bool,
    #[serde(default = "default_true")] end_date: bool,
    #[serde(default = "default_true")] duration: bool,
    #[serde(default = "default_true")] progress: bool,
    #[serde(default = "default_true")] dependencies: bool,
}

impl Default for ColumnVisibility {
    fn default() -> Self {
        ColumnVisibility { assigned_to: true, start_date: true, end_date: true, duration: true, progress: true, dependencies: true }
    }
}

fn deserialize_todo_list<'de, D>(deserializer: D) -> Result<Vec<TodoItem>, D::Error>
where
    D: Deserializer<'de>,
{
    let items: Vec<TodoItemInput> = Vec::deserialize(deserializer)?;
    Ok(items.into_iter().map(|item| match item {
        TodoItemInput::String(s) => TodoItem { text: s, completed: false, subtasks: vec![] },
        TodoItemInput::Struct(s) => s,
    }).collect())
}

#[derive(Clone, Serialize, Deserialize)]
struct AllProjectsData {
    projects: Vec<ProjectData>,
    active_project_index: usize,
    #[serde(default, deserialize_with = "deserialize_todo_list")]
    todo_list: Vec<TodoItem>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Theme {
    Dark,
    Light,
}

impl Default for Theme {
    fn default() -> Self {
        Theme::Dark
    }
}

impl Theme {
    fn as_str(self) -> &'static str {
        match self {
            Theme::Dark => "dark",
            Theme::Light => "light",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WeekStart {
    Monday,
    Sunday,
    Saturday,
}

impl Default for WeekStart {
    fn default() -> Self {
        WeekStart::Monday
    }
}

impl WeekStart {
    fn parse(value: &str) -> Result<Self, String> {
        match value.to_ascii_lowercase().as_str() {
            "monday" => Ok(WeekStart::Monday),
            "sunday" => Ok(WeekStart::Sunday),
            "saturday" => Ok(WeekStart::Saturday),
            _ => Err("expected one of: monday, sunday, saturday".to_string()),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            WeekStart::Monday => "monday",
            WeekStart::Sunday => "sunday",
            WeekStart::Saturday => "saturday",
        }
    }

    fn monday_offset(self) -> i64 {
        match self {
            WeekStart::Monday => 0,
            WeekStart::Sunday => 6,
            WeekStart::Saturday => 5,
        }
    }

    fn weekday_headers(self) -> [&'static str; 7] {
        match self {
            WeekStart::Monday => ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"],
            WeekStart::Sunday => ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"],
            WeekStart::Saturday => ["Sa", "Su", "Mo", "Tu", "We", "Th", "Fr"],
        }
    }
}

impl<'de> Deserialize<'de> for WeekStart {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        WeekStart::parse(&value)
            .map_err(|error| serde::de::Error::custom(format!("invalid `week_start` {:?}: {}", value, error)))
    }
}

#[derive(Clone, Copy)]
struct Palette {
    warm_accent: Color,
    cool_accent: Color,
    primary_fg: Color,
    muted_fg: Color,
    overdue_fg: Color,
    focus_bg: Color,
    on_focus_fg: Color,
    selected_subtask_fg: Color,
    selected_subtask_bg: Color,
    subtask_fg: Color,
    edit_cell_fg: Color,
    edit_cell_bg: Color,
    header_fg: Color,
    header_bg: Color,
    today_highlight: Color,
    row_highlight_bg: Color,
    todo_link_bg: Color,
    overdue_bg: Color,
    selected_empty_bg: Color,
    calendar_today_fg: Color,
    calendar_today_bg: Color,
    error_accent: Color,
    urgent_start: (u8, u8, u8),
    urgent_end: (u8, u8, u8),
}

impl Palette {
    fn for_theme(theme: Theme) -> Self {
        match theme {
            Theme::Dark => Palette {
                warm_accent: Color::Yellow,
                cool_accent: Color::Cyan,
                primary_fg: Color::White,
                muted_fg: Color::DarkGray,
                overdue_fg: Color::Red,
                focus_bg: Color::Blue,
                on_focus_fg: Color::White,
                selected_subtask_fg: Color::White,
                selected_subtask_bg: Color::Rgb(40, 60, 40),
                subtask_fg: Color::Indexed(247),
                edit_cell_fg: Color::White,
                edit_cell_bg: Color::Magenta,
                header_fg: Color::Yellow,
                header_bg: Color::LightBlue,
                today_highlight: Color::Rgb(173, 216, 230),
                row_highlight_bg: Color::Rgb(50, 50, 50),
                todo_link_bg: Color::Rgb(60, 60, 0),
                overdue_bg: Color::Rgb(60, 0, 0),
                selected_empty_bg: Color::Rgb(30, 35, 50),
                calendar_today_fg: Color::Black,
                calendar_today_bg: Color::Cyan,
                error_accent: Color::Red,
                urgent_start: (255, 220, 50),
                urgent_end: (255, 80, 0),
            },
            Theme::Light => Palette {
                warm_accent: Color::Rgb(145, 95, 0),
                cool_accent: Color::Rgb(0, 105, 130),
                primary_fg: Color::Reset,
                muted_fg: Color::DarkGray,
                overdue_fg: Color::Red,
                focus_bg: Color::Rgb(190, 214, 245),
                on_focus_fg: Color::Black,
                selected_subtask_fg: Color::Reset,
                selected_subtask_bg: Color::Rgb(210, 235, 210),
                subtask_fg: Color::Indexed(242),
                edit_cell_fg: Color::Black,
                edit_cell_bg: Color::Rgb(228, 190, 235),
                header_fg: Color::Rgb(110, 75, 0),
                header_bg: Color::Rgb(214, 226, 244),
                today_highlight: Color::Rgb(0, 105, 135),
                row_highlight_bg: Color::Rgb(222, 226, 232),
                todo_link_bg: Color::Rgb(255, 247, 196),
                overdue_bg: Color::Rgb(255, 228, 228),
                selected_empty_bg: Color::Rgb(225, 232, 245),
                calendar_today_fg: Color::Black,
                calendar_today_bg: Color::Cyan,
                error_accent: Color::Rgb(180, 0, 0),
                urgent_start: (170, 125, 0),
                urgent_end: (190, 50, 0),
            },
        }
    }

    fn urgent_color(&self, level: f32) -> Color {
        let level = level.clamp(0.0, 1.0);
        let channel = |start: u8, end: u8| -> u8 {
            (start as f32 + (end as f32 - start as f32) * level) as u8
        };
        Color::Rgb(
            channel(self.urgent_start.0, self.urgent_end.0),
            channel(self.urgent_start.1, self.urgent_end.1),
            channel(self.urgent_start.2, self.urgent_end.2),
        )
    }
}

const DEFAULT_DATE_FORMAT: &str = "%m/%d/%Y";

fn default_date_format() -> String {
    DEFAULT_DATE_FORMAT.to_string()
}

#[derive(Clone, Debug)]
struct AppConfig {
    projects_file: PathBuf,
    ntfy_topic: Option<String>,
    compact_timeline: bool,
    show_archived: bool,
    theme: Theme,
    date_format: String,
    week_start: WeekStart,
    column_visibility: ColumnVisibility,
    tasks_window_percent: Option<u16>,
}

#[derive(Deserialize)]
struct AppConfigRaw {
    projects_file: String,
    #[serde(default)]
    ntfy_topic: Option<String>,
    #[serde(default)]
    compact_timeline: bool,
    #[serde(default)]
    show_archived: bool,
    #[serde(default)]
    theme: Theme,
    #[serde(default = "default_date_format")]
    date_format: String,
    #[serde(default)]
    week_start: WeekStart,
    #[serde(default)]
    column_visibility: ColumnVisibility,
    #[serde(default)]
    tasks_window_percent: Option<i64>,
}

#[derive(Clone)]
struct HistoryState {
    all_projects: AllProjectsData,
    deleted_projects: Vec<ProjectData>,
    config: AppConfig,
}

// --- APPLICATION STATE ---

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum InputMode {
    Normal,
    Editing,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum TaskField {
    Name,
    AssignedTo,
    StartDate,
    EndDate,
    Duration,
    Progress,
    Dependencies,
    Link,
    Comment,
}

const TASK_FIELDS: [TaskField; 9] = [
    TaskField::Name,
    TaskField::AssignedTo,
    TaskField::StartDate,
    TaskField::EndDate,
    TaskField::Duration,
    TaskField::Progress,
    TaskField::Dependencies,
    TaskField::Link,
    TaskField::Comment,
];

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum ProjectField {
    Name,
    StartDate,
    EndDate,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum FocusArea {
    Project(ProjectField),
    Tasks,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum DatePickerTarget {
    Project(ProjectField),
    Task(TaskField),
}

#[derive(Debug, Clone, Copy)]
struct DatePickerState {
    target: DatePickerTarget,
    highlighted: NaiveDate,
    text_editing: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ErrorModalState {
    message: String,
    scroll: u16,
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum HighlightMode {
    Today,
    Urgent,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum WorkspaceWindow {
    Tasks,
    Timeline,
}

struct App {
    all_projects: AllProjectsData,
    current_project_index: usize,
    today: NaiveDate,
    table_state: TableState,
    todo_list_state: ListState,
    input_mode: InputMode,
    focus_area: FocusArea,
    selected_task_field: TaskField,
    input_buffer: String,
    next_task_id: u32,
    should_quit: bool,
    status_message: String,
    gantt_area_width: u16,
    workspace_width: u16,
    tasks_table_width: u16,
    maximized_window: Option<WorkspaceWindow>,
    split_resize_gesture: bool,
    history: Vec<HistoryState>,
    redo_history: Vec<HistoryState>,
    config: AppConfig,
    config_path: PathBuf,
    current_file_path: PathBuf,
    todo_list_open: bool,
    todo_modal_return_focus: Option<FocusArea>,
    task_modal_open: bool,
    task_modal_field: TaskField,
    comment_scroll: u16,
    comment_max_scroll: u16,
    comment_viewport_height: u16,
    highlight_mode: HighlightMode,
    is_dirty: bool,
    quit_pending: bool,
    confirm_delete_project: bool,
    deleted_projects: Vec<ProjectData>,
    help_open: bool,
    help_scroll: u16,
    error_modal: Option<ErrorModalState>,
    editing_todo_name: bool,
    editing_subtask: bool,
    todo_subtask_index: Option<usize>,
    column_config_open: bool,
    column_config_selected: usize,
    date_picker: Option<DatePickerState>,
    file_snapshot: Option<Vec<u8>>,
    save_conflict_pending: bool,
}

fn ensure_absolute(path: PathBuf) -> PathBuf {
    if path.is_absolute() {
        path
    } else {
        env::current_dir()
            .map(|cwd| cwd.join(&path))
            .unwrap_or(path)
    }
}

fn get_default_config_dir() -> PathBuf {
    // On Windows, prefer %APPDATA%\gantt-cli
    #[cfg(target_os = "windows")]
    {
        if let Ok(appdata) = env::var("APPDATA") {
            return PathBuf::from(appdata).join("gantt-cli");
        }
        if let Ok(userprofile) = env::var("USERPROFILE") {
            return PathBuf::from(userprofile)
                .join("AppData")
                .join("Roaming")
                .join("gantt-cli");
        }
    }
    if let Ok(home) = env::var("HOME") {
        return PathBuf::from(home).join(".config").join("gantt-cli");
    }
    PathBuf::new()
}

fn get_default_config_path() -> PathBuf {
    ensure_absolute(get_default_config_dir().join("config.toml"))
}

fn get_default_projects_path() -> PathBuf {
    ensure_absolute(get_default_config_dir().join("projects.json"))
}

impl AppConfig {
    fn default_with_projects(projects_file: PathBuf) -> Self {
        AppConfig {
            projects_file,
            ntfy_topic: None,
            compact_timeline: false,
            show_archived: false,
            theme: Theme::Dark,
            date_format: default_date_format(),
            week_start: WeekStart::default(),
            column_visibility: ColumnVisibility::default(),
            tasks_window_percent: None,
        }
    }
}

fn validate_tasks_window_percent(value: Option<i64>) -> Result<Option<u16>, String> {
    match value {
        Some(percent) if (1..=99).contains(&percent) => Ok(Some(percent as u16)),
        Some(percent) => Err(format!(
            "`tasks_window_percent` must be an integer from 1 to 99 (got {})",
            percent
        )),
        None => Ok(None),
    }
}

fn load_or_create_config() -> Result<(PathBuf, AppConfig), String> {
    let config_path = get_default_config_path();
    if config_path.exists() {
        let text = fs::read_to_string(&config_path)
            .map_err(|e| format!("Failed to read config file {}: {}", config_path.display(), e))?;
        let raw: AppConfigRaw = toml_edit::de::from_str(&text)
            .map_err(|e| format!("Invalid config file {}: {}", config_path.display(), e))?;
        if raw.projects_file.trim().is_empty() {
            return Err(format!(
                "Invalid config file {}: `projects_file` must not be empty",
                config_path.display()
            ));
        }
        let projects_file = PathBuf::from(&raw.projects_file);
        if !projects_file.is_absolute() {
            return Err(format!(
                "Invalid config file {}: `projects_file` must be an absolute path (got {:?})",
                config_path.display(),
                raw.projects_file
            ));
        }
        validate_date_format(&raw.date_format).map_err(|error| {
            format!(
                "Invalid config file {}: invalid `date_format` {:?}: {}",
                config_path.display(),
                raw.date_format,
                error
            )
        })?;
        let tasks_window_percent = validate_tasks_window_percent(raw.tasks_window_percent).map_err(|error| {
            format!(
                "Invalid config file {}: {}",
                config_path.display(),
                error
            )
        })?;
        let config = AppConfig {
            projects_file,
            ntfy_topic: raw.ntfy_topic,
            compact_timeline: raw.compact_timeline,
            show_archived: raw.show_archived,
            theme: raw.theme,
            date_format: raw.date_format,
            week_start: raw.week_start,
            column_visibility: raw.column_visibility,
            tasks_window_percent,
        };
        Ok((config_path, config))
    } else {
        let config = AppConfig::default_with_projects(get_default_projects_path());
        if let Some(parent) = config_path.parent() {
            fs::create_dir_all(parent).map_err(|e| {
                format!(
                    "Failed to create config directory {}: {}",
                    parent.display(),
                    e
                )
            })?;
        }
        write_config_file(&config_path, &config).map_err(|e| {
            format!(
                "Failed to create config file {}: {}",
                config_path.display(),
                e
            )
        })?;
        Ok((config_path, config))
    }
}

fn set_item_value(table: &mut TomlTable, key: &str, mut value: Value) {
    match table.get_mut(key) {
        Some(Item::Value(existing)) => {
            if let Some(prefix) = existing.decor().prefix().cloned() {
                value.decor_mut().set_prefix(prefix);
            }
            if let Some(suffix) = existing.decor().suffix().cloned() {
                value.decor_mut().set_suffix(suffix);
            }
            *existing = value;
        }
        Some(item) => *item = Item::Value(value),
        None => {
            table.insert(key, Item::Value(value));
        }
    }
}

fn set_bool_if_changed(table: &mut TomlTable, key: &str, value: bool) {
    if let Some(Item::Value(Value::Boolean(existing))) = table.get(key) {
        if *existing.value() == value {
            return;
        }
    }
    set_item_value(table, key, Value::from(value));
}

fn set_string_if_changed(table: &mut TomlTable, key: &str, value: &str) {
    if let Some(Item::Value(Value::String(existing))) = table.get(key) {
        if existing.value() == value {
            return;
        }
    }
    set_item_value(table, key, Value::from(value));
}

fn set_optional_u16_if_changed(table: &mut TomlTable, key: &str, value: Option<u16>) {
    match value {
        Some(value) => {
            if let Some(Item::Value(Value::Integer(existing))) = table.get(key) {
                if *existing.value() == value as i64 {
                    return;
                }
            }
            set_item_value(table, key, Value::from(value as i64));
        }
        None => {
            table.remove(key);
        }
    }
}

fn apply_config_to_document(doc: &mut DocumentMut, config: &AppConfig) {
    let root = doc.as_table_mut();
    set_string_if_changed(
        root,
        "projects_file",
        &config.projects_file.to_string_lossy(),
    );
    set_bool_if_changed(root, "compact_timeline", config.compact_timeline);
    set_bool_if_changed(root, "show_archived", config.show_archived);
    set_string_if_changed(root, "theme", config.theme.as_str());
    set_string_if_changed(root, "date_format", &config.date_format);
    set_string_if_changed(root, "week_start", config.week_start.as_str());
    set_optional_u16_if_changed(root, "tasks_window_percent", config.tasks_window_percent);
    match &config.ntfy_topic {
        Some(topic) => set_string_if_changed(root, "ntfy_topic", topic),
        None => {
            root.remove("ntfy_topic");
        }
    }
    if !matches!(root.get("column_visibility"), Some(Item::Table(_))) {
        root.insert("column_visibility", Item::Table(TomlTable::new()));
    }
    if let Some(Item::Table(tbl)) = root.get_mut("column_visibility") {
        set_bool_if_changed(tbl, "assigned_to", config.column_visibility.assigned_to);
        set_bool_if_changed(tbl, "start_date", config.column_visibility.start_date);
        set_bool_if_changed(tbl, "end_date", config.column_visibility.end_date);
        set_bool_if_changed(tbl, "duration", config.column_visibility.duration);
        set_bool_if_changed(tbl, "progress", config.column_visibility.progress);
        set_bool_if_changed(tbl, "dependencies", config.column_visibility.dependencies);
    }
}

fn write_file_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    static WRITE_ID: AtomicU64 = AtomicU64::new(0);
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    let temp_path = parent.join(format!(".tmp-{}-{}.tmp", std::process::id(), WRITE_ID.fetch_add(1, Ordering::Relaxed)));
    let result = (|| -> io::Result<()> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)] {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temp_path)?;
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp_path, path)?;
        #[cfg(unix)]
        if let Ok(directory) = fs::File::open(parent) { let _ = directory.sync_all(); }
        Ok(())
    })();
    if result.is_err() { let _ = fs::remove_file(&temp_path); }
    result
}

fn write_config_file(path: &Path, config: &AppConfig) -> io::Result<()> {
    let mut doc = DocumentMut::new();
    apply_config_to_document(&mut doc, config);
    write_file_atomic(path, doc.to_string().as_bytes())
}

fn save_config_preserving_edits(path: &Path, config: &AppConfig) -> io::Result<()> {
    let text = fs::read_to_string(path)?;
    let mut doc = text
        .parse::<DocumentMut>()
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
    apply_config_to_document(&mut doc, config);
    write_file_atomic(path, doc.to_string().as_bytes())
}

impl App {
    fn empty(config_path: PathBuf, config: AppConfig) -> Self {
        let data_path = config.projects_file.clone();
        Self {
            all_projects: AllProjectsData {
                projects: vec![],
                active_project_index: 0,
                todo_list: vec![],
            },
            current_project_index: 0,
            today: Local::now().date_naive(),
            table_state: TableState::default(),
            todo_list_state: ListState::default(),
            input_mode: InputMode::Normal,
            focus_area: FocusArea::Tasks,
            selected_task_field: TaskField::Name,
            input_buffer: String::new(),
            next_task_id: 1,
            should_quit: false,
            status_message: "Welcome! Press 'q' to quit.".to_string(),
            gantt_area_width: 0,
            workspace_width: 0,
            tasks_table_width: u16::MAX,
            maximized_window: None,
            split_resize_gesture: false,
            history: vec![],
            redo_history: vec![],
            config,
            config_path,
            current_file_path: data_path,
            todo_list_open: false,
            todo_modal_return_focus: None,
            task_modal_open: false,
            task_modal_field: TaskField::Name,
            comment_scroll: 0,
            comment_max_scroll: 0,
            comment_viewport_height: 0,
            highlight_mode: HighlightMode::Today,
            is_dirty: false,
            quit_pending: false,
            confirm_delete_project: false,
            deleted_projects: vec![],
            help_open: false,
            help_scroll: 0,
            error_modal: None,
            editing_todo_name: false,
            editing_subtask: false,
            todo_subtask_index: None,
            column_config_open: false,
            column_config_selected: 0,
            date_picker: None,
            file_snapshot: None,
            save_conflict_pending: false,
        }
    }

    fn new() -> Result<Self, String> {
        let (config_path, config) = load_or_create_config()?;
        Self::from_path(config_path, config).map_err(|error| error.to_string())
    }

    fn from_path(config_path: PathBuf, config: AppConfig) -> io::Result<Self> {
        let mut app = Self::empty(config_path, config);
        let data_path = app.current_file_path.clone();
        match app.load_all_projects() {
            Ok(()) => app.status_message = format!("Projects loaded successfully from {}.", app.current_file_path.display()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                if let Some(parent) = data_path.parent().filter(|p| !p.as_os_str().is_empty()) {
                    fs::create_dir_all(parent)?;
                }
                app.add_default_project();
                if app.config.ntfy_topic.is_none() {
                    app.config.ntfy_topic = Some(format!("gantt-cli-{}", Local::now().timestamp() % 1000000));
                }
                app.save_all_projects()?;
            }
            Err(error) => return Err(io::Error::new(error.kind(), format!(
                "Cannot load {}: {}. The existing file has been left unchanged.", app.current_file_path.display(), error))),
        }
        if app.config.ntfy_topic.is_none() {
            app.config.ntfy_topic = Some(format!("gantt-cli-{}", Local::now().timestamp() % 1000000));
        }

        if !app.get_current_project().tasks.is_empty() { app.table_state.select(Some(0)); }
        else { app.focus_area = FocusArea::Project(ProjectField::Name); }
        app.recalculate_schedule();
        Ok(app)
    }

    fn add_default_project(&mut self) {
        let mut default_project = ProjectData {
            project_name: "New Project".to_string(),
            project_start_date: self.today,
            project_end_date: None,
            day_offset: 0,
            tasks: vec![],
            archived: false,
        };
        let mut task1 = Task::new_blank(1, "Requirement Gathering", "Alice");
        task1.progress = 100;
        task1.duration_constraint = Duration::try_days(5);
        let mut task2 = Task::new_blank(2, "UI/UX Design", "Bob");
        task2.progress = 50;
        task2.duration_constraint = Duration::try_days(7);
        task2.depend_on_constraints.insert(1);
        default_project.tasks.push(task1);
        default_project.tasks.push(task2);
        
        self.all_projects.projects.push(default_project);
        self.current_project_index = self.all_projects.projects.len() - 1;
        self.history.clear();
        self.redo_history.clear();
        self.is_dirty = true;
    }

    fn add_new_project(&mut self) {
        if let Err(error) = self.save_all_projects() {
            self.show_error(format!("Project not created: {}", error));
            return;
        }
        let new_project_name = format!("New Project {}", self.all_projects.projects.len() + 1);
        let new_project = ProjectData {
            project_name: new_project_name.clone(),
            project_start_date: Local::now().date_naive(),
            project_end_date: None,
            day_offset: 0,
            tasks: vec![],
            archived: false,
        };
        self.save_state_for_undo();
        self.all_projects.projects.push(new_project);
        self.current_project_index = self.all_projects.projects.len() - 1;
        self.recalculate_schedule();
        self.table_state.select(None); // Deselect any task
        self.focus_area = FocusArea::Project(ProjectField::Name); // Focus on new project name
        self.status_message = format!("New project '{}' created.", new_project_name);
        self.is_dirty = true;
    }

    fn delete_current_project(&mut self) {
        if self.all_projects.projects.len() <= 1 {
            self.show_error("Cannot delete the only project.");
            return;
        }

        self.save_state_for_undo();
        let removed_project = self.all_projects.projects.remove(self.current_project_index);
        self.deleted_projects.push(removed_project.clone());

        // Adjust index
        if self.current_project_index >= self.all_projects.projects.len() {
            self.current_project_index = self.all_projects.projects.len() - 1;
        }
        self.recalculate_schedule();
        self.status_message = format!("Deleted project '{}'. Press Ctrl+u to restore.", removed_project.project_name);
        self.is_dirty = true;
    }

    fn restore_deleted_project(&mut self) {
        if !self.deleted_projects.is_empty() {
            self.save_state_for_undo();
            let project = self.deleted_projects.pop().unwrap();
            self.all_projects.projects.push(project.clone());
            self.current_project_index = self.all_projects.projects.len() - 1;
            self.recalculate_schedule();
            self.status_message = format!("Restored project '{}'.", project.project_name);
            self.is_dirty = true;
        } else {
            self.status_message = "No deleted projects to restore.".to_string();
        }
    }

    fn archive_current_project(&mut self) {
        let was_archived = self.get_current_project().archived;
        let project_name = self.get_current_project().project_name.clone();
        self.save_state_for_undo();
        self.get_current_project_mut().archived = !was_archived;
        self.is_dirty = true;

        if !was_archived && !self.config.show_archived {
            // Just archived — navigate away to a non-archived project
            let non_archived_count = self.all_projects.projects.iter().filter(|p| !p.archived).count();
            if non_archived_count == 0 {
                // All projects are now archived; reveal them
                self.config.show_archived = true;
                self.status_message = format!("Archived '{}'. All projects archived — showing archived projects.", project_name);
            } else {
                // Move to the next non-archived project
                let start = self.current_project_index;
                let len = self.all_projects.projects.len();
                let mut idx = (start + 1) % len;
                while idx != start {
                    if !self.all_projects.projects[idx].archived {
                        break;
                    }
                    idx = (idx + 1) % len;
                }
                self.current_project_index = idx;
                self.recalculate_schedule();
                self.table_state.select(if self.get_current_project().tasks.is_empty() { None } else { Some(0) });
                self.status_message = format!("Archived '{}'. Press Ctrl+b to view archived projects.", project_name);
            }
        } else if was_archived {
            self.status_message = format!("Unarchived '{}'.", project_name);
        } else {
            self.status_message = format!("Archived '{}'.", project_name);
        }
    }

    fn push_todo_to_phone(&mut self) {
        let topic = self.config.ntfy_topic.clone().unwrap_or_else(|| "gantt-cli-default".to_string());
        let url = format!("https://ntfy.sh/{}", topic);
        
        if self.all_projects.todo_list.is_empty() {
            self.status_message = "Todo list is empty!".to_string();
            return;
        }

        let top_three_finished = self.all_projects.todo_list.iter()
            .take(3)
            .all(|t| t.completed);

        let mut priority_body = String::new();
        let mut future_body = String::new();
        let mut completed_body = String::new();

        for (i, item) in self.all_projects.todo_list.iter().enumerate() {
            let mut item_str = String::new();
            
            if item.completed {
                item_str.push_str(&format!("✅ **{}**\n", item.text));
                for sub in &item.subtasks {
                    let cb = if sub.completed { "☑" } else { "☐" };
                    item_str.push_str(&format!("  {} {}\n", cb, sub.text));
                }
                item_str.push_str("\n");
                completed_body.push_str(&item_str);
            } else {
                let is_dimmed = i >= 3 && !top_three_finished;

                if is_dimmed {
                    item_str.push_str(&format!("◌ _**{}**_\n", item.text));
                    for sub in &item.subtasks {
                        let cb = if sub.completed { "☑" } else { "☐" };
                        item_str.push_str(&format!("  _{} {}_\n", cb, sub.text));
                    }
                    item_str.push_str("\n");
                    future_body.push_str(&item_str);
                } else {
                    let prefix = if i < 3 { "🔥 " } else { "• " };
                    item_str.push_str(&format!("{}**{}**\n", prefix, item.text));
                    for sub in &item.subtasks {
                        let cb = if sub.completed { "☑" } else { "☐" };
                        item_str.push_str(&format!("  {} {}\n", cb, sub.text));
                    }
                    item_str.push_str("\n");
                    priority_body.push_str(&item_str);
                }
            }
        }

        // Use a zero-width space to force the leading newline to be respected by mobile apps
        let mut body = String::from("\u{200B}\n");
        if !priority_body.is_empty() {
            body.push_str("#### ⚡ PRIORITY\n");
            body.push_str(&priority_body);
        }
        if !future_body.is_empty() {
            body.push_str("#### ◌ FUTURE\n");
            body.push_str(&future_body);
        }
        if !completed_body.is_empty() {
            body.push_str("#### ✅ DONE\n");
            body.push_str(&completed_body);
        }

        self.status_message = "Pushing to phone...".to_string();
        
        match ureq::post(&url)
            .set("Title", "Gantt-CLI Todo List")
            .set("Markdown", "yes")
            .set("Tags", "clipboard,calendar")
            .send_string(&body) 
        {
            Ok(_) => {
                self.status_message = format!("Todo list pushed to ntfy.sh/{}", topic);
            },
            Err(e) => {
                self.show_error(format!("Failed to push: {}", e));
            }
        }
    }

    fn show_error(&mut self, message: impl Into<String>) {
        self.error_modal = Some(ErrorModalState {
            message: message.into(),
            scroll: 0,
        });
    }

    fn get_current_project(&self) -> &ProjectData {
        &self.all_projects.projects[self.current_project_index]
    }

    fn get_current_project_mut(&mut self) -> &mut ProjectData {
        &mut self.all_projects.projects[self.current_project_index]
    }

    fn apply_project_candidate(&mut self, mut candidate: ProjectData) -> bool {
        if let Err(error) = compute_dates_for_project(&mut candidate) {
            self.show_error(constraint_rejection_message(&candidate, error));
            return false;
        }
        self.save_state_for_undo();
        self.all_projects.projects[self.current_project_index] = candidate;
        true
    }

    fn delete_selected_task(&mut self) {
        if let FocusArea::Tasks = self.focus_area {
            if let Some(selected_index) = self.table_state.selected() {
                if selected_index >= self.get_current_project().tasks.len() { return; }
                let mut candidate = self.get_current_project().clone();
                candidate.tasks.remove(selected_index);
                renumber_tasks(&mut candidate);
                if !self.apply_project_candidate(candidate) { return; }
                let new_len = self.get_current_project().tasks.len();
                let (new_selected_index, new_focus_area) = if new_len == 0 {
                    (None, FocusArea::Project(ProjectField::EndDate))
                } else {
                    (Some(selected_index.min(new_len - 1)), self.focus_area)
                };
                if let Some(idx) = new_selected_index {
                    self.table_state.select(Some(idx));
                } else {
                    self.table_state.select(None);
                }
                self.focus_area = new_focus_area;
                self.recalculate_schedule();
            }
        }
    }

    fn move_task_up(&mut self) {
        if let Some(selected_index) = self.table_state.selected() {
            let (my_family_range, target_index) = {
                let tasks = &self.get_current_project().tasks;
                if selected_index == 0 || selected_index >= tasks.len() { return; }

                let my_family_range = self.get_contiguous_family_range(selected_index);
                let my_level = self.get_task_level(&tasks[selected_index]);

                let mut target_index = my_family_range.start - 1;
                while target_index > 0 && self.get_task_level(&tasks[target_index]) > my_level {
                    target_index -= 1;
                }
                if self.get_task_level(&tasks[target_index]) < my_level {
                    return; // Cannot move above parent
                }
                (my_family_range, target_index)
            };

            let new_insert_index = target_index;
            let mut candidate = self.get_current_project().clone();
            let tasks_to_move: Vec<_> = candidate.tasks.drain(my_family_range).collect();
            candidate.tasks.splice(new_insert_index..new_insert_index, tasks_to_move);
            renumber_tasks(&mut candidate);
            if !self.apply_project_candidate(candidate) { return; }
            self.table_state.select(Some(new_insert_index));
            self.recalculate_schedule();
        }
    }

    fn move_task_down(&mut self) {
        if let Some(selected_index) = self.table_state.selected() {
            let (my_family_range, target_index) = {
                let tasks = &self.get_current_project().tasks;
                let tasks_len = tasks.len();
                if selected_index >= tasks_len { return; }

                let my_family_range = self.get_contiguous_family_range(selected_index);
                let my_level = self.get_task_level(&tasks[selected_index]);

                let target_index = my_family_range.end;
                if target_index >= tasks_len { return; }
                if self.get_task_level(&tasks[target_index]) < my_level {
                    return; // Cannot move below parent's children
                }
                (my_family_range, target_index)
            };

            let target_family_range = self.get_contiguous_family_range(target_index);
            let new_insert_index = target_family_range.end - my_family_range.len();
            let mut candidate = self.get_current_project().clone();
            let tasks_to_move: Vec<_> = candidate.tasks.drain(my_family_range).collect();
            candidate.tasks.splice(new_insert_index..new_insert_index, tasks_to_move);
            renumber_tasks(&mut candidate);
            if !self.apply_project_candidate(candidate) { return; }
            self.table_state.select(Some(new_insert_index));
            self.recalculate_schedule();
        }
    }

    fn recalculate_schedule(&mut self) {
        self.next_task_id = self.get_current_project().tasks.iter().map(|t| t.id).max().unwrap_or(0).saturating_add(1);
        let error = compute_dates_for_project(self.get_current_project_mut()).err();
        if let Some(error) = error {
            let detail = schedule_error_detail(self.get_current_project(), error);
            self.show_error(format!("Some tasks could not be scheduled: {}.", detail));
        }
        self.normalize_selection();
    }

    fn normalize_selection(&mut self) {
        let count = self.get_current_project().tasks.len();
        if count == 0 {
            self.table_state.select(None);
            if self.focus_area == FocusArea::Tasks {
                self.focus_area = FocusArea::Project(ProjectField::Name);
                self.input_mode = InputMode::Normal;
            }
        } else if let Some(index) = self.table_state.selected() {
            self.table_state.select(Some(index.min(count - 1)));
        } else if self.focus_area == FocusArea::Tasks { self.table_state.select(Some(0)); }
        let todo_count = self.all_projects.todo_list.len();
        if todo_count == 0 {
            self.todo_list_state.select(None);
            self.todo_subtask_index = None;
            self.editing_todo_name = false;
            self.editing_subtask = false;
        } else if let Some(index) = self.todo_list_state.selected() {
            let index = index.min(todo_count - 1);
            self.todo_list_state.select(Some(index));
            if let Some(sub_index) = self.todo_subtask_index {
                let len = self.all_projects.todo_list[index].subtasks.len();
                self.todo_subtask_index = if len == 0 { None } else { Some(sub_index.min(len - 1)) };
            }
        }
        self.normalize_selected_task_field();
    }

    fn normalize_selected_task_field(&mut self) {
        if !task_field_enabled(self, self.selected_task_field) {
            self.selected_task_field = TaskField::Name;
            return;
        }
        if !task_field_fits_window(self, self.selected_task_field) {
            let rightmost = TASK_FIELDS
                .iter()
                .copied()
                .filter(|&field| !matches!(field, TaskField::Link | TaskField::Comment))
                .filter(|&field| task_field_enabled(self, field) && task_field_fits_window(self, field))
                .max_by_key(|&field| task_field_column_index(field));
            self.selected_task_field = rightmost.unwrap_or(TaskField::Name);
        }
    }

    fn refresh_tasks_table_width(&mut self) {
        let new_width = match self.maximized_window {
            Some(WorkspaceWindow::Tasks) => {
                if self.workspace_width == 0 {
                    return;
                }
                self.workspace_width.saturating_sub(2)
            }
            Some(WorkspaceWindow::Timeline) => u16::MAX,
            None => {
                if self.workspace_width == 0 {
                    return;
                }
                let ideal_left_width: u16 = calculate_column_widths(self).iter().sum();
                let (left_width, _) = split_window_widths(
                    self.workspace_width,
                    ideal_left_width,
                    self.config.tasks_window_percent,
                );
                left_width.saturating_sub(2)
            }
        };
        self.tasks_table_width = new_width;
        self.normalize_selected_task_field();
    }

    fn resize_tasks_window(&mut self, delta: i32) {
        if self.maximized_window.is_some() || self.workspace_width == 0 {
            return;
        }
        let total_width = self.workspace_width;
        let ideal_left_width: u16 = calculate_column_widths(self).iter().sum();
        let (current_left, _) = split_window_widths(
            total_width,
            ideal_left_width,
            self.config.tasks_window_percent,
        );
        let current_percent = ((current_left as u32 * 100 + (total_width as u32 / 2)) / total_width as u32) as i32;
        let new_percent = (current_percent + delta).clamp(1, 99) as u16;
        let (new_left, _) = split_window_widths(
            total_width,
            ideal_left_width,
            Some(new_percent),
        );
        if new_left == current_left {
            return;
        }
        if !self.split_resize_gesture {
            self.save_state_for_undo();
            self.split_resize_gesture = true;
        }
        self.config.tasks_window_percent = Some(new_percent);
        self.is_dirty = true;
        self.tasks_table_width = new_left.saturating_sub(2);
        self.normalize_selected_task_field();
        let tasks_percent = ((new_left as u32 * 100 + (total_width as u32 / 2)) / total_width as u32).min(100);
        let timeline_percent = 100u32.saturating_sub(tasks_percent);
        self.status_message = format!(
            "Tasks Window {}% / Timeline Window {}%.",
            tasks_percent, timeline_percent
        );
    }

    fn toggle_maximize(&mut self, target: WorkspaceWindow) {
        self.maximized_window = if self.maximized_window == Some(target) {
            None
        } else {
            Some(target)
        };
        self.status_message = match self.maximized_window {
            Some(WorkspaceWindow::Tasks) => "Tasks Window maximized. Press '{' to restore.".to_string(),
            Some(WorkspaceWindow::Timeline) => "Timeline Window maximized. Press '}' to restore.".to_string(),
            None => "Restored split view.".to_string(),
        };
        self.refresh_tasks_table_width();
    }

    fn reset_split(&mut self) {
        let had_percent = self.config.tasks_window_percent.is_some();
        let was_maximized = self.maximized_window.is_some();
        if !had_percent && !was_maximized {
            self.status_message = "Split is already auto-fit.".to_string();
            return;
        }
        if had_percent {
            self.save_state_for_undo();
            self.is_dirty = true;
        }
        self.config.tasks_window_percent = None;
        self.maximized_window = None;
        self.refresh_tasks_table_width();
        self.status_message = "Split reset to auto-fit.".to_string();
    }

    fn save_all_projects(&mut self) -> io::Result<()> { self.save_projects(false) }

    fn save_projects(&mut self, overwrite_conflict: bool) -> io::Result<()> {
        if !overwrite_conflict && self.file_was_modified_externally()? {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists,
                "The data file changed externally. Use Ctrl+s twice to confirm overwriting it."));
        }
        self.all_projects.active_project_index = self.current_project_index;
        let json_data = serde_json::to_vec_pretty(&self.all_projects)?;
        let path = self.current_file_path.clone();
        let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new(".")).to_path_buf();
        static SAVE_ID: AtomicU64 = AtomicU64::new(0);
        let temp_path = parent.join(format!(".projects-{}-{}.tmp", std::process::id(), SAVE_ID.fetch_add(1, Ordering::Relaxed)));
        let result = (|| -> io::Result<()> {
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)] {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(&temp_path)?;
            file.write_all(&json_data)?;
            file.sync_all()?;
            drop(file);
            if !overwrite_conflict && self.file_was_modified_externally()? {
                return Err(io::Error::new(io::ErrorKind::AlreadyExists, "The data file changed during saving."));
            }
            save_config_preserving_edits(&self.config_path, &self.config)?;
            fs::rename(&temp_path, &path)?;
            #[cfg(unix)]
            if let Ok(directory) = fs::File::open(&parent) { let _ = directory.sync_all(); }
            Ok(())
        })();
        if result.is_err() { let _ = fs::remove_file(&temp_path); }
        result?;
        self.file_snapshot = Some(json_data);
        self.is_dirty = false;
        self.quit_pending = false;
        self.save_conflict_pending = false;
        self.status_message = format!("Saved to {}.", self.current_file_path.display());
        Ok(())
    }

    fn load_all_projects(&mut self) -> io::Result<()> {
        let json_data = fs::read(&self.current_file_path)?;
        let mut all_projects: AllProjectsData = serde_json::from_slice(&json_data)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        validate_loaded_data(&mut all_projects)?;
        self.current_project_index = all_projects.active_project_index;
        self.all_projects = all_projects;
        self.history.clear();
        self.redo_history.clear();
        self.file_snapshot = Some(json_data);
        Ok(())
    }

    fn file_was_modified_externally(&self) -> io::Result<bool> {
        match fs::read(&self.current_file_path) {
            Ok(current) => Ok(self.file_snapshot.as_ref() != Some(&current)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(self.file_snapshot.is_some()),
            Err(error) => Err(error),
        }
    }

    fn save_state_for_undo(&mut self) {
        self.all_projects.active_project_index = self.current_project_index;
        self.history.push(HistoryState {
            all_projects: self.all_projects.clone(),
            deleted_projects: self.deleted_projects.clone(),
            config: self.config.clone(),
        });
        self.redo_history.clear();
        self.is_dirty = true;
    }

    fn undo(&mut self) {
        if let Some(previous_state) = self.history.pop() {
            self.all_projects.active_project_index = self.current_project_index;
            self.redo_history.push(HistoryState {
                all_projects: self.all_projects.clone(),
                deleted_projects: self.deleted_projects.clone(),
                config: self.config.clone(),
            });
            self.deleted_projects = previous_state.deleted_projects;
            self.config = previous_state.config;
            self.all_projects = previous_state.all_projects;
            self.current_project_index = self.all_projects.active_project_index;
            self.recalculate_schedule();
            self.refresh_tasks_table_width();
            self.status_message = "Undo successful.".to_string();
            self.is_dirty = true;
        } else {
            self.status_message = "Nothing to undo.".to_string();
        }
    }

    fn redo(&mut self) {
        if let Some(next_state) = self.redo_history.pop() {
            self.all_projects.active_project_index = self.current_project_index;
            self.history.push(HistoryState {
                all_projects: self.all_projects.clone(),
                deleted_projects: self.deleted_projects.clone(),
                config: self.config.clone(),
            });
            self.deleted_projects = next_state.deleted_projects;
            self.config = next_state.config;
            self.all_projects = next_state.all_projects;
            self.current_project_index = self.all_projects.active_project_index;
            self.recalculate_schedule();
            self.refresh_tasks_table_width();
            self.status_message = "Redo successful.".to_string();
            self.is_dirty = true;
        } else {
            self.status_message = "Nothing to redo.".to_string();
        }
    }

    fn toggle_todo_list(&mut self) {
        if self.todo_list_open {
            self.close_todo_modal();
        } else {
            self.todo_modal_return_focus = Some(self.focus_area);
            self.todo_list_open = true;
            if self.todo_list_state.selected().is_none() && !self.all_projects.todo_list.is_empty() {
                self.todo_list_state.select(Some(0));
            }
            self.sync_project_with_todo_selection();
        }
    }

    fn close_todo_modal(&mut self) {
        self.todo_list_open = false;
        self.focus_area = self.todo_modal_return_focus.take().unwrap_or(FocusArea::Tasks);
        self.todo_subtask_index = None;
        self.editing_todo_name = false;
        self.editing_subtask = false;
        self.input_mode = InputMode::Normal;
        self.input_buffer.clear();
    }

    fn open_task_modal(&mut self) {
        let has_selected_task = self.focus_area == FocusArea::Tasks
            && self.table_state.selected()
                .and_then(|index| self.get_current_project().tasks.get(index))
                .is_some();
        if !has_selected_task {
            self.status_message = "Select a task to open the Task Modal.".to_string();
            return;
        }
        self.task_modal_field = self.selected_task_field;
        self.task_modal_open = true;
        self.input_mode = InputMode::Normal;
        self.input_buffer.clear();
        self.comment_scroll = 0;
        self.comment_max_scroll = 0;
        self.comment_viewport_height = 0;
    }

    fn close_task_modal(&mut self) {
        self.task_modal_open = false;
        self.focus_area = FocusArea::Tasks;
        self.selected_task_field = self.task_modal_field;
        self.normalize_selected_task_field();
        self.input_mode = InputMode::Normal;
        self.input_buffer.clear();
        self.comment_scroll = 0;
        self.comment_max_scroll = 0;
        self.comment_viewport_height = 0;
    }

    fn add_selected_task_to_todo(&mut self) {
        if let Some(idx) = self.table_state.selected() {
            let task_name = self.get_current_project().tasks[idx].name.clone();
            if self.all_projects.todo_list.iter().any(|t| t.text == task_name) {
                self.status_message = format!("Task '{}' is already in the todo list.", task_name);
            } else {
                self.save_state_for_undo();
                self.all_projects.todo_list.push(TodoItem { text: task_name.clone(), completed: false, subtasks: vec![] });
                self.status_message = format!("Task '{}' added to todo list.", task_name);
                self.is_dirty = true;
                            }
        }
    }

    fn remove_selected_todo_item(&mut self) {
        if let Some(idx) = self.todo_list_state.selected() {
            if idx < self.all_projects.todo_list.len() {
                self.save_state_for_undo();
                let removed = self.all_projects.todo_list.remove(idx);
                if self.all_projects.todo_list.is_empty() {
                    self.todo_list_state.select(None);
                } else if idx >= self.all_projects.todo_list.len() {
                    self.todo_list_state.select(Some(self.all_projects.todo_list.len() - 1));
                }
                self.status_message = format!("Item '{}' removed from todo list.", removed.text);
                self.is_dirty = true;
                            }
        }
    }

    fn clear_completed_todo_items(&mut self) {
        if self.all_projects.todo_list.iter().any(|t| t.completed) {
            self.save_state_for_undo();
            self.all_projects.todo_list.retain(|t| !t.completed);
            self.todo_list_state.select(None);
            self.status_message = "Cleared all completed todo items.".to_string();
            self.is_dirty = true;
                    } else {
            self.status_message = "No completed items to clear.".to_string();
        }
    }

    fn move_todo_item_up(&mut self) {
        if let Some(idx) = self.todo_list_state.selected() {
            if idx > 0 {
                self.save_state_for_undo();
                self.all_projects.todo_list.swap(idx, idx - 1);
                self.todo_list_state.select(Some(idx - 1));
                self.is_dirty = true;
                            }
        }
    }

    fn move_todo_item_down(&mut self) {
        if let Some(idx) = self.todo_list_state.selected() {
            if idx < self.all_projects.todo_list.len() - 1 {
                self.save_state_for_undo();
                self.all_projects.todo_list.swap(idx, idx + 1);
                self.todo_list_state.select(Some(idx + 1));
                self.is_dirty = true;
                            }
        }
    }

    fn sync_project_with_todo_selection(&mut self) {
        let task_name = if let Some(idx) = self.todo_list_state.selected() {
            self.all_projects.todo_list.get(idx).map(|t| t.text.clone())
        } else {
            None
        };

        if let Some(name) = task_name {
            // Check current project first
            if let Some(task_idx) = self.get_current_project().tasks.iter().position(|t| t.name == name) {
                self.table_state.select(Some(task_idx));
                return;
            }

            // Search other projects
            let mut target_project_and_task = None;
            for (i, project) in self.all_projects.projects.iter().enumerate() {
                if let Some(task_idx) = project.tasks.iter().position(|t| t.name == name) {
                    target_project_and_task = Some((i, task_idx, project.project_name.clone()));
                    break;
                }
            }

            if let Some((proj_idx, task_idx, proj_name)) = target_project_and_task {
                self.current_project_index = proj_idx;
                self.recalculate_schedule();
                self.table_state.select(Some(task_idx));
                self.status_message = format!("Jumped to project '{}' for task '{}'.", proj_name, name);
            }
        }
    }

    fn next_project(&mut self) {
        let len = self.all_projects.projects.len();
        if len <= 1 {
            self.status_message = "No other projects to switch to.".to_string();
            return;
        }
        let start = self.current_project_index;
        let mut idx = (start + 1) % len;
        while idx != start {
            let skip = !self.config.show_archived && self.all_projects.projects[idx].archived;
            if !skip { break; }
            idx = (idx + 1) % len;
        }
        if idx == start {
            self.status_message = "No other projects to switch to.".to_string();
            return;
        }
        if let Err(error) = self.save_all_projects() {
            self.show_error(format!("Project not switched: {}", error));
            return;
        }
        self.current_project_index = idx;
        self.status_message = format!("Switched to project: {}", self.get_current_project().project_name);
        self.recalculate_schedule();
        self.table_state.select(Some(0));
    }

    fn previous_project(&mut self) {
        let len = self.all_projects.projects.len();
        if len <= 1 {
            self.status_message = "No other projects to switch to.".to_string();
            return;
        }
        let start = self.current_project_index;
        let mut idx = (start + len - 1) % len;
        while idx != start {
            let skip = !self.config.show_archived && self.all_projects.projects[idx].archived;
            if !skip { break; }
            idx = (idx + len - 1) % len;
        }
        if idx == start {
            self.status_message = "No other projects to switch to.".to_string();
            return;
        }
        if let Err(error) = self.save_all_projects() {
            self.show_error(format!("Project not switched: {}", error));
            return;
        }
        self.current_project_index = idx;
        self.status_message = format!("Switched to project: {}", self.get_current_project().project_name);
        self.recalculate_schedule();
        self.table_state.select(Some(0));
    }

    fn move_project_forward(&mut self) {
        if self.current_project_index < self.all_projects.projects.len() - 1 {
            self.save_state_for_undo();
            self.all_projects.projects.swap(self.current_project_index, self.current_project_index + 1);
            self.current_project_index += 1;
            self.status_message = format!("Moved project '{}' forward.", self.get_current_project().project_name);
            self.is_dirty = true;
        }
    }

    fn move_project_backward(&mut self) {
        if self.current_project_index > 0 {
            self.save_state_for_undo();
            self.all_projects.projects.swap(self.current_project_index, self.current_project_index - 1);
            self.current_project_index -= 1;
            self.status_message = format!("Moved project '{}' backward.", self.get_current_project().project_name);
            self.is_dirty = true;
        }
    }

    fn get_task_level(&self, task: &Task) -> u32 {
        task_level_for_project(self.get_current_project(), task)
    }

    fn indent_task(&mut self) {
        if let Some(selected_index) = self.table_state.selected() {
            let tasks = &self.get_current_project().tasks;
            if selected_index >= tasks.len() {
                return;
            }
            let task_id = tasks[selected_index].id;
            let parent_id = tasks[selected_index].child_of_constraint;
            // Indent by one level only: become a child of the previous sibling.
            let Some(previous_sibling_id) = tasks[..selected_index].iter().rev()
                .find(|t| t.child_of_constraint == parent_id)
                .map(|t| t.id) else { return; };

            let mut candidate = self.get_current_project().clone();
            candidate.tasks[selected_index].child_of_constraint = Some(previous_sibling_id);
            reorder_task_tree(&mut candidate);
            if !self.apply_project_candidate(candidate) { return; }
            self.table_state.select(self.get_current_project().tasks.iter().position(|t| t.id == task_id));
            self.recalculate_schedule();
        }
    }

    fn unindent_task(&mut self) {
        if let Some(selected_index) = self.table_state.selected() {
            let current_project = self.get_current_project();
            if selected_index >= current_project.tasks.len() {
                return; // Ensure selected_index is valid
            }
            let selected_task = &current_project.tasks[selected_index];
            let Some(parent_id) = selected_task.child_of_constraint else { return; };
            let task_id = selected_task.id;
            let parent_task_parent_id = current_project.tasks
                .iter()
                .find(|t| t.id == parent_id)
                .and_then(|t| t.child_of_constraint);
            let mut candidate = current_project.clone();
            candidate.tasks[selected_index].child_of_constraint = parent_task_parent_id;
            reorder_task_tree(&mut candidate);
            if !self.apply_project_candidate(candidate) { return; }
            self.table_state.select(self.get_current_project().tasks.iter().position(|t| t.id == task_id));
            self.recalculate_schedule();
        }
    }

    fn add_new_top_level_task(&mut self) -> bool {
        let mut candidate = self.get_current_project().clone();
        let new_task = Task::new_blank(self.next_task_id, "New Task", "Unassigned");
        candidate.tasks.push(new_task); // Add to the end of the list
        let new_task_index = candidate.tasks.len() - 1;
        renumber_tasks(&mut candidate);

        if !self.apply_project_candidate(candidate) { return false; }
        self.recalculate_schedule();
        self.table_state.select(Some(new_task_index));
        self.focus_area = FocusArea::Tasks;
        self.selected_task_field = TaskField::Name;
        self.input_mode = InputMode::Editing;
        self.status_message = "Added new top-level task.".to_string();
        true
    }

    fn add_new_sibling_task(&mut self) -> bool {
        let (parent_id_for_new_task, insert_index) = if let Some(selected_index) = self.table_state.selected() {
            if let Some(selected_task) = self.get_current_project().tasks.get(selected_index) {
                let insert_index = self.get_contiguous_family_range(selected_index).end;
                (selected_task.child_of_constraint, insert_index)
            } else {
                (None, self.get_current_project().tasks.len())
            }
        } else {
            // If nothing is selected, add a top-level task at the end
            (None, self.get_current_project().tasks.len())
        };

        let mut new_task = Task::new_blank(self.next_task_id, "New Task", "Unassigned");
        new_task.child_of_constraint = parent_id_for_new_task;

        let mut candidate = self.get_current_project().clone();
        candidate.tasks.insert(insert_index, new_task);
        renumber_tasks(&mut candidate);

        if !self.apply_project_candidate(candidate) { return false; }
        self.recalculate_schedule();
        self.table_state.select(Some(insert_index));
        self.focus_area = FocusArea::Tasks;
        self.selected_task_field = TaskField::Name;
        self.input_mode = InputMode::Editing;
        self.status_message = "Added new sibling task.".to_string();
        true
    }

    fn add_new_subtask(&mut self) -> bool {
        let Some(selected_index) = self.table_state.selected() else { return false; };
        let Some(parent_task) = self.get_current_project().tasks.get(selected_index) else { return false; };
        let parent_id = parent_task.id;
        let mut new_task = Task::new_blank(0, "New Sub-task", "Unassigned");
        new_task.child_of_constraint = Some(parent_id);

        let mut candidate = self.get_current_project().clone();
        let new_task_index = selected_index + 1;
        candidate.tasks.insert(new_task_index, new_task);
        renumber_tasks(&mut candidate);

        if !self.apply_project_candidate(candidate) { return false; }
        self.recalculate_schedule();
        self.table_state.select(Some(new_task_index));
        self.focus_area = FocusArea::Tasks;
        self.selected_task_field = TaskField::Name;
        self.input_mode = InputMode::Editing;
        true
    }

    fn generate_task_display_ids(&self) -> HashMap<u32, String> {
        task_display_ids_for_project(self.get_current_project())
    }

    fn get_contiguous_family_range(&self, start_index: usize) -> std::ops::Range<usize> {
        let tasks = &self.get_current_project().tasks;
        if start_index >= tasks.len() {
            return start_index..start_index;
        }

        let start_level = self.get_task_level(&tasks[start_index]);
        let mut end_index = start_index + 1;

        while let Some(next_task) = tasks.get(end_index) {
            let next_level = self.get_task_level(next_task);
            if next_level > start_level {
                end_index += 1;
            } else {
                break;
            }
        }
        start_index..end_index
    }
}

// --- DATES AND TASK STRUCTURE ---

fn add_days(date: NaiveDate, days: i64) -> Option<NaiveDate> {
    date.checked_add_signed(Duration::try_days(days)?)
}

fn task_end(start: NaiveDate, duration: i64) -> Option<NaiveDate> {
    if duration < 1 { return None; }
    add_days(start, duration.checked_sub(1)?)
}

fn validate_date_format(format: &str) -> Result<(), String> {
    if format.trim().is_empty() {
        return Err("must not be empty".to_string());
    }
    let mut has_year = false;
    for item in StrftimeItems::new(format) {
        match item {
            FormatItem::Error => return Err("contains an invalid strftime specifier".to_string()),
            FormatItem::Numeric(Numeric::Year | Numeric::YearMod100, _) => has_year = true,
            _ => {}
        }
    }
    if !has_year {
        return Err("must include a year specifier (%Y or %y)".to_string());
    }
    let sample = NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();
    let mut formatted = String::new();
    if std::fmt::Write::write_fmt(&mut formatted, format_args!("{}", sample.format(format))).is_err() {
        return Err("must describe a complete date (day, month, and year)".to_string());
    }
    match NaiveDate::parse_from_str(&formatted, format) {
        Ok(parsed) if parsed == sample => Ok(()),
        _ => Err("must describe a complete date (day, month, and year)".to_string()),
    }
}

fn parse_date_input(value: &str, format: &str) -> Option<NaiveDate> {
    let value = value.trim();
    if value.eq_ignore_ascii_case("today") { return Some(Local::now().date_naive()); }
    let date = NaiveDate::parse_from_str(value, format).ok()?;
    let uses_full_year = StrftimeItems::new(format)
        .any(|item| matches!(item, FormatItem::Numeric(Numeric::Year, _)));
    if uses_full_year && !(1000..=9999).contains(&date.year()) {
        return None;
    }
    Some(date)
}

fn format_date_input(date: NaiveDate, format: &str) -> String {
    date.format(format).to_string()
}

fn parse_duration_input(value: &str, start: NaiveDate) -> Option<i64> {
    let value = value.trim();
    let (number, factor) = match value.as_bytes().last() {
        Some(b'w') => (&value[..value.len()-1], 7),
        Some(b'm') => (&value[..value.len()-1], 30),
        Some(b'y') => (&value[..value.len()-1], 365),
        _ => (value, 1),
    };
    let days = number.parse::<i64>().ok()?.checked_mul(factor)?;
    task_end(start, days)?;
    Some(days)
}

fn parse_progress_input(value: &str) -> Option<u8> {
    value.trim().parse::<u64>().ok().map(|n| n.min(100) as u8)
}

fn alphabetic_id(mut index: usize) -> String {
    let mut letters = Vec::new();
    loop {
        letters.push((b'a' + (index % 26) as u8) as char);
        if index < 26 { break; }
        index = index / 26 - 1;
    }
    letters.into_iter().rev().collect()
}

fn renumber_tasks(project: &mut ProjectData) {
    let ids: HashMap<u32, u32> = project.tasks.iter().enumerate()
        .map(|(index, task)| (task.id, (index + 1) as u32)).collect();
    for (index, task) in project.tasks.iter_mut().enumerate() {
        task.id = (index + 1) as u32;
        task.child_of_constraint = task.child_of_constraint.and_then(|id| ids.get(&id).copied());
        task.depend_on_constraints = task.depend_on_constraints.iter().filter_map(|id| ids.get(id).copied()).collect();
    }
}

fn task_level_for_project(project: &ProjectData, task: &Task) -> u32 {
    let mut level = 0;
    let mut current_parent_id = task.child_of_constraint;

    while let Some(parent_id) = current_parent_id {
        level += 1;
        if let Some(parent_task) = project.tasks.iter().find(|t| t.id == parent_id) {
            current_parent_id = parent_task.child_of_constraint;
        } else {
            break; // Parent task not found, break the loop
        }
    }
    level
}

fn task_display_ids_for_project(project: &ProjectData) -> HashMap<u32, String> {
    let tasks = &project.tasks;
    let mut task_display_ids: HashMap<u32, String> = HashMap::new();

    for (i, task) in tasks.iter().enumerate() {
        let level = task_level_for_project(project, task);
        if let Some(parent_id) = task.child_of_constraint {
            if let Some(parent_display_id) = task_display_ids.get(&parent_id) {
                // Find how many siblings with a smaller index this task has.
                let siblings_before = tasks.iter().take(i)
                    .filter(|t| t.child_of_constraint == Some(parent_id))
                    .count();

                let part = if level % 2 == 1 {
                    // Level 1, 3, 5... use letters
                    alphabetic_id(siblings_before)
                } else {
                    // Level 2, 4, 6... use numbers
                    (siblings_before + 1).to_string()
                };

                let display_id = format!("{}{}", parent_display_id, part);
                task_display_ids.insert(task.id, display_id);
            } else {
                // Parent appears after child in the list or is an orphan
                task_display_ids.insert(task.id, "?".to_string());
            }
        } else {
            // Top-level task.
            let top_level_before = tasks.iter().take(i)
                .filter(|t| t.child_of_constraint.is_none())
                .count();
            task_display_ids.insert(task.id, (top_level_before + 1).to_string());
        }
    }
    task_display_ids
}

fn reorder_task_tree(project: &mut ProjectData) {
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    let mut roots = Vec::new();
    for task in &project.tasks {
        if let Some(parent) = task.child_of_constraint { children.entry(parent).or_default().push(task.id); }
        else { roots.push(task.id); }
    }
    let mut tasks: HashMap<u32, Task> = std::mem::take(&mut project.tasks).into_iter().map(|t| (t.id, t)).collect();
    let mut pending: Vec<u32> = roots.into_iter().rev().collect();
    while let Some(id) = pending.pop() {
        if let Some(task) = tasks.remove(&id) {
            project.tasks.push(task);
            if let Some(ids) = children.get(&id) { pending.extend(ids.iter().rev().copied()); }
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum ConflictCandidate {
    StartDate(u32),
    EndDate(u32),
    Duration(u32),
    Dependency { task: u32, dependency: u32 },
    Parent { task: u32 },
}

fn constraint_rejection_message(project: &ProjectData, error: ScheduleError) -> String {
    format!("Constraint rejected: {}.", schedule_error_detail(project, error))
}

fn schedule_error_detail(project: &ProjectData, error: ScheduleError) -> String {
    if error == ScheduleError::Unsatisfiable {
        if let Some(explanation) = explain_unsatisfiable(project) {
            return format!("{} ({})", error, explanation);
        }
    }
    error.to_string()
}

fn explain_unsatisfiable(project: &ProjectData) -> Option<String> {
    let display_ids = task_display_ids_for_project(project);
    let mut candidates = Vec::new();
    for task in &project.tasks {
        if task.start_date_constraint.is_some() {
            candidates.push(ConflictCandidate::StartDate(task.id));
        }
        if task.end_date_constraint.is_some() {
            candidates.push(ConflictCandidate::EndDate(task.id));
        }
        if task.duration_constraint.is_some() {
            candidates.push(ConflictCandidate::Duration(task.id));
        }
        for &dependency in &task.depend_on_constraints {
            candidates.push(ConflictCandidate::Dependency { task: task.id, dependency });
        }
        if task.child_of_constraint.is_some() {
            candidates.push(ConflictCandidate::Parent { task: task.id });
        }
    }

    let conflicts: Vec<String> = candidates.into_iter()
        .filter(|change| removing_constraint_is_feasible(project, *change))
        .map(|change| describe_conflict(project, &display_ids, change))
        .collect();
    if conflicts.is_empty() {
        return None;
    }
    let label = if conflicts.len() == 1 { "conflicting constraint" } else { "conflicting constraints" };
    Some(format!("{}: {}", label, join_conflict_descriptions(&conflicts)))
}

fn removing_constraint_is_feasible(project: &ProjectData, change: ConflictCandidate) -> bool {
    let mut candidate = project.clone();
    match change {
        ConflictCandidate::StartDate(id) => {
            let Some(task) = candidate.tasks.iter_mut().find(|t| t.id == id) else { return false; };
            task.start_date_constraint = None;
        }
        ConflictCandidate::EndDate(id) => {
            let Some(task) = candidate.tasks.iter_mut().find(|t| t.id == id) else { return false; };
            task.end_date_constraint = None;
        }
        ConflictCandidate::Duration(id) => {
            let Some(task) = candidate.tasks.iter_mut().find(|t| t.id == id) else { return false; };
            task.duration_constraint = None;
        }
        ConflictCandidate::Dependency { task, dependency } => {
            let Some(task) = candidate.tasks.iter_mut().find(|t| t.id == task) else { return false; };
            task.depend_on_constraints.remove(&dependency);
        }
        ConflictCandidate::Parent { task } => {
            let Some(task) = candidate.tasks.iter_mut().find(|t| t.id == task) else { return false; };
            task.child_of_constraint = None;
        }
    }
    solve_project(&candidate).is_ok()
}

fn describe_conflict(project: &ProjectData, display_ids: &HashMap<u32, String>, change: ConflictCandidate) -> String {
    match change {
        ConflictCandidate::StartDate(id) => {
            let date = project.tasks.iter().find(|t| t.id == id)
                .and_then(|t| t.start_date_constraint)
                .unwrap_or(project.project_start_date);
            let mut description = format!(
                "start date constraint ({}) on {}",
                date.format("%Y-%m-%d"),
                task_reference(project, display_ids, id),
            );
            if date < project.project_start_date {
                description.push_str(&format!(
                    ", before the project start date {}",
                    project.project_start_date.format("%Y-%m-%d"),
                ));
            }
            description
        }
        ConflictCandidate::EndDate(id) => {
            let date = project.tasks.iter().find(|t| t.id == id)
                .and_then(|t| t.end_date_constraint)
                .unwrap_or(project.project_start_date);
            let mut description = format!(
                "end date constraint ({}) on {}",
                date.format("%Y-%m-%d"),
                task_reference(project, display_ids, id),
            );
            if date < project.project_start_date {
                description.push_str(&format!(
                    ", before the project start date {}",
                    project.project_start_date.format("%Y-%m-%d"),
                ));
            }
            description
        }
        ConflictCandidate::Duration(id) => {
            let days = project.tasks.iter().find(|t| t.id == id)
                .and_then(|t| t.duration_constraint)
                .map(|d| d.num_days())
                .unwrap_or(0);
            format!(
                "duration constraint ({}) on {}",
                duration_days_label(days),
                task_reference(project, display_ids, id),
            )
        }
        ConflictCandidate::Dependency { task, dependency } => format!(
            "dependency of {} on {}",
            task_reference(project, display_ids, task),
            task_reference(project, display_ids, dependency),
        ),
        ConflictCandidate::Parent { task } => {
            let parent = project.tasks.iter().find(|t| t.id == task)
                .and_then(|t| t.child_of_constraint)
                .unwrap_or(task);
            format!(
                "parent link of {} to {}",
                task_reference(project, display_ids, task),
                task_reference(project, display_ids, parent),
            )
        }
    }
}

fn duration_days_label(days: i64) -> String {
    if days == 1 { "1 day".to_string() } else { format!("{} days", days) }
}

fn task_reference(project: &ProjectData, display_ids: &HashMap<u32, String>, id: u32) -> String {
    let display = display_ids.get(&id).map(String::as_str).unwrap_or("?");
    if let Some(task) = project.tasks.iter().find(|t| t.id == id) {
        format!("task {} '{}'", display, task.name)
    } else {
        format!("task {}", display)
    }
}

fn join_conflict_descriptions(descriptions: &[String]) -> String {
    match descriptions.len() {
        0 => String::new(),
        1 => descriptions[0].clone(),
        2 => format!("{} and {}", descriptions[0], descriptions[1]),
        _ => format!(
            "{}, and {}",
            descriptions[..descriptions.len() - 1].join(", "),
            descriptions[descriptions.len() - 1],
        ),
    }
}

fn to_scheduling_task(task: &Task) -> scheduling::Task {
    let mut result = scheduling::Task::new(scheduling::TaskId(task.id as usize));
    result.start_date_constraint = task.start_date_constraint;
    result.end_date_constraint = task.end_date_constraint;
    result.duration_constraint = task.duration_constraint;
    result.child_of_constraint = task.child_of_constraint.map(|id| scheduling::TaskId(id as usize));
    result.depend_on_constraints = task.depend_on_constraints.iter()
        .map(|&id| scheduling::TaskId(id as usize))
        .collect();
    result
}

fn solve_project(project: &ProjectData) -> Result<scheduling::Schedule, ScheduleError> {
    let tasks: Vec<scheduling::Task> = project.tasks.iter().map(to_scheduling_task).collect();
    scheduling::solve(&tasks, project.project_start_date)
}

fn assign_schedule(project: &mut ProjectData, schedule: &scheduling::Schedule) {
    for task in &mut project.tasks {
        let scheduled = schedule.get(scheduling::TaskId(task.id as usize));
        task.start_date = scheduled.map(|s| s.start_date);
        task.end_date = scheduled.map(|s| s.end_date);
    }
}

fn compute_dates_for_project(project: &mut ProjectData) -> Result<(), ScheduleError> {
    let schedule = solve_project(project)?;
    assign_schedule(project, &schedule);
    Ok(())
}

fn migrate_project_constraints(project: &mut ProjectData) -> io::Result<()> {
    let invalid = |message: &str| io::Error::new(io::ErrorKind::InvalidData, message.to_string());
    let mut ids = HashSet::new();
    for task in &project.tasks {
        if !ids.insert(task.id) { return Err(invalid("Duplicate task IDs in the data file.")); }
    }
    for task in &project.tasks {
        if let Some(parent) = task.child_of_constraint {
            if !ids.contains(&parent) { return Err(invalid("A task refers to a missing parent.")); }
        }
        if task.depend_on_constraints.iter().any(|id| !ids.contains(id)) {
            return Err(invalid("A task refers to a missing dependency."));
        }
    }

    let parent_ids: HashSet<u32> = project.tasks.iter()
        .filter_map(|task| task.child_of_constraint)
        .collect();
    for task in &mut project.tasks {
        task.progress = task.progress.min(100);
        if parent_ids.contains(&task.id) {
            if task.legacy_start_date.is_some() {
                task.start_date_constraint = None;
            }
            if task.legacy_duration.is_some() {
                task.duration_constraint = None;
            }
        } else if let Some(days) = task.legacy_duration.take() {
            let duration = if days >= 1 { Duration::try_days(days) } else { None };
            let Some(duration) = duration else {
                return Err(invalid("A task duration is invalid or exceeds the supported date range."));
            };
            if task.duration_constraint.is_none() {
                task.duration_constraint = Some(duration);
            }
        }
        task.legacy_duration = None;
        task.legacy_start_date = None;
    }

    if let Err(error) = solve_project(project) {
        return Err(invalid(&format!("Invalid project constraints: {}", schedule_error_detail(project, error))));
    }
    Ok(())
}

fn validate_loaded_data(data: &mut AllProjectsData) -> io::Result<()> {
    let invalid = |message: &str| io::Error::new(io::ErrorKind::InvalidData, message.to_string());
    if data.projects.is_empty() { return Err(invalid("The data file contains no projects.")); }
    if data.active_project_index >= data.projects.len() { return Err(invalid("The active project index is out of bounds.")); }
    for project in &mut data.projects {
        migrate_project_constraints(project)?;
        reorder_task_tree(project);
        renumber_tasks(project);
        if let Err(error) = compute_dates_for_project(project) {
            return Err(invalid(&format!(
                "Invalid project constraints after normalization: {}",
                schedule_error_detail(project, error),
            )));
        }
    }
    Ok(())
}

// --- MAIN ---
fn main() -> io::Result<()> {
    let mut app = match App::new() {
        Ok(app) => app,
        Err(message) => {
            eprintln!("Error: {}", message);
            std::process::exit(1);
        }
    };
    setup_terminal()?;
    let result = run_app(&mut app);
    restore_terminal()?;
    result
}

fn run_app(app: &mut App) -> io::Result<()> {
    let mut terminal = Terminal::new(CrosstermBackend::new(stdout()))?;
    terminal.draw(|f| ui(f, app))?;
    while !app.should_quit {
        handle_events(app)?;
        if !app.should_quit {
            terminal.draw(|f| ui(f, app))?;
        }
    }
    Ok(())
}

// --- EVENT HANDLING ---
fn handle_events(app: &mut App) -> io::Result<()> {
    // Blocking wait for first event, then drain all queued events before
    // rendering so key-repeat backlog doesn't trickle through frame by frame.
    dispatch_event(app, event::read()?);
    while event::poll(std::time::Duration::ZERO)? {
        dispatch_event(app, event::read()?);
    }
    Ok(())
}

fn dispatch_event(app: &mut App, ev: Event) {
    if let Event::Key(key) = ev {
        app.today = Local::now().date_naive();
        if key.kind == KeyEventKind::Press {
            let keeps_resize_gesture = app.input_mode == InputMode::Normal
                && !app.help_open
                && app.error_modal.is_none()
                && app.date_picker.is_none()
                && !app.column_config_open
                && !app.task_modal_open
                && !app.todo_list_open
                && app.maximized_window.is_none()
                && !key.modifiers.contains(KeyModifiers::CONTROL)
                && !key.modifiers.contains(KeyModifiers::ALT)
                && matches!(key.code, KeyCode::Char('[') | KeyCode::Char(']'));
            if !keeps_resize_gesture {
                app.split_resize_gesture = false;
            }
            if app.help_open {
                handle_help_modal(app, key);
                app.normalize_selection();
                return;
            }
            if app.error_modal.is_some() {
                handle_error_modal(app, key);
                app.normalize_selection();
                return;
            }
            if app.date_picker.is_some() {
                match app.input_mode {
                    InputMode::Normal => handle_date_picker_normal(app, key),
                    InputMode::Editing => handle_date_picker_editing(app, key),
                }
                app.normalize_selection();
                return;
            }
            match app.input_mode {
                InputMode::Normal => handle_normal_mode(app, key),
                InputMode::Editing => handle_editing_mode(app, key),
            }
            app.normalize_selection();
        }
    }
}

fn open_help(app: &mut App) {
    app.help_open = true;
    app.help_scroll = 0;
}

fn handle_help_modal(app: &mut App, key: KeyEvent) {
    let max_scroll = help_content(Palette::for_theme(app.config.theme))
        .len()
        .saturating_sub(1) as u16;
    match key.code {
        KeyCode::Char('?') | KeyCode::Esc | KeyCode::Char('q') => app.help_open = false,
        KeyCode::Char('j') | KeyCode::Down => {
            app.help_scroll = app.help_scroll.saturating_add(1).min(max_scroll);
        }
        KeyCode::Char('k') | KeyCode::Up => {
            app.help_scroll = app.help_scroll.saturating_sub(1);
        }
        KeyCode::PageDown => {
            app.help_scroll = app.help_scroll.saturating_add(10).min(max_scroll);
        }
        KeyCode::PageUp => {
            app.help_scroll = app.help_scroll.saturating_sub(10);
        }
        KeyCode::Char('g') | KeyCode::Home => app.help_scroll = 0,
        KeyCode::Char('G') | KeyCode::End => app.help_scroll = max_scroll,
        _ => {}
    }
}

fn handle_error_modal(app: &mut App, key: KeyEvent) {
    if matches!(key.code, KeyCode::Esc | KeyCode::Char('q')) {
        app.error_modal = None;
        return;
    }
    if key.code == KeyCode::Char('?') {
        if app.input_mode == InputMode::Normal {
            open_help(app);
        }
        return;
    }
    let Some(modal) = app.error_modal.as_mut() else { return; };
    match key.code {
        KeyCode::Char('j') | KeyCode::Down => {
            modal.scroll = modal.scroll.saturating_add(1);
        }
        KeyCode::Char('k') | KeyCode::Up => {
            modal.scroll = modal.scroll.saturating_sub(1);
        }
        KeyCode::PageDown => {
            modal.scroll = modal.scroll.saturating_add(10);
        }
        KeyCode::PageUp => {
            modal.scroll = modal.scroll.saturating_sub(10);
        }
        KeyCode::Char('g') | KeyCode::Home => modal.scroll = 0,
        KeyCode::Char('G') | KeyCode::End => modal.scroll = u16::MAX,
        _ => {}
    }
}

fn handle_normal_mode(app: &mut App, key: KeyEvent) {
    if app.quit_pending && key.code != KeyCode::Char('q') {
        app.quit_pending = false;
        app.status_message = "Quit cancelled.".to_string();
    }

    let is_ctrl_s = key.modifiers == KeyModifiers::CONTROL && key.code == KeyCode::Char('s');
    if app.save_conflict_pending && !is_ctrl_s {
        app.save_conflict_pending = false;
        app.status_message = "Save cancelled.".to_string();
    }

    if app.confirm_delete_project {
         let is_ctrl_d = key.modifiers == KeyModifiers::CONTROL && key.code == KeyCode::Char('d');
         if !is_ctrl_d {
             app.confirm_delete_project = false;
             app.status_message = "Delete cancelled.".to_string();
         }
    }

    // Handle column config popup
    if app.column_config_open {
        match key.code {
            KeyCode::Char('j') | KeyCode::Down => {
                if app.column_config_selected < 5 { app.column_config_selected += 1; }
            }
            KeyCode::Char('k') | KeyCode::Up => {
                if app.column_config_selected > 0 { app.column_config_selected -= 1; }
            }
            KeyCode::Char(' ') | KeyCode::Enter => {
                app.save_state_for_undo();
                let vis = &mut app.config.column_visibility;
                match app.column_config_selected {
                    0 => vis.assigned_to = !vis.assigned_to,
                    1 => vis.start_date = !vis.start_date,
                    2 => vis.end_date = !vis.end_date,
                    3 => vis.duration = !vis.duration,
                    4 => vis.progress = !vis.progress,
                    5 => vis.dependencies = !vis.dependencies,
                    _ => {}
                }
                app.is_dirty = true;
            }
            KeyCode::Char('?') => open_help(app),
            KeyCode::Esc | KeyCode::Char('\\') => app.column_config_open = false,
            _ => {}
        }
        return;
    }

    // Handle the task modal - it captures all keyboard input while open
    if app.task_modal_open {
        handle_task_modal_normal(app, key);
        return;
    }

    // The todo modal captures all keyboard input while open
    if app.todo_list_open {
        handle_todo_modal_normal(app, key);
        return;
    }

    if key.modifiers == KeyModifiers::CONTROL {
        match key.code {
            KeyCode::Char('s') => {
                match app.save_projects(app.save_conflict_pending) {
                    Ok(()) => {},
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                        app.save_conflict_pending = true;
                        app.status_message = format!("{} Press Ctrl+s again to overwrite, or any other key to cancel.", error);
                    }
                    Err(error) => {
                        app.save_conflict_pending = false;
                        app.show_error(format!("Failed to save projects: {}", error));
                    }
                }
            },
            KeyCode::Char('r') => app.redo(),
            KeyCode::Char('d') => {
                 if app.confirm_delete_project {
                     app.delete_current_project();
                     app.confirm_delete_project = false;
                 } else {
                     app.confirm_delete_project = true;
                     app.status_message = format!("Delete project '{}'? Press Ctrl+d again to confirm.", app.get_current_project().project_name);
                 }
            },
            KeyCode::Char('u') => app.restore_deleted_project(),
            KeyCode::Char('n') => app.move_project_forward(),
            KeyCode::Char('p') => app.move_project_backward(),
            KeyCode::Char('f') => app.push_todo_to_phone(),
            KeyCode::Char('b') => {
                app.save_state_for_undo();
                app.config.show_archived = !app.config.show_archived;
                app.is_dirty = true;
                app.status_message = if app.config.show_archived {
                    "Showing archived projects.".to_string()
                } else {
                    "Hiding archived projects.".to_string()
                };
            },
            _ => {}
        }
        return;
    }

    if app.maximized_window == Some(WorkspaceWindow::Timeline) {
        let allowed = matches!(
            key.code,
            KeyCode::Char('q')
                | KeyCode::Char('?')
                | KeyCode::Char('T')
                | KeyCode::Char('N')
                | KeyCode::Char('P')
                | KeyCode::Char('C')
                | KeyCode::Char('X')
                | KeyCode::Char('u')
                | KeyCode::Char('H')
                | KeyCode::Char('L')
                | KeyCode::Char('t')
                | KeyCode::Char('O')
                | KeyCode::Char('Z')
                | KeyCode::Char('[')
                | KeyCode::Char(']')
                | KeyCode::Char('{')
                | KeyCode::Char('}')
                | KeyCode::Char('=')
        );
        if !allowed {
            return;
        }
    }
    if app.maximized_window == Some(WorkspaceWindow::Tasks)
        && matches!(
            key.code,
            KeyCode::Char('H')
                | KeyCode::Char('L')
                | KeyCode::Char('t')
                | KeyCode::Char('O')
                | KeyCode::Char('Z')
        )
    {
        return;
    }

    match key.code {
        KeyCode::Char('[') => app.resize_tasks_window(-5),
        KeyCode::Char(']') => app.resize_tasks_window(5),
        KeyCode::Char('{') => app.toggle_maximize(WorkspaceWindow::Tasks),
        KeyCode::Char('}') => app.toggle_maximize(WorkspaceWindow::Timeline),
        KeyCode::Char('=') => app.reset_split(),
        KeyCode::Char('q') => {
            if app.is_dirty && !app.quit_pending {
                app.quit_pending = true;
                app.status_message = "Unsaved changes! Press 'q' again to discard changes, or Ctrl+s to save.".to_string();
            } else {
                app.should_quit = true;
            }
        },
        KeyCode::Char('?') => open_help(app),
        KeyCode::Char('\\') => app.column_config_open = true,
        KeyCode::Char('g') => go_to_top(app),
        KeyCode::Char('G') => go_to_bottom(app),
        KeyCode::Char('K') => app.move_task_up(),
        KeyCode::Char('J') => app.move_task_down(),
        KeyCode::Char('j') | KeyCode::Down => navigate_down(app),
        KeyCode::Char('k') | KeyCode::Up => navigate_up(app),
        KeyCode::Char('h') | KeyCode::Left => select_previous_field(app),
        KeyCode::Char('l') | KeyCode::Right => select_next_field(app),
        KeyCode::Char('a') => {
            if app.add_new_sibling_task() {
                load_buffer_for_editing(app);
            }
        },
        KeyCode::Char('>') => app.indent_task(),
        KeyCode::Char('<') => app.unindent_task(),
        KeyCode::Tab => {
            match app.focus_area {
                FocusArea::Project(_) => {
                    app.focus_area = FocusArea::Tasks;
                    if app.table_state.selected().is_none() && !app.get_current_project().tasks.is_empty() {
                        app.table_state.select(Some(0));
                    }
                }
                FocusArea::Tasks => {
                    app.focus_area = FocusArea::Project(ProjectField::Name);
                }
            }
        }
        KeyCode::BackTab => {
            match app.focus_area {
                FocusArea::Project(_) => {
                    app.focus_area = FocusArea::Tasks;
                    if app.table_state.selected().is_none() && !app.get_current_project().tasks.is_empty() {
                        app.table_state.select(Some(0));
                    }
                }
                FocusArea::Tasks => {
                    app.focus_area = FocusArea::Project(ProjectField::Name);
                }
            }
        },
        KeyCode::Char(c) if (c == '`' || c.is_ascii_digit()) && key.modifiers == KeyModifiers::NONE => {
            set_progress_from_shortcut(app, c);
        }
        KeyCode::Char('s') => {
            if app.add_new_subtask() {
                load_buffer_for_editing(app);
            }
        },
        KeyCode::Char('A') => {
            if app.add_new_top_level_task() {
                load_buffer_for_editing(app);
            }
        }
        KeyCode::Char('D') => app.delete_selected_task(),
        KeyCode::Delete => clear_selected_task_constraint(app),
        KeyCode::Char('u') => app.undo(),
        KeyCode::Char('t') => {
            let today_date = app.today; // Capture app.today before mutable borrow
            let current_project = app.get_current_project_mut();
            let days_from_start = (today_date - current_project.project_start_date).num_days();
            current_project.day_offset = days_from_start;
            app.status_message = format!("Jumped to today's date.");
        }
        KeyCode::Char('H') => {
            let day_offset = app.get_current_project().day_offset.saturating_sub(1);
            app.get_current_project_mut().day_offset = day_offset;
            app.status_message = "Moved timeline left by 1 day.".to_string();
        }
        KeyCode::Char('L') => {
            let day_offset = app.get_current_project().day_offset.saturating_add(1);
            app.get_current_project_mut().day_offset = day_offset;
            app.status_message = "Moved timeline right by 1 day.".to_string();
        }
        KeyCode::Char('T') => app.toggle_todo_list(),
        KeyCode::Char('o') => app.open_task_modal(),
        KeyCode::Char('+') => app.add_selected_task_to_todo(),
        KeyCode::Char('N') => app.next_project(),
        KeyCode::Char('P') => app.previous_project(),
        KeyCode::Char('C') => app.add_new_project(),
        KeyCode::Char('O') => {
            app.highlight_mode = match app.highlight_mode {
                HighlightMode::Today => HighlightMode::Urgent,
                HighlightMode::Urgent => HighlightMode::Today,
            };
        },
        KeyCode::Char('Z') => {
            app.save_state_for_undo();
            app.config.compact_timeline = !app.config.compact_timeline;
            app.is_dirty = true;
            app.status_message = if app.config.compact_timeline {
                "Compact timeline (1 char/day). Press Z to switch back.".to_string()
            } else {
                "Normal timeline (3 chars/day). Press Z to switch back.".to_string()
            };
        },
        KeyCode::Char('X') => app.archive_current_project(),
        KeyCode::Enter => {
            match app.focus_area {
                FocusArea::Project(field) => {
                    match field {
                        ProjectField::Name => {
                            app.input_mode = InputMode::Editing;
                            load_buffer_for_editing(app);
                        }
                        ProjectField::StartDate | ProjectField::EndDate => {
                            open_date_picker(app, DatePickerTarget::Project(field));
                        }
                    }
                }
                FocusArea::Tasks => {
                    if let Some(selected_index) = app.table_state.selected() {
                        if app.get_current_project().tasks.get(selected_index).is_some() {
                            match app.selected_task_field {
                                TaskField::StartDate | TaskField::EndDate => {
                                    open_date_picker(app, DatePickerTarget::Task(app.selected_task_field));
                                }
                                _ => {
                                    app.input_mode = InputMode::Editing;
                                    load_buffer_for_editing(app);
                                }
                            }
                        }
                    }
                }
            }
        }
        _ => {}
    }
}

fn handle_date_picker_normal(app: &mut App, key: KeyEvent) {
    let Some(mut picker) = app.date_picker else { return; };
    if key.modifiers.contains(KeyModifiers::CONTROL) || key.modifiers.contains(KeyModifiers::ALT) {
        return;
    }
    match key.code {
        KeyCode::Char('h') | KeyCode::Left => {
            picker.highlighted = add_days(picker.highlighted, -1).unwrap_or(picker.highlighted);
        }
        KeyCode::Char('l') | KeyCode::Right => {
            picker.highlighted = add_days(picker.highlighted, 1).unwrap_or(picker.highlighted);
        }
        KeyCode::Char('k') | KeyCode::Up => {
            picker.highlighted = add_days(picker.highlighted, -7).unwrap_or(picker.highlighted);
        }
        KeyCode::Char('j') | KeyCode::Down => {
            picker.highlighted = add_days(picker.highlighted, 7).unwrap_or(picker.highlighted);
        }
        KeyCode::Char('H') => {
            picker.highlighted = picker.highlighted.checked_sub_months(Months::new(1)).unwrap_or(picker.highlighted);
        }
        KeyCode::Char('L') => {
            picker.highlighted = picker.highlighted.checked_add_months(Months::new(1)).unwrap_or(picker.highlighted);
        }
        KeyCode::Char('K') => {
            picker.highlighted = picker.highlighted.checked_sub_months(Months::new(12)).unwrap_or(picker.highlighted);
        }
        KeyCode::Char('J') => {
            picker.highlighted = picker.highlighted.checked_add_months(Months::new(12)).unwrap_or(picker.highlighted);
        }
        KeyCode::Char('t') => picker.highlighted = app.today,
        KeyCode::Char('i') | KeyCode::Tab => {
            picker.text_editing = true;
            app.date_picker = Some(picker);
            app.input_mode = InputMode::Editing;
            load_buffer_for_editing(app);
            return;
        }
        KeyCode::Enter => {
            let picked = picker.highlighted;
            app.date_picker = Some(picker);
            match apply_date_picker_input(app, &format_date_input(picked, &app.config.date_format.clone())) {
                FieldSaveResult::Invalid => {}
                _ => close_date_picker(app),
            }
            return;
        }
        KeyCode::Backspace | KeyCode::Delete => {
            app.date_picker = Some(picker);
            match apply_date_picker_input(app, "") {
                FieldSaveResult::Invalid => {}
                _ => close_date_picker(app),
            }
            return;
        }
        KeyCode::Char('?') => {
            open_help(app);
            app.date_picker = Some(picker);
            return;
        }
        KeyCode::Esc | KeyCode::Char('q') => {
            close_date_picker(app);
            return;
        }
        _ => {}
    }
    app.date_picker = Some(picker);
}

fn handle_date_picker_editing(app: &mut App, key: KeyEvent) {
    if key.modifiers == KeyModifiers::CONTROL && key.code == KeyCode::Char('w') {
        let buffer = &mut app.input_buffer;
        let last_word_start = buffer.trim_end_matches(|c: char| c.is_whitespace())
            .rfind(|c: char| c.is_whitespace())
            .map_or(0, |i| i + 1);
        buffer.truncate(last_word_start);
        return;
    }
    match key.code {
        KeyCode::Tab => leave_date_picker_text_mode(app),
        KeyCode::Char('i') if key.modifiers == KeyModifiers::NONE || key.modifiers == KeyModifiers::SHIFT => {
            leave_date_picker_text_mode(app);
        }
        KeyCode::Enter => {
            let input = app.input_buffer.clone();
            match apply_date_picker_input(app, &input) {
                FieldSaveResult::Invalid => {}
                _ => close_date_picker(app),
            }
        }
        KeyCode::Esc => leave_date_picker_text_mode(app),
        KeyCode::Char(c) if key.modifiers == KeyModifiers::NONE || key.modifiers == KeyModifiers::SHIFT => {
            app.input_buffer.push(c);
        }
        KeyCode::Backspace => { app.input_buffer.pop(); }
        _ => {}
    }
}

fn leave_date_picker_text_mode(app: &mut App) {
    app.input_buffer.clear();
    app.input_mode = InputMode::Normal;
    if let Some(picker) = app.date_picker.as_mut() {
        picker.text_editing = false;
    }
}

fn close_date_picker(app: &mut App) {
    app.date_picker = None;
    app.input_mode = InputMode::Normal;
    app.input_buffer.clear();
}

fn open_date_picker(app: &mut App, target: DatePickerTarget) {
    let highlighted = initial_date_picker_date(app, target);
    app.input_buffer.clear();
    app.input_mode = InputMode::Normal;
    app.date_picker = Some(DatePickerState { target, highlighted, text_editing: false });
}

fn initial_date_picker_date(app: &App, target: DatePickerTarget) -> NaiveDate {
    let project = app.get_current_project();
    match target {
        DatePickerTarget::Project(ProjectField::StartDate) => project.project_start_date,
        DatePickerTarget::Project(ProjectField::EndDate) => {
            project.project_end_date.unwrap_or(project.project_start_date)
        }
        DatePickerTarget::Task(field) => {
            let task = app.table_state.selected().and_then(|index| project.tasks.get(index));
            match (field, task) {
                (TaskField::StartDate, Some(task)) => task.start_date_constraint.or(task.start_date).unwrap_or(app.today),
                (TaskField::EndDate, Some(task)) => task.end_date_constraint.or(task.end_date).or(task.start_date).unwrap_or(app.today),
                _ => app.today,
            }
        }
        DatePickerTarget::Project(ProjectField::Name) => app.today,
    }
}

fn date_picker_grid(highlighted: NaiveDate, week_start: WeekStart) -> Vec<Vec<NaiveDate>> {
    let leading = (highlighted.weekday().num_days_from_monday() as i64 + 7 - week_start.monday_offset()) % 7;
    let start = add_days(highlighted, -(leading + 21)).unwrap_or(highlighted);
    (0..7)
        .map(|week| {
            (0..7)
                .map(|day| add_days(start, week * 7 + day).unwrap_or(start))
                .collect()
        })
        .collect()
}

fn month_name(month: u32) -> &'static str {
    match month {
        1 => "January",
        2 => "February",
        3 => "March",
        4 => "April",
        5 => "May",
        6 => "June",
        7 => "July",
        8 => "August",
        9 => "September",
        10 => "October",
        11 => "November",
        12 => "December",
        _ => "",
    }
}

fn handle_todo_modal_normal(app: &mut App, key: KeyEvent) {
    if key.modifiers == KeyModifiers::CONTROL {
        if key.code == KeyCode::Char('f') {
            app.push_todo_to_phone();
        }
        return;
    }

    match key.code {
        KeyCode::Char('?') => open_help(app),
        KeyCode::Esc | KeyCode::Char('T') | KeyCode::Char('q') => app.close_todo_modal(),
        KeyCode::Char('K') => app.move_todo_item_up(),
        KeyCode::Char('J') => app.move_todo_item_down(),
        KeyCode::Char('j') | KeyCode::Down => navigate_todo_down(app),
        KeyCode::Char('k') | KeyCode::Up => navigate_todo_up(app),
        KeyCode::Char('h') | KeyCode::Left => app.todo_subtask_index = None,
        KeyCode::Char('l') | KeyCode::Right => {
            if app.todo_subtask_index.is_none() {
                if let Some(idx) = app.todo_list_state.selected() {
                    if app.all_projects.todo_list.get(idx).map(|t| !t.subtasks.is_empty()).unwrap_or(false) {
                        app.todo_subtask_index = Some(0);
                    }
                }
            }
        }
        KeyCode::Char('a') => {
            if let Some(sub_i) = app.todo_subtask_index {
                // Add subtask after current
                if let Some(todo_i) = app.todo_list_state.selected() {
                    app.save_state_for_undo();
                    let insert_pos = sub_i + 1;
                    app.all_projects.todo_list[todo_i].subtasks.insert(insert_pos, SubTask { text: String::new(), completed: false });
                    app.todo_subtask_index = Some(insert_pos);
                    app.editing_subtask = true;
                    app.input_mode = InputMode::Editing;
                    app.input_buffer.clear();
                    app.is_dirty = true;
                }
            } else {
                app.save_state_for_undo();
                app.all_projects.todo_list.push(TodoItem { text: String::new(), completed: false, subtasks: vec![] });
                let new_idx = app.all_projects.todo_list.len() - 1;
                app.todo_list_state.select(Some(new_idx));
                app.editing_todo_name = true;
                app.input_mode = InputMode::Editing;
                app.input_buffer.clear();
                app.is_dirty = true;
            }
        }
        KeyCode::Char('i') => {
            if let Some(todo_i) = app.todo_list_state.selected() {
                app.save_state_for_undo();
                app.all_projects.todo_list[todo_i].subtasks.push(SubTask { text: String::new(), completed: false });
                let sub_i = app.all_projects.todo_list[todo_i].subtasks.len() - 1;
                app.todo_subtask_index = Some(sub_i);
                app.editing_subtask = true;
                app.input_mode = InputMode::Editing;
                app.input_buffer.clear();
                app.is_dirty = true;
            }
        }
        KeyCode::Char('-') => {
            if let Some(sub_i) = app.todo_subtask_index {
                if let Some(todo_i) = app.todo_list_state.selected() {
                    app.save_state_for_undo();
                    let item = &mut app.all_projects.todo_list[todo_i];
                    if sub_i < item.subtasks.len() {
                        item.subtasks.remove(sub_i);
                        if item.subtasks.is_empty() {
                            app.todo_subtask_index = None;
                        } else {
                            app.todo_subtask_index = Some(sub_i.min(item.subtasks.len() - 1));
                        }
                        app.is_dirty = true;
                    }
                }
            } else {
                app.remove_selected_todo_item();
            }
        }
        KeyCode::Char('C') => app.clear_completed_todo_items(),
        KeyCode::Enter => {
            if let Some(sub_i) = app.todo_subtask_index {
                if let Some(todo_i) = app.todo_list_state.selected() {
                    if app.all_projects.todo_list.get(todo_i).map(|t| sub_i < t.subtasks.len()).unwrap_or(false) {
                        app.editing_subtask = true;
                        app.input_mode = InputMode::Editing;
                        load_buffer_for_editing(app);
                    }
                }
            } else if app.todo_list_state.selected().is_some() {
                app.editing_todo_name = true;
                app.editing_subtask = false;
                app.input_mode = InputMode::Editing;
                load_buffer_for_editing(app);
            }
        }
        KeyCode::Char(' ') => {
            if let Some(sub_i) = app.todo_subtask_index {
                // Toggle the selected subtask
                if let Some(idx) = app.todo_list_state.selected() {
                    let can_toggle = app.all_projects.todo_list.get(idx).map(|t| sub_i < t.subtasks.len()).unwrap_or(false);
                    if can_toggle {
                        app.save_state_for_undo();
                        app.all_projects.todo_list[idx].subtasks[sub_i].completed = !app.all_projects.todo_list[idx].subtasks[sub_i].completed;
                        app.is_dirty = true;
                    }
                }
            } else if let Some(idx) = app.todo_list_state.selected() {
                app.save_state_for_undo();
                let mut was_just_finished = false;
                let mut todo_text = String::new();
                if let Some(item) = app.all_projects.todo_list.get_mut(idx) {
                    item.completed = !item.completed;
                    was_just_finished = item.completed;
                    todo_text = item.text.clone();
                    app.is_dirty = true;
                }
                if was_just_finished {
                    let mut target = None;
                    if app.get_current_project().tasks.iter().position(|t| t.name == todo_text).is_some() {
                        target = Some(app.current_project_index);
                    } else {
                        for (p_idx, proj) in app.all_projects.projects.iter().enumerate() {
                            if proj.tasks.iter().any(|t| t.name == todo_text) {
                                target = Some(p_idx);
                                break;
                            }
                        }
                    }

                    if target.is_some() {
                        app.sync_project_with_todo_selection();
                        app.close_todo_modal();
                        app.focus_area = FocusArea::Tasks;
                        app.selected_task_field = TaskField::Progress;
                        app.input_mode = InputMode::Editing;
                        load_buffer_for_editing(app);
                    } else {
                        app.status_message = format!("'{}' marked done.", todo_text);
                    }
                }
            }
        }
        _ => {}
    }
}

fn move_task_modal_field(app: &mut App, delta: i32) {
    let current = TASK_FIELDS.iter().position(|&field| field == app.task_modal_field).unwrap_or(0);
    let next = (current as i32 + delta).clamp(0, TASK_FIELDS.len() as i32 - 1) as usize;
    app.task_modal_field = TASK_FIELDS[next];
}

fn handle_task_modal_normal(app: &mut App, key: KeyEvent) {
    if key.modifiers.contains(KeyModifiers::CONTROL) || key.modifiers.contains(KeyModifiers::ALT) {
        return;
    }
    match key.code {
        KeyCode::Char('?') => open_help(app),
        KeyCode::Esc | KeyCode::Char('q') => app.close_task_modal(),
        KeyCode::Char('j') | KeyCode::Down => move_task_modal_field(app, 1),
        KeyCode::Char('k') | KeyCode::Up => move_task_modal_field(app, -1),
        KeyCode::PageDown => {
            if app.task_modal_field == TaskField::Comment {
                let step = app.comment_viewport_height.max(1);
                app.comment_scroll = app.comment_scroll.saturating_add(step).min(app.comment_max_scroll);
            }
        }
        KeyCode::PageUp => {
            if app.task_modal_field == TaskField::Comment {
                let step = app.comment_viewport_height.max(1);
                app.comment_scroll = app.comment_scroll.saturating_sub(step);
            }
        }
        KeyCode::Enter => {
            if let Some(index) = app.table_state.selected() {
                if app.get_current_project().tasks.get(index).is_none() {
                    return;
                }
                let field = app.task_modal_field;
                match field {
                    TaskField::StartDate | TaskField::EndDate => {
                        open_date_picker(app, DatePickerTarget::Task(field));
                    }
                    _ => {
                        app.input_mode = InputMode::Editing;
                        load_buffer_for_editing(app);
                    }
                }
            }
        }
        _ => {}
    }
}

fn handle_task_modal_editing(app: &mut App, key: KeyEvent) {
    match key.code {
        KeyCode::Char('w') if key.modifiers == KeyModifiers::CONTROL => {
            let buffer = &mut app.input_buffer;
            let last_word_start = buffer.trim_end_matches(|c: char| c.is_whitespace())
                .rfind(|c: char| c.is_whitespace())
                .map_or(0, |i| i + 1);
            buffer.truncate(last_word_start);
        }
        KeyCode::Enter if key.modifiers == KeyModifiers::ALT => {
            if app.task_modal_field == TaskField::Comment {
                app.input_buffer.push('\n');
            }
        }
        KeyCode::Char('j') if key.modifiers == KeyModifiers::CONTROL => {
            if app.task_modal_field == TaskField::Comment {
                app.input_buffer.push('\n');
            }
        }
        KeyCode::Enter if key.modifiers == KeyModifiers::NONE || key.modifiers == KeyModifiers::SHIFT => {
            let Some(index) = app.table_state.selected() else {
                app.input_mode = InputMode::Normal;
                app.input_buffer.clear();
                return;
            };
            let field = app.task_modal_field;
            let value = app.input_buffer.clone();
            let mut snapshot_projects = app.all_projects.clone();
            snapshot_projects.active_project_index = app.current_project_index;
            let snapshot_deleted = app.deleted_projects.clone();
            let snapshot_config = app.config.clone();
            match apply_task_field_input(app, index, field, &value) {
                FieldSaveResult::Changed => {
                    app.history.push(HistoryState {
                        all_projects: snapshot_projects,
                        deleted_projects: snapshot_deleted,
                        config: snapshot_config,
                    });
                    app.redo_history.clear();
                    app.is_dirty = true;
                    app.input_mode = InputMode::Normal;
                    app.input_buffer.clear();
                    app.recalculate_schedule();
                }
                FieldSaveResult::Unchanged => {
                    app.input_mode = InputMode::Normal;
                    app.input_buffer.clear();
                }
                FieldSaveResult::Invalid => {
                    // Stay in editing mode so the user can correct the value.
                }
            }
        }
        KeyCode::Esc => {
            app.input_mode = InputMode::Normal;
            app.input_buffer.clear();
        }
        KeyCode::Char(c) if key.modifiers == KeyModifiers::NONE || key.modifiers == KeyModifiers::SHIFT => {
            app.input_buffer.push(c);
        }
        KeyCode::Backspace => { app.input_buffer.pop(); }
        _ => {}
    }
}

fn handle_editing_mode(app: &mut App, key: KeyEvent) {
    if app.task_modal_open {
        handle_task_modal_editing(app, key);
        return;
    }

    match key.code {
        KeyCode::Char('w') if key.modifiers == KeyModifiers::CONTROL => {
            let buffer = &mut app.input_buffer;
            let last_word_start = buffer.trim_end_matches(|c: char| c.is_whitespace())
                .rfind(|c: char| c.is_whitespace())
                .map_or(0, |i| i + 1);
            buffer.truncate(last_word_start);
        }
        KeyCode::Enter => {
            let mut snapshot_projects = app.all_projects.clone();
            snapshot_projects.active_project_index = app.current_project_index;
            let snapshot_deleted = app.deleted_projects.clone();
            let snapshot_config = app.config.clone();
            match save_buffer_to_task(app) {
                FieldSaveResult::Changed => {
                    app.history.push(HistoryState {
                        all_projects: snapshot_projects,
                        deleted_projects: snapshot_deleted,
                        config: snapshot_config,
                    });
                    app.redo_history.clear();
                    app.is_dirty = true;
                    app.input_mode = InputMode::Normal;
                    app.input_buffer.clear();
                    app.recalculate_schedule();
                }
                FieldSaveResult::Unchanged => {
                    app.input_mode = InputMode::Normal;
                    app.input_buffer.clear();
                }
                FieldSaveResult::Invalid => {}
            }
        }
        KeyCode::Esc => {
            if app.editing_todo_name {
                // Remove the empty todo item that was being named
                if let Some(idx) = app.todo_list_state.selected() {
                    if idx < app.all_projects.todo_list.len() && app.all_projects.todo_list[idx].text.is_empty() {
                        app.all_projects.todo_list.remove(idx);
                        if app.all_projects.todo_list.is_empty() {
                            app.todo_list_state.select(None);
                        } else {
                            app.todo_list_state.select(Some(idx.saturating_sub(1)));
                        }
                        app.is_dirty = true;
                    }
                }
                app.editing_todo_name = false;
            }
            if app.editing_subtask {
                // Remove empty subtask that was being named
                if let Some(idx) = app.todo_list_state.selected() {
                    if let Some(sub_i) = app.todo_subtask_index {
                        if idx < app.all_projects.todo_list.len() {
                            let item = &mut app.all_projects.todo_list[idx];
                            if sub_i < item.subtasks.len() && item.subtasks[sub_i].text.is_empty() {
                                item.subtasks.remove(sub_i);
                                if item.subtasks.is_empty() {
                                    app.todo_subtask_index = None;
                                } else {
                                    app.todo_subtask_index = Some(sub_i.min(item.subtasks.len() - 1));
                                }
                                app.is_dirty = true;
                            }
                        }
                    }
                }
                app.editing_subtask = false;
            }
            app.input_mode = InputMode::Normal;
            app.input_buffer.clear();
        }
        KeyCode::Char(c) if key.modifiers == KeyModifiers::NONE || key.modifiers == KeyModifiers::SHIFT => {
            app.input_buffer.push(c);
        }
        KeyCode::Backspace => { app.input_buffer.pop(); }
        _ => {}
    }
}

// --- STATE HELPERS ---
fn navigate_up(app: &mut App) {
    match app.focus_area {
        FocusArea::Project(ProjectField::EndDate) => app.focus_area = FocusArea::Project(ProjectField::StartDate),
        FocusArea::Project(ProjectField::StartDate) => app.focus_area = FocusArea::Project(ProjectField::Name),
        FocusArea::Project(ProjectField::Name) => {}
        FocusArea::Tasks => {
            if let Some(selected) = app.table_state.selected() {
                if selected == 0 {
                    app.table_state.select(None);
                    app.focus_area = FocusArea::Project(ProjectField::EndDate);
                } else {
                    app.table_state.select(Some(selected - 1));
                }
            }
        }
    }
}

fn navigate_down(app: &mut App) {
    match app.focus_area {
        FocusArea::Project(ProjectField::Name) => app.focus_area = FocusArea::Project(ProjectField::StartDate),
        FocusArea::Project(ProjectField::StartDate) => app.focus_area = FocusArea::Project(ProjectField::EndDate),
        FocusArea::Project(ProjectField::EndDate) => {
            if !app.get_current_project().tasks.is_empty() {
                app.focus_area = FocusArea::Tasks;
                app.table_state.select(Some(0));
            }
        }
        FocusArea::Tasks => {
            if let Some(selected) = app.table_state.selected() {
                if selected < app.get_current_project().tasks.len() - 1 {
                    app.table_state.select(Some(selected + 1));
                }
            }
        }
    }
}

fn navigate_todo_up(app: &mut App) {
    if let Some(sub_i) = app.todo_subtask_index {
        if sub_i > 0 {
            app.todo_subtask_index = Some(sub_i - 1);
        } else {
            app.todo_subtask_index = None;
        }
    } else if let Some(selected) = app.todo_list_state.selected() {
        if selected > 0 {
            app.todo_list_state.select(Some(selected - 1));
            app.sync_project_with_todo_selection();
        }
    }
}

fn navigate_todo_down(app: &mut App) {
    if let Some(sub_i) = app.todo_subtask_index {
        if let Some(todo_i) = app.todo_list_state.selected() {
            let sub_len = app.all_projects.todo_list.get(todo_i).map(|t| t.subtasks.len()).unwrap_or(0);
            if sub_i + 1 < sub_len {
                app.todo_subtask_index = Some(sub_i + 1);
            } else {
                app.todo_subtask_index = None;
                if todo_i + 1 < app.all_projects.todo_list.len() {
                    app.todo_list_state.select(Some(todo_i + 1));
                    app.sync_project_with_todo_selection();
                }
            }
        }
    } else if let Some(selected) = app.todo_list_state.selected() {
        if selected < app.all_projects.todo_list.len() - 1 {
            app.todo_list_state.select(Some(selected + 1));
            app.sync_project_with_todo_selection();
        }
    }
}

const MIN_WINDOW_WIDTH: u16 = 12;

fn split_window_widths(total_width: u16, ideal_left_width: u16, tasks_window_percent: Option<u16>) -> (u16, u16) {
    if total_width == 0 {
        return (0, 0);
    }
    let left_width = match tasks_window_percent {
        Some(percent) => {
            let percent = percent.clamp(1, 99) as u32;
            let desired = ((total_width as u32 * percent + 50) / 100) as u16;
            if total_width < MIN_WINDOW_WIDTH * 2 {
                desired.min(total_width.saturating_sub(1)).max(1)
            } else {
                desired.clamp(MIN_WINDOW_WIDTH, total_width - MIN_WINDOW_WIDTH)
            }
        }
        None => {
            let min_right_width = (total_width as f32 * 0.3) as u16;
            let mut left_width = ideal_left_width;
            if total_width.saturating_sub(left_width) < min_right_width {
                left_width = total_width.saturating_sub(min_right_width);
            }
            left_width.min(total_width)
        }
    };
    (left_width, total_width.saturating_sub(left_width))
}

fn task_field_column_index(field: TaskField) -> usize {
    match field {
        TaskField::Name | TaskField::Link | TaskField::Comment => 1,
        TaskField::AssignedTo => 2,
        TaskField::StartDate => 3,
        TaskField::EndDate => 4,
        TaskField::Duration => 5,
        TaskField::Progress => 6,
        TaskField::Dependencies => 7,
    }
}

fn task_field_enabled(app: &App, field: TaskField) -> bool {
    let vis = &app.config.column_visibility;
    match field {
        TaskField::Name => true,
        TaskField::AssignedTo => vis.assigned_to,
        TaskField::StartDate => vis.start_date,
        TaskField::EndDate => vis.end_date,
        TaskField::Duration => vis.duration,
        TaskField::Progress => vis.progress,
        TaskField::Dependencies => vis.dependencies,
        TaskField::Link | TaskField::Comment => false,
    }
}

fn task_field_fits_window(app: &App, field: TaskField) -> bool {
    if app.tasks_table_width == u16::MAX {
        return true;
    }
    let widths = calculate_column_widths(app);
    let column = task_field_column_index(field);
    let mut start: u32 = 0;
    for width in widths.iter().take(column) {
        start += *width as u32 + 1;
    }
    start < app.tasks_table_width as u32
}

fn task_field_visible(app: &App, field: TaskField) -> bool {
    task_field_enabled(app, field) && task_field_fits_window(app, field)
}

fn select_next_field(app: &mut App) {
    if let FocusArea::Tasks = app.focus_area {
        let cur = TASK_FIELDS.iter().position(|&f| f == app.selected_task_field).unwrap_or(0);
        let mut next = (cur + 1) % TASK_FIELDS.len();
        while next != cur && !task_field_visible(app, TASK_FIELDS[next]) {
            next = (next + 1) % TASK_FIELDS.len();
        }
        app.selected_task_field = TASK_FIELDS[next];
    }
}

fn select_previous_field(app: &mut App) {
    if let FocusArea::Tasks = app.focus_area {
        let cur = TASK_FIELDS.iter().position(|&f| f == app.selected_task_field).unwrap_or(0);
        let mut prev = (cur + TASK_FIELDS.len() - 1) % TASK_FIELDS.len();
        while prev != cur && !task_field_visible(app, TASK_FIELDS[prev]) {
            prev = (prev + TASK_FIELDS.len() - 1) % TASK_FIELDS.len();
        }
        app.selected_task_field = TASK_FIELDS[prev];
    }
}


fn go_to_top(app: &mut App) {
    if !app.get_current_project().tasks.is_empty() {
        app.table_state.select(Some(0));
        app.focus_area = FocusArea::Tasks;
    }
}

fn go_to_bottom(app: &mut App) {
    if !app.get_current_project().tasks.is_empty() {
        let last_index = app.get_current_project().tasks.len() - 1;
        app.table_state.select(Some(last_index));
        app.focus_area = FocusArea::Tasks;
    }
}

fn task_field_edit_text(app: &App, task_index: usize, field: TaskField) -> String {
    let date_format = &app.config.date_format;
    let project = app.get_current_project();
    let task = &project.tasks[task_index];
    match field {
        TaskField::Name => task.name.clone(),
        TaskField::AssignedTo => task.assigned_to.clone(),
        TaskField::Duration => task.duration_constraint.map(|d| d.num_days().to_string()).unwrap_or_default(),
        TaskField::Progress => task.progress.to_string(),
        TaskField::Dependencies => {
            let display_ids = app.generate_task_display_ids();
            task.depend_on_constraints.iter()
                .map(|dep_id| display_ids.get(dep_id).cloned().unwrap_or_else(|| "?".to_string()))
                .collect::<Vec<_>>()
                .join(", ")
        }
        TaskField::EndDate => task.end_date_constraint.map_or("".to_string(), |d| format_date_input(d, date_format)),
        TaskField::StartDate => task.start_date_constraint.map_or("".to_string(), |d| format_date_input(d, date_format)),
        TaskField::Link => task.link.clone().unwrap_or_default(),
        TaskField::Comment => task.comment.clone(),
    }
}

fn load_buffer_for_editing(app: &mut App) {
    let date_format = app.config.date_format.clone();
    if app.todo_list_open && (app.editing_todo_name || app.editing_subtask) {
        if let Some(idx) = app.todo_list_state.selected() {
            if idx < app.all_projects.todo_list.len() {
                if app.editing_todo_name {
                    app.input_buffer = app.all_projects.todo_list[idx].text.clone();
                } else if app.editing_subtask {
                    if let Some(sub_i) = app.todo_subtask_index {
                        app.input_buffer = app.all_projects.todo_list[idx].subtasks
                            .get(sub_i).map(|s| s.text.clone()).unwrap_or_default();
                    }
                }
            }
        }
        return;
    }
    if app.task_modal_open {
        if let Some(index) = app.table_state.selected() {
            if index < app.get_current_project().tasks.len() {
                app.input_buffer = task_field_edit_text(app, index, app.task_modal_field);
            }
        }
        return;
    }
    let current_project = app.get_current_project();
    match app.focus_area {
        FocusArea::Project(ProjectField::Name) => app.input_buffer = current_project.project_name.clone(),
        FocusArea::Project(ProjectField::StartDate) => app.input_buffer = format_date_input(current_project.project_start_date, &date_format),
        FocusArea::Project(ProjectField::EndDate) => app.input_buffer = current_project.project_end_date.map_or_else(|| "".to_string(), |d| format_date_input(d, &date_format)),
        FocusArea::Tasks => {
            if let Some(index) = app.table_state.selected() {
                let field = app.selected_task_field;
                app.input_buffer = task_field_edit_text(app, index, field);
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum FieldSaveResult {
    Invalid,
    Unchanged,
    Changed,
}

fn apply_project_date_input(app: &mut App, field: ProjectField, input: &str) -> FieldSaveResult {
    let date_format = app.config.date_format.clone();
    let invalid_date_message = format!("Invalid date. Expected format {} or 'today'.", date_format);
    match field {
        ProjectField::StartDate => {
            let Some(date) = parse_date_input(input, &date_format) else {
                app.show_error(invalid_date_message);
                return FieldSaveResult::Invalid;
            };
            let result = {
                let project = app.get_current_project_mut();
                if project.project_start_date == date {
                    Ok(FieldSaveResult::Unchanged)
                } else {
                    let old_start = project.project_start_date;
                    project.project_start_date = date;
                    match compute_dates_for_project(project) {
                        Ok(()) => Ok(FieldSaveResult::Changed),
                        Err(error) => {
                            let message = constraint_rejection_message(project, error);
                            project.project_start_date = old_start;
                            let _ = compute_dates_for_project(project);
                            Err(message)
                        }
                    }
                }
            };
            match result {
                Ok(result) => result,
                Err(message) => {
                    app.show_error(message);
                    FieldSaveResult::Invalid
                }
            }
        }
        ProjectField::EndDate => {
            if input.is_empty() {
                let project = app.get_current_project_mut();
                if project.project_end_date.is_none() {
                    FieldSaveResult::Unchanged
                } else {
                    project.project_end_date = None;
                    FieldSaveResult::Changed
                }
            } else if let Some(date) = parse_date_input(input, &date_format) {
                let project = app.get_current_project_mut();
                if project.project_end_date == Some(date) {
                    FieldSaveResult::Unchanged
                } else {
                    project.project_end_date = Some(date);
                    FieldSaveResult::Changed
                }
            } else {
                app.show_error(invalid_date_message);
                FieldSaveResult::Invalid
            }
        }
        ProjectField::Name => FieldSaveResult::Unchanged,
    }
}

fn apply_date_picker_input(app: &mut App, input: &str) -> FieldSaveResult {
    let Some(picker) = app.date_picker else {
        return FieldSaveResult::Invalid;
    };
    let target = picker.target;
    if let DatePickerTarget::Task(_) = target {
        let valid_task = app.table_state.selected()
            .map(|index| index < app.get_current_project().tasks.len())
            .unwrap_or(false);
        if !valid_task {
            app.show_error("No task selected.");
            return FieldSaveResult::Invalid;
        }
    }

    let mut snapshot_projects = app.all_projects.clone();
    snapshot_projects.active_project_index = app.current_project_index;
    let snapshot_deleted = app.deleted_projects.clone();
    let snapshot_config = app.config.clone();

    let result = match target {
        DatePickerTarget::Project(field) => apply_project_date_input(app, field, input),
        DatePickerTarget::Task(field) => {
            let index = app.table_state.selected().unwrap_or(0);
            apply_task_field_input(app, index, field, input)
        }
    };

    match result {
        FieldSaveResult::Changed => {
            app.history.push(HistoryState {
                all_projects: snapshot_projects,
                deleted_projects: snapshot_deleted,
                config: snapshot_config,
            });
            app.redo_history.clear();
            app.is_dirty = true;
            app.recalculate_schedule();
        }
        FieldSaveResult::Unchanged | FieldSaveResult::Invalid => {}
    }
    result
}

fn commit_task_constraint_edit(app: &mut App, old_tasks: Vec<Task>) -> bool {
    let result = compute_dates_for_project(app.get_current_project_mut());
    match result {
        Ok(()) => true,
        Err(error) => {
            let message = constraint_rejection_message(app.get_current_project(), error);
            app.get_current_project_mut().tasks = old_tasks;
            let _ = compute_dates_for_project(app.get_current_project_mut());
            app.show_error(message);
            false
        }
    }
}

fn apply_task_field_input(app: &mut App, index: usize, field: TaskField, input: &str) -> FieldSaveResult {
    let date_format = app.config.date_format.clone();
    let invalid_date_message = format!("Invalid date. Expected format {} or 'today'.", date_format);
    match field {
        TaskField::Dependencies => {
            let display_ids = app.generate_task_display_ids();
            let reverse_id_map: HashMap<String, u32> = display_ids.iter().map(|(id, display)| (display.clone(), *id)).collect();
            let task_ids: HashSet<u32> = app.get_current_project().tasks.iter().map(|task| task.id).collect();

            let mut invalid_entries: Vec<String> = Vec::new();
            let new_deps: BTreeSet<u32> = input.split(',')
                .filter_map(|s| {
                    let trimmed = s.trim();
                    if trimmed.is_empty() { return None; }
                    if let Some(id) = reverse_id_map.get(trimmed) {
                        return Some(*id);
                    }
                    if let Ok(id) = trimmed.parse::<u32>() {
                        if task_ids.contains(&id) {
                            return Some(id);
                        }
                    }
                    invalid_entries.push(trimmed.to_string());
                    None
                })
                .collect();
            if !invalid_entries.is_empty() {
                app.status_message = format!("Unknown dependency ID(s) ignored: {}", invalid_entries.join(", "));
            }

            let old_tasks = app.get_current_project().tasks.clone();
            let task = &mut app.get_current_project_mut().tasks[index];
            if task.depend_on_constraints == new_deps {
                FieldSaveResult::Unchanged
            } else {
                task.depend_on_constraints = new_deps;
                if commit_task_constraint_edit(app, old_tasks) {
                    FieldSaveResult::Changed
                } else {
                    FieldSaveResult::Invalid
                }
            }
        }
        TaskField::EndDate => {
            if input.trim().is_empty() {
                let old_tasks = app.get_current_project().tasks.clone();
                let task = &mut app.get_current_project_mut().tasks[index];
                if task.end_date_constraint.is_none() {
                    return FieldSaveResult::Unchanged;
                }
                task.end_date_constraint = None;
                return if commit_task_constraint_edit(app, old_tasks) { FieldSaveResult::Changed } else { FieldSaveResult::Invalid };
            }
            let Some(end) = parse_date_input(input, &date_format) else {
                app.show_error(invalid_date_message);
                return FieldSaveResult::Invalid;
            };
            let old_tasks = app.get_current_project().tasks.clone();
            let task = &mut app.get_current_project_mut().tasks[index];
            if task.end_date_constraint == Some(end) {
                FieldSaveResult::Unchanged
            } else {
                task.end_date_constraint = Some(end);
                if commit_task_constraint_edit(app, old_tasks) {
                    FieldSaveResult::Changed
                } else {
                    FieldSaveResult::Invalid
                }
            }
        }
        TaskField::StartDate => {
            if input.trim().is_empty() {
                let old_tasks = app.get_current_project().tasks.clone();
                let task = &mut app.get_current_project_mut().tasks[index];
                if task.start_date_constraint.is_none() {
                    return FieldSaveResult::Unchanged;
                }
                task.start_date_constraint = None;
                return if commit_task_constraint_edit(app, old_tasks) { FieldSaveResult::Changed } else { FieldSaveResult::Invalid };
            }
            let Some(new_start) = parse_date_input(input, &date_format) else {
                app.show_error(invalid_date_message);
                return FieldSaveResult::Invalid;
            };
            let old_tasks = app.get_current_project().tasks.clone();
            let task = &mut app.get_current_project_mut().tasks[index];
            if task.start_date_constraint == Some(new_start) {
                FieldSaveResult::Unchanged
            } else {
                task.start_date_constraint = Some(new_start);
                if commit_task_constraint_edit(app, old_tasks) {
                    FieldSaveResult::Changed
                } else {
                    FieldSaveResult::Invalid
                }
            }
        }
        TaskField::Name => {
            let task = &mut app.get_current_project_mut().tasks[index];
            if task.name == input {
                FieldSaveResult::Unchanged
            } else {
                task.name = input.to_string();
                FieldSaveResult::Changed
            }
        }
        TaskField::AssignedTo => {
            let task = &mut app.get_current_project_mut().tasks[index];
            if task.assigned_to == input {
                FieldSaveResult::Unchanged
            } else {
                task.assigned_to = input.to_string();
                FieldSaveResult::Changed
            }
        }
        TaskField::Duration => {
            if input.trim().is_empty() {
                let old_tasks = app.get_current_project().tasks.clone();
                let task = &mut app.get_current_project_mut().tasks[index];
                if task.duration_constraint.is_none() {
                    return FieldSaveResult::Unchanged;
                }
                task.duration_constraint = None;
                return if commit_task_constraint_edit(app, old_tasks) { FieldSaveResult::Changed } else { FieldSaveResult::Invalid };
            }
            let task_start = {
                let project = app.get_current_project();
                project.tasks[index].start_date.unwrap_or(project.project_start_date)
            };
            let Some(duration) = parse_duration_input(input, task_start) else {
                app.show_error("Invalid duration: enter a positive number within the supported date range, optionally followed by w/m/y.");
                return FieldSaveResult::Invalid;
            };
            let Some(duration) = Duration::try_days(duration) else {
                app.show_error("Invalid duration: enter a positive number within the supported date range, optionally followed by w/m/y.");
                return FieldSaveResult::Invalid;
            };
            let old_tasks = app.get_current_project().tasks.clone();
            let task = &mut app.get_current_project_mut().tasks[index];
            if task.duration_constraint == Some(duration) {
                FieldSaveResult::Unchanged
            } else {
                task.duration_constraint = Some(duration);
                if commit_task_constraint_edit(app, old_tasks) {
                    FieldSaveResult::Changed
                } else {
                    FieldSaveResult::Invalid
                }
            }
        }
        TaskField::Progress => {
            let Some(progress) = parse_progress_input(input) else {
                app.show_error("Invalid progress: enter a non-negative number.");
                return FieldSaveResult::Invalid;
            };
            let task = &mut app.get_current_project_mut().tasks[index];
            if task.progress == progress {
                FieldSaveResult::Unchanged
            } else {
                task.progress = progress;
                FieldSaveResult::Changed
            }
        }
        TaskField::Link => {
            let trimmed = input.trim();
            let new_link = if trimmed.is_empty() { None } else { Some(trimmed.to_string()) };
            let task = &mut app.get_current_project_mut().tasks[index];
            if task.link == new_link {
                FieldSaveResult::Unchanged
            } else {
                task.link = new_link;
                FieldSaveResult::Changed
            }
        }
        TaskField::Comment => {
            let new_comment = if input.trim().is_empty() { String::new() } else { input.to_string() };
            let task = &mut app.get_current_project_mut().tasks[index];
            if task.comment == new_comment {
                FieldSaveResult::Unchanged
            } else {
                task.comment = new_comment;
                FieldSaveResult::Changed
            }
        }
    }
}

fn set_progress_from_shortcut(app: &mut App, shortcut: char) {
    if app.focus_area != FocusArea::Tasks || app.selected_task_field != TaskField::Progress {
        return;
    }
    let Some(index) = app.table_state.selected() else { return; };
    let Some(current_progress) = app.get_current_project().tasks.get(index).map(|task| task.progress) else {
        return;
    };
    let progress = match shortcut {
        '`' => 0,
        '0' => 100,
        '1'..='9' => (shortcut as u8 - b'0') * 10,
        _ => return,
    };
    if current_progress == progress {
        return;
    }
    app.save_state_for_undo();
    if let Some(task) = app.get_current_project_mut().tasks.get_mut(index) {
        task.progress = progress;
    }
}

fn clear_selected_task_constraint(app: &mut App) {
    if app.focus_area != FocusArea::Tasks {
        return;
    }
    let Some(index) = app.table_state.selected() else { return; };
    let field = app.selected_task_field;
    let Some(task) = app.get_current_project().tasks.get(index) else { return; };
    let has_constraint = match field {
        TaskField::StartDate => task.start_date_constraint.is_some(),
        TaskField::EndDate => task.end_date_constraint.is_some(),
        TaskField::Duration => task.duration_constraint.is_some(),
        TaskField::Dependencies => !task.depend_on_constraints.is_empty(),
        _ => false,
    };
    if !has_constraint {
        app.status_message = "No constraint to clear.".to_string();
        return;
    }

    let mut snapshot_projects = app.all_projects.clone();
    snapshot_projects.active_project_index = app.current_project_index;
    let snapshot_deleted = app.deleted_projects.clone();
    let snapshot_config = app.config.clone();

    match apply_task_field_input(app, index, field, "") {
        FieldSaveResult::Changed => {
            app.history.push(HistoryState {
                all_projects: snapshot_projects,
                deleted_projects: snapshot_deleted,
                config: snapshot_config,
            });
            app.redo_history.clear();
            app.is_dirty = true;
            app.recalculate_schedule();
        }
        FieldSaveResult::Unchanged | FieldSaveResult::Invalid => {}
    }
}

fn save_buffer_to_task(app: &mut App) -> FieldSaveResult {
    let focus_area = app.focus_area;
    let selected_task_field = app.selected_task_field;
    let input_buffer_owned = app.input_buffer.clone(); // Clone input_buffer
    let selected_table_index = app.table_state.selected(); // Get selected_index before mutable borrow

    if app.todo_list_open && (app.editing_todo_name || app.editing_subtask) {
        let Some(idx) = app.todo_list_state.selected() else { return FieldSaveResult::Unchanged; };
        if idx >= app.all_projects.todo_list.len() { return FieldSaveResult::Unchanged; }
        let mut changed = false;
        if app.editing_todo_name {
            if input_buffer_owned.trim().is_empty() {
                app.all_projects.todo_list.remove(idx);
                if app.all_projects.todo_list.is_empty() {
                    app.todo_list_state.select(None);
                } else {
                    app.todo_list_state.select(Some(idx.saturating_sub(1)));
                }
            } else {
                app.all_projects.todo_list[idx].text = input_buffer_owned;
            }
            app.editing_todo_name = false;
            changed = true;
        } else if app.editing_subtask {
            if let Some(sub_i) = app.todo_subtask_index {
                if sub_i < app.all_projects.todo_list[idx].subtasks.len() {
                    if input_buffer_owned.trim().is_empty() {
                        app.all_projects.todo_list[idx].subtasks.remove(sub_i);
                        if app.all_projects.todo_list[idx].subtasks.is_empty() {
                            app.todo_subtask_index = None;
                        } else {
                            app.todo_subtask_index = Some(sub_i.min(app.all_projects.todo_list[idx].subtasks.len() - 1));
                        }
                    } else {
                        app.all_projects.todo_list[idx].subtasks[sub_i].text = input_buffer_owned;
                    }
                    changed = true;
                }
            }
            app.editing_subtask = false;
        }
        if changed {
            app.is_dirty = true;
            return FieldSaveResult::Changed;
        }
        return FieldSaveResult::Unchanged;
    }

    match focus_area {
        FocusArea::Project(field) => match field {
            ProjectField::Name => {
                let project = app.get_current_project_mut();
                if project.project_name == input_buffer_owned {
                    FieldSaveResult::Unchanged
                } else {
                    project.project_name = input_buffer_owned;
                    FieldSaveResult::Changed
                }
            }
            ProjectField::StartDate | ProjectField::EndDate => {
                apply_project_date_input(app, field, &input_buffer_owned)
            }
        },
        FocusArea::Tasks => {
            if let Some(index) = selected_table_index {
                apply_task_field_input(app, index, selected_task_field, &input_buffer_owned)
            } else {
                FieldSaveResult::Unchanged
            }
        }
    }
}

// --- UI RENDERING ---
fn calculate_column_widths(app: &App) -> [u16; 8] {
    const PADDING: u16 = 2;
    let current_project = app.get_current_project();
    let display_ids = app.generate_task_display_ids(); // Generate IDs here too

    let id_col_width = current_project.tasks.iter()
        .map(|t| {
            let id_str = display_ids.get(&t.id).cloned().unwrap_or_default();
            UnicodeWidthStr::width(id_str.as_str())
        })
        .max().unwrap_or(0).max(UnicodeWidthStr::width("ID")) as u16 + PADDING;

    let name_col_width = current_project.tasks.iter()
        .map(|t| UnicodeWidthStr::width(t.name.as_str()))
        .max().unwrap_or(0).max(UnicodeWidthStr::width("Name")) as u16 + 12 + PADDING;

    let vis = &app.config.column_visibility;

    let assigned_col_width = if vis.assigned_to {
        current_project.tasks.iter()
            .map(|t| UnicodeWidthStr::width(t.assigned_to.as_str()))
            .max().unwrap_or(0).max(UnicodeWidthStr::width("Assigned")) as u16 + PADDING
    } else { 0 };

    let date_sample = format_date_input(app.today, &app.config.date_format);
    let date_col_width = UnicodeWidthStr::width(date_sample.as_str()) as u16;
    let start_col_width = if vis.start_date { date_col_width + PADDING } else { 0 };
    let end_col_width = if vis.end_date { date_col_width + PADDING } else { 0 };
    let duration_text_width = current_project.tasks.iter().map(|t| {
        let marker = if t.duration_constraint.is_some() { "*" } else { "" };
        1 + UnicodeWidthStr::width(format!("{}{}", t.duration(), marker).as_str())
    }).max().unwrap_or(0) as u16;
    let dur_col_width = if vis.duration {
        (UnicodeWidthStr::width("Dur").max(4) as u16).max(duration_text_width) + PADDING
    } else { 0 };
    let prog_col_width = if vis.progress { UnicodeWidthStr::width("Prog%").max(4) as u16 + PADDING } else { 0 };

    let deps_col_width = if vis.dependencies {
        current_project.tasks.iter()
            .map(|t| {
                if t.depend_on_constraints.is_empty() { 0 }
                else {
                    t.depend_on_constraints.iter().map(|d| {
                        let display_id = display_ids.get(d).cloned().unwrap_or_else(|| "?".to_string());
                        UnicodeWidthStr::width(display_id.as_str())
                    }).sum::<usize>()
                    + (t.depend_on_constraints.len() - 1) * 2
                }
            })
            .max().unwrap_or(0).max(UnicodeWidthStr::width("Deps")) as u16 + PADDING
    } else { 0 };

    [id_col_width, name_col_width, assigned_col_width, start_col_width, end_col_width, dur_col_width, prog_col_width, deps_col_width]
}


// --- UI RENDERING ---
fn ui(frame: &mut Frame, app: &mut App) {
    let main_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(0), Constraint::Length(1)])
        .split(frame.area());

    let content_area = main_layout[0];
    let footer_area = main_layout[1];


    app.workspace_width = content_area.width;
    let column_widths = calculate_column_widths(app);
    let ideal_left_width: u16 = column_widths.iter().sum();

    let (tasks_pane_area, timeline_pane_area) = match app.maximized_window {
        Some(WorkspaceWindow::Tasks) => (Some(content_area), None),
        Some(WorkspaceWindow::Timeline) => (None, Some(content_area)),
        None => {
            let (left_width, _) = split_window_widths(
                content_area.width,
                ideal_left_width,
                app.config.tasks_window_percent,
            );
            let chunks = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Length(left_width), Constraint::Min(0)])
                .split(content_area);
            (Some(chunks[0]), Some(chunks[1]))
        }
    };
    app.tasks_table_width = match tasks_pane_area {
        Some(area) => area.width.saturating_sub(2),
        None => u16::MAX,
    };
    app.normalize_selected_task_field();

    let table_area = tasks_pane_area.unwrap_or_default();
    if let Some(area) = tasks_pane_area {
        render_task_table(frame, area, app, &column_widths);
    }
    if let Some(area) = timeline_pane_area {
        render_gantt_chart(frame, area, app);
    }

    render_footer(frame, footer_area, app);

    if let InputMode::Editing = app.input_mode {
        if tasks_pane_area.is_some() && !app.todo_list_open && !app.task_modal_open && app.date_picker.is_none() && app.error_modal.is_none() {
        match app.focus_area {
            FocusArea::Project(field) => {
                let y_offset = match field {
                    ProjectField::Name => 1,
                    ProjectField::StartDate | ProjectField::EndDate => 2,
                };
                let x_offset = match field {
                    ProjectField::Name => "Project: ".len(),
                    ProjectField::StartDate => "Start Date: ".len(),
                    ProjectField::EndDate => "Start Date: YYYY/MM/DD | End Date: ".len(),
                };
                let cursor_x = table_area.x + 1 + (x_offset + app.input_buffer.len()) as u16;
                let cursor_y = table_area.y + y_offset;
                if cursor_x < table_area.x + table_area.width && cursor_y < table_area.y + table_area.height {
                    frame.set_cursor_position((cursor_x, cursor_y));
                }
            }
            FocusArea::Tasks => {
                if let Some(selected_row_index) = app.table_state.selected() {
                    let block = Block::default().borders(Borders::ALL);
                    let inner_area = block.inner(table_area);
                    let layout = Layout::default()
                        .direction(Direction::Vertical)
                        .constraints([
                            Constraint::Length(1),
                            Constraint::Length(1),
                            Constraint::Length(1),
                            Constraint::Min(0),
                        ])
                        .split(inner_area);
                    let tasks_area = layout[3];

                    let col_constraints: Vec<Constraint> = column_widths.iter().map(|w| Constraint::Length(*w)).collect();
                    // Match the table's own column layout (1-column spacing, start-aligned)
                    // so the terminal cursor lands at the end of the active cell's text.
                    let col_layout = Layout::default()
                        .direction(Direction::Horizontal)
                        .constraints(col_constraints)
                        .flex(Flex::Start)
                        .spacing(1)
                        .split(tasks_area);

                    let selected_col_index = match app.selected_task_field {
                        TaskField::Name => 1,
                        TaskField::AssignedTo => 2,
                        TaskField::StartDate => 3,
                        TaskField::EndDate => 4,
                        TaskField::Duration => 5,
                        TaskField::Progress => 6,
                        TaskField::Dependencies => 7,
                        TaskField::Link | TaskField::Comment => 1,
                    };
                    let selected_col_rect = col_layout[selected_col_index];

                    let indent_len = if app.selected_task_field == TaskField::Name {
                        let task = &app.get_current_project().tasks[selected_row_index];
                        let level = app.get_task_level(task);
                        (level * 2) as u16 // 2 spaces per level
                    } else {
                        0
                    };

                    // Active cell content is ` ` + indent + buffer (one leading space
                    // like inactive cells, with no `> ` marker).
                    let cursor_x = selected_col_rect.x
                        + 1
                        + indent_len
                        + UnicodeWidthStr::width(app.input_buffer.as_str()) as u16;

                    let cursor_y = tasks_area.y + (selected_row_index - app.table_state.offset()) as u16;
                    if cursor_x < tasks_area.x + tasks_area.width && cursor_y < tasks_area.y + tasks_area.height {
                        frame.set_cursor_position((cursor_x, cursor_y));
                    }
                }
            }
        }
        }
    }

    // Render task modal popup overlay
    if app.task_modal_open {
        render_task_modal(frame, app);
    }

    // Render todo list popup overlay
    if app.todo_list_open {
        render_todo_list(frame, app);
    }

    // Render column config popup overlay
    if app.column_config_open {
        render_column_config(frame, app);
    }

    // Render date picker overlay
    if app.date_picker.is_some() {
        render_date_picker(frame, app);
    }

    // Render error modal overlay above workspace modals
    if app.error_modal.is_some() {
        render_error_modal(frame, app);
    }

    // Render help screen overlay last (on top of everything)
    if app.help_open {
        render_help_screen(frame, app);
    }
}

const TASK_MODAL_LABEL_WIDTH: usize = 21; // "  " + 18-char label column + " "

fn char_display_width(c: char) -> usize {
    if c == '\t' { 4 } else { UnicodeWidthChar::width(c).unwrap_or(0) }
}

fn wrap_text(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut wrapped = Vec::new();
    for paragraph in text.split('\n') {
        if paragraph.is_empty() {
            wrapped.push(String::new());
            continue;
        }
        let mut tokens: Vec<(String, bool)> = Vec::new();
        let mut current = String::new();
        let mut current_is_ws: Option<bool> = None;
        for ch in paragraph.chars() {
            let is_ws = ch.is_whitespace();
            if current_is_ws == Some(is_ws) {
                current.push(ch);
            } else {
                if !current.is_empty() {
                    tokens.push((current, current_is_ws.unwrap()));
                }
                current = ch.to_string();
                current_is_ws = Some(is_ws);
            }
        }
        if !current.is_empty() {
            tokens.push((current, current_is_ws.unwrap()));
        }

        let mut lines: Vec<String> = Vec::new();
        let mut line = String::new();
        let mut line_width = 0usize;
        let push_line = |lines: &mut Vec<String>, line: &mut String, line_width: &mut usize| {
            lines.push(line.trim_end().to_string());
            line.clear();
            *line_width = 0;
        };

        for (token, is_ws) in tokens {
            let token_width: usize = token.chars().map(char_display_width).sum();
            if is_ws {
                if line_width + token_width <= width {
                    line.push_str(&token);
                    line_width += token_width;
                } else if !line.is_empty() {
                    push_line(&mut lines, &mut line, &mut line_width);
                }
                continue;
            }
            if line_width + token_width <= width {
                line.push_str(&token);
                line_width += token_width;
                continue;
            }
            if !line.is_empty() {
                push_line(&mut lines, &mut line, &mut line_width);
            }
            if token_width <= width {
                line.push_str(&token);
                line_width = token_width;
                continue;
            }
            for ch in token.chars() {
                let cw = char_display_width(ch);
                if line_width + cw > width && !line.is_empty() {
                    push_line(&mut lines, &mut line, &mut line_width);
                }
                line.push(ch);
                line_width += cw;
            }
        }
        if !line.is_empty() || lines.is_empty() {
            lines.push(line.trim_end().to_string());
        }
        wrapped.extend(lines);
    }
    if wrapped.is_empty() {
        wrapped.push(String::new());
    }
    wrapped
}

fn render_task_modal(frame: &mut Frame, app: &mut App) {
    let area = centered_rect(60, 85, frame.area());
    frame.render_widget(Clear, area);
    let palette = Palette::for_theme(app.config.theme);

    let block = Block::default()
        .borders(Borders::ALL)
        .title("Task Modal")
        .border_style(Style::default().fg(palette.warm_accent));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let Some(index) = app.table_state.selected() else {
        frame.render_widget(Paragraph::new("No task selected."), inner);
        return;
    };
    let Some(task) = app.get_current_project().tasks.get(index).cloned() else {
        frame.render_widget(Paragraph::new("No task selected."), inner);
        return;
    };

    let date_format = app.config.date_format.clone();
    let format_date = |date: Option<NaiveDate>| {
        date.map_or_else(|| "-".to_string(), |d| format_date_input(d, &date_format))
    };
    let display_ids = app.generate_task_display_ids();
    let outline_id = display_ids.get(&task.id).cloned().unwrap_or_else(|| "-".to_string());
    let parent = task.child_of_constraint
        .and_then(|id| display_ids.get(&id).cloned())
        .unwrap_or_else(|| "-".to_string());
    let start_value = task.start_date_constraint
        .map_or_else(|| "(auto)".to_string(), |d| format_date_input(d, &date_format));
    let end_value = task.end_date_constraint
        .map_or_else(|| "(auto)".to_string(), |d| format_date_input(d, &date_format));
    let duration_value = task.duration_constraint
        .map_or_else(|| "(auto)".to_string(), |d| d.num_days().to_string());
    let dependencies = task.depend_on_constraints.iter()
        .map(|dep_id| display_ids.get(dep_id).cloned().unwrap_or_else(|| "?".to_string()))
        .collect::<Vec<_>>()
        .join(", ");

    let rows = vec![
        (None, "Outline ID", outline_id),
        (Some(TaskField::Name), "Name", task.name.clone()),
        (Some(TaskField::AssignedTo), "Assigned To", task.assigned_to.clone()),
        (Some(TaskField::StartDate), "Start Date", start_value),
        (None, "Scheduled Start", format_date(task.start_date)),
        (Some(TaskField::EndDate), "End Date", end_value),
        (None, "Scheduled End", format_date(task.end_date)),
        (Some(TaskField::Duration), "Duration", duration_value),
        (Some(TaskField::Progress), "Progress", task.progress.to_string()),
        (Some(TaskField::Dependencies), "Dependencies", dependencies),
        (Some(TaskField::Link), "Link", task.link.clone().unwrap_or_default()),
        (None, "Parent", parent),
    ];

    let value_width = (inner.width as usize).saturating_sub(TASK_MODAL_LABEL_WIDTH).max(1);
    let mut fixed_lines: Vec<Line> = Vec::new();
    for (field, label, value) in rows {
        let is_selected = field == Some(app.task_modal_field);
        let is_editing = is_selected && app.input_mode == InputMode::Editing && app.date_picker.is_none();
        let displayed_value = if is_editing {
            format!("{}_", app.input_buffer)
        } else {
            value
        };
        let chunks = if field == Some(TaskField::Link) {
            wrap_text(&displayed_value, value_width)
        } else {
            vec![displayed_value]
        };
        let style = if is_selected {
            if is_editing {
                Style::default().fg(palette.edit_cell_fg).bg(palette.edit_cell_bg)
            } else {
                Style::default().fg(palette.on_focus_fg).bg(palette.focus_bg)
            }
        } else {
            Style::default().fg(palette.primary_fg)
        };
        for (line_index, chunk) in chunks.into_iter().enumerate() {
            let text = if line_index == 0 {
                format!("  {:<18} {}", label, chunk)
            } else {
                format!("{}{}", " ".repeat(TASK_MODAL_LABEL_WIDTH), chunk)
            };
            fixed_lines.push(Line::from(Span::styled(text, style)));
        }
    }

    let fixed_height = fixed_lines.len().min(inner.height as usize) as u16;
    let sections = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(fixed_height), Constraint::Min(0)])
        .split(inner);
    frame.render_widget(Paragraph::new(fixed_lines), sections[0]);
    let comment_area = sections[1];

    let comment_selected = app.task_modal_field == TaskField::Comment;
    let comment_editing = comment_selected && app.input_mode == InputMode::Editing;
    let comment_text = if comment_editing {
        format!("{}_", app.input_buffer)
    } else {
        task.comment.clone()
    };
    let comment_value_width = (comment_area.width as usize).saturating_sub(TASK_MODAL_LABEL_WIDTH).max(1);
    let comment_chunks = wrap_text(&comment_text, comment_value_width);
    let comment_style = if comment_selected {
        if comment_editing {
            Style::default().fg(palette.edit_cell_fg).bg(palette.edit_cell_bg)
        } else {
            Style::default().fg(palette.on_focus_fg).bg(palette.focus_bg)
        }
    } else {
        Style::default().fg(palette.primary_fg)
    };
    let comment_lines: Vec<Line> = comment_chunks.into_iter().enumerate().map(|(line_index, chunk)| {
        let text = if line_index == 0 {
            format!("  {:<18} {}", "Comment", chunk)
        } else {
            format!("{}{}", " ".repeat(TASK_MODAL_LABEL_WIDTH), chunk)
        };
        Line::from(Span::styled(text, comment_style))
    }).collect();

    let viewport_height = comment_area.height as usize;
    let line_count = comment_lines.len();
    let max_scroll = line_count.saturating_sub(viewport_height) as u16;
    app.comment_viewport_height = comment_area.height;
    app.comment_max_scroll = max_scroll;
    if comment_editing {
        app.comment_scroll = max_scroll;
    } else {
        app.comment_scroll = app.comment_scroll.min(max_scroll);
    }
    let scroll = app.comment_scroll as usize;
    let visible_lines: Vec<Line> = comment_lines.into_iter().skip(scroll).take(viewport_height).collect();
    frame.render_widget(Paragraph::new(visible_lines), comment_area);
}

fn render_todo_list(frame: &mut Frame, app: &mut App) {
    let area = centered_rect(50, 70, frame.area());
    frame.render_widget(Clear, area);
    let palette = Palette::for_theme(app.config.theme);

    let block = Block::default()
        .borders(Borders::ALL)
        .title("Todo List")
        .border_style(Style::default().fg(palette.warm_accent));

    let top_three_finished = app.all_projects.todo_list.iter()
        .take(3)
        .all(|t| t.completed);

    let selected_todo = app.todo_list_state.selected();
    let selected_sub = app.todo_subtask_index;

    let items: Vec<ListItem> = app.all_projects.todo_list.iter()
        .enumerate()
        .map(|(i, item)| {
            let style = if item.completed {
                Style::default().fg(palette.muted_fg).add_modifier(Modifier::CROSSED_OUT)
            } else if i < 3 {
                Style::default().fg(palette.primary_fg).add_modifier(Modifier::BOLD)
            } else if top_three_finished {
                Style::default().fg(palette.primary_fg)
            } else {
                Style::default().fg(palette.muted_fg)
            };

            let is_selected_item = selected_todo == Some(i);
            let is_editing = app.todo_list_open
                             && app.input_mode == InputMode::Editing
                             && is_selected_item;
            let is_editing_name = is_editing && app.editing_todo_name;

            let name_display = if is_editing_name {
                format!("• {}_", app.input_buffer)
            } else {
                format!("• {}", item.text)
            };
            let name_style = if is_editing_name {
                style.fg(palette.cool_accent)
            } else {
                style
            };
            let mut lines = vec![Line::from(name_display).style(name_style)];

            for (sub_i, sub) in item.subtasks.iter().enumerate() {
                let is_selected_sub = is_selected_item && selected_sub == Some(sub_i);
                let is_editing_sub = is_editing && app.editing_subtask && is_selected_sub;
                let cb = if sub.completed { "[x]" } else { "[ ]" };
                let sub_text = if is_editing_sub {
                    format!("  {} {}_", cb, app.input_buffer)
                } else {
                    format!("  {} {}", cb, sub.text)
                };
                let sub_style = if sub.completed {
                    Style::default().fg(palette.muted_fg).add_modifier(Modifier::CROSSED_OUT)
                } else if is_editing_sub {
                    Style::default().fg(palette.cool_accent)
                } else if is_selected_sub {
                    Style::default().fg(palette.selected_subtask_fg).bg(palette.selected_subtask_bg)
                } else {
                    Style::default().fg(palette.subtask_fg)
                };
                lines.push(Line::from(sub_text).style(sub_style));
            }

            ListItem::new(lines)
        })
        .collect();

    let list = List::new(items)
        .block(block)
        .highlight_style(Style::default().bg(palette.focus_bg));

    frame.render_stateful_widget(list, area, &mut app.todo_list_state);
}

fn render_task_table(frame: &mut Frame, area: Rect, app: &mut App, column_widths: &[u16; 8]) {
    let current_project = app.get_current_project();
    let palette = Palette::for_theme(app.config.theme);
    let block = Block::default().borders(Borders::ALL).title(format!("Project Details & Tasks - {}", current_project.project_name));
    let inner_area = block.inner(area);
    frame.render_widget(block, area);

    let layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // Project Name
            Constraint::Length(1), // Project Start/End Date
            Constraint::Length(1), // Header
            Constraint::Min(0),    // Tasks
        ])
        .split(inner_area);

    let background_active = !app.todo_list_open && !app.task_modal_open && app.date_picker.is_none();
    let name_style = if background_active && app.focus_area == FocusArea::Project(ProjectField::Name) { Style::default().bg(palette.focus_bg) } else { Style::default() };
    let start_date_style = if background_active && app.focus_area == FocusArea::Project(ProjectField::StartDate) { Style::default().bg(palette.focus_bg) } else { Style::default() };
    let end_date_style = if background_active && app.focus_area == FocusArea::Project(ProjectField::EndDate) { Style::default().bg(palette.focus_bg) } else { Style::default() };

    let date_format = app.config.date_format.clone();
    let name_text = if background_active && app.focus_area == FocusArea::Project(ProjectField::Name) && app.input_mode == InputMode::Editing { &app.input_buffer } else { &current_project.project_name };
    let start_date_text = if background_active && app.focus_area == FocusArea::Project(ProjectField::StartDate) && app.input_mode == InputMode::Editing { app.input_buffer.clone() } else { format_date_input(current_project.project_start_date, &date_format) };

    let end_date_text = if background_active && app.focus_area == FocusArea::Project(ProjectField::EndDate) && app.input_mode == InputMode::Editing {
        app.input_buffer.clone()
    } else {
        current_project.project_end_date.map_or_else(|| "-".to_string(), |d| format_date_input(d, &date_format))
    };

    let archived_count = app.all_projects.projects.iter().filter(|p| p.archived).count();
    let archived_suffix = if archived_count > 0 && !app.config.show_archived {
        format!(", +{} archived", archived_count)
    } else {
        String::new()
    };
    let archived_label = if current_project.archived { " [ARCHIVED]" } else { "" };
    frame.render_widget(Paragraph::new(format!("Project: {}{} ({}/{}{})", name_text, archived_label, app.current_project_index + 1, app.all_projects.projects.len(), archived_suffix)).style(name_style), layout[0]);
    frame.render_widget(Paragraph::new(Line::from(vec![
        Span::styled(format!("Start Date: {}", start_date_text), start_date_style),
        Span::raw(" | "),
        Span::styled(format!("End Date: {}", end_date_text), end_date_style),
    ])), layout[1]);

    let header_area = layout[2];
    let tasks_area = layout[3];

    let constraints = [
        Constraint::Length(column_widths[0]),
        Constraint::Length(column_widths[1]),
        Constraint::Length(column_widths[2]),
        Constraint::Length(column_widths[3]),
        Constraint::Length(column_widths[4]),
        Constraint::Length(column_widths[5]),
        Constraint::Length(column_widths[6]),
        Constraint::Length(column_widths[7]),
    ];

    let header_cells = ["ID", "Name", "Assigned", "Start", "End", "Dur", "Prog%", "Deps"]
        .iter()
        .map(|h| Cell::from(*h).style(Style::default().fg(palette.header_fg).add_modifier(Modifier::BOLD)));
    let header_row = Row::new(header_cells).style(Style::default().bg(palette.header_bg)).height(1);
    let header_table = Table::new(vec![header_row], constraints.clone());
    frame.render_widget(header_table, header_area);

    let display_ids = app.generate_task_display_ids();
    let rows = current_project.tasks.iter().enumerate().map(|(i, task)| {
        let is_selected_row = app.table_state.selected() == Some(i);
        
        let is_selected_in_todo = if app.todo_list_open {
            if let Some(todo_idx) = app.todo_list_state.selected() {
                if let Some(item) = app.all_projects.todo_list.get(todo_idx) {
                    item.text == task.name
                } else { false }
            } else { false }
        } else { false };

        let level = app.get_task_level(task);
        let indent = "  ".repeat(level as usize);

        let is_today_task = task.start_date.map_or(false, |start| {
            task.end_date.map_or(false, |end| app.today >= start && app.today <= end)
        });

        // Calculate urgency level: how far behind schedule (0.0 = on track, 1.0 = maximally behind)
        let urgency_level: Option<f32> = if let (Some(start), Some(end)) = (task.start_date, task.end_date) {
            if app.today >= start && app.today <= end {
                let days_from_start = (app.today - start).num_days() + 1; // Add 1 to include the start day
                let total_duration = (end - start).num_days() + 1;
                if total_duration > 0 {
                    let expected_progress = days_from_start as f32 / total_duration as f32 * 100.0;
                    let progress_gap = expected_progress - task.progress as f32;
                    if progress_gap > 0.0 {
                        // Normalize gap to 0.0-1.0 range (cap at 100% gap)
                        Some((progress_gap / 100.0).min(1.0))
                    } else {
                        None // On track or ahead
                    }
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        let is_overdue = if let Some(end) = task.end_date {
            app.today > end && task.progress < 100
        } else {
            false
        };

        let mut row_style = if task.progress == 100 {
            Style::default().fg(palette.muted_fg)
        } else if is_overdue {
            Style::default().fg(palette.overdue_fg)
        } else { match app.highlight_mode {
            HighlightMode::Today => {
                if is_today_task {
                    Style::default().fg(palette.today_highlight)
                } else {
                    Style::default()
                }
            }
            HighlightMode::Urgent => {
                if let Some(level) = urgency_level {
                    // Color gradient based on urgency: subtle -> severe
                    Style::default().fg(palette.urgent_color(level))
                } else {
                    Style::default()
                }
            }
        }};

        if is_selected_in_todo {
            row_style = row_style.bg(palette.todo_link_bg); // Background for tasks linked to the selected todo
        }
        if is_selected_row {
            row_style = row_style.bg(palette.row_highlight_bg).add_modifier(Modifier::BOLD);
        }

        let deps_str = task.depend_on_constraints.iter()
            .map(|dep_id| display_ids.get(dep_id).cloned().unwrap_or_else(|| "?".to_string()))
            .collect::<Vec<_>>()
            .join(", ");
        
        let display_id_str = display_ids.get(&task.id).cloned().unwrap_or_else(|| task.id.to_string());
        let id_cell = Cell::from(format!(" {}", display_id_str));

        let name_display = format!("{}{}", indent, task.name);

        let start_text = task.start_date.map_or_else(|| "-".to_string(), |d| {
            let formatted = format_date_input(d, &date_format);
            if task.start_date_constraint.is_some() { format!("{}*", formatted) } else { formatted }
        });
        let end_text = task.end_date.map_or_else(|| "-".to_string(), |d| {
            let formatted = format_date_input(d, &date_format);
            if task.end_date_constraint.is_some() { format!("{}*", formatted) } else { formatted }
        });
        let duration_text = if task.start_date.is_some() && task.end_date.is_some() {
            let duration = task.duration();
            if task.duration_constraint.is_some() { format!("{}*", duration) } else { duration.to_string() }
        } else {
            "-".to_string()
        };
        let cells_data = vec![
            (TaskField::Name, name_display),
            (TaskField::AssignedTo, task.assigned_to.clone()),
            (TaskField::StartDate, start_text),
            (TaskField::EndDate, end_text),
            (TaskField::Duration, duration_text),
            (TaskField::Progress, task.progress.to_string()),
            (TaskField::Dependencies, deps_str),
        ];

        let mut other_cells: Vec<Cell> = cells_data.iter().map(|(field, data)| {
            let is_active_cell = !app.todo_list_open && !app.task_modal_open && is_selected_row && app.focus_area == FocusArea::Tasks && app.selected_task_field == *field;
            let style = if is_active_cell {
                match app.input_mode {
                    InputMode::Editing => Style::default().fg(palette.edit_cell_fg).bg(palette.edit_cell_bg),
                    InputMode::Normal => Style::default().bg(palette.focus_bg),
                }
            } else { Style::default() };

            let content_text = if is_active_cell && app.input_mode == InputMode::Editing {
                if *field == TaskField::Name {
                    format!(" {}{}", indent, &app.input_buffer)
                } else {
                    format!(" {}", app.input_buffer)
                }
            } else {
                format!(" {}", data)
            };
            
            Cell::from(content_text).style(style)
        }).collect();
        
        let mut all_cells = vec![id_cell];
        all_cells.append(&mut other_cells);

        Row::new(all_cells).style(row_style)
    });

    let table = Table::new(rows, constraints);

    frame.render_stateful_widget(table, tasks_area, &mut app.table_state);
}


fn render_gantt_chart(frame: &mut Frame, area: Rect, app: &mut App) {
    let palette = Palette::for_theme(app.config.theme);
    let block = Block::default().title("Gantt Chart Timeline").borders(Borders::ALL);
    let inner_area = block.inner(area);
    frame.render_widget(block, area);

    let chart_layout = Layout::default().direction(Direction::Vertical).constraints([Constraint::Length(3), Constraint::Min(0)]).split(inner_area);
    let header_area = chart_layout[0];
    let content_area = chart_layout[1];
    
    app.gantt_area_width = content_area.width;
    let current_project = app.get_current_project();
    let min_date = add_days(current_project.project_start_date, current_project.day_offset).unwrap_or(current_project.project_start_date);
    
    let day_width: u16 = if app.config.compact_timeline { 1 } else { 3 };
    let date_range_days = (app.gantt_area_width / day_width) as i64;

    let mut month_spans = vec![];
    let mut day_spans = vec![];
    let mut weekday_spans = vec![];
    let mut last_month = 0;
    let mut compact_month_abbr = String::new();
    let mut compact_month_char_idx = 0usize;

    for day in 0..=date_range_days {
        let Some(current_date) = add_days(min_date, day) else { break; };
        let is_today = current_date == app.today;
        let is_deadline_day = app.get_current_project().project_end_date == Some(current_date);

        let mut day_style = Style::default();
        if is_today {
            day_style = day_style.fg(palette.calendar_today_fg).bg(palette.calendar_today_bg);
        } else if is_deadline_day {
            day_style = day_style.bg(palette.overdue_bg).fg(palette.overdue_fg);
        }

        let weekday_char = match current_date.weekday() {
            Weekday::Mon => "M",
            Weekday::Tue => "T",
            Weekday::Wed => "W",
            Weekday::Thu => "T",
            Weekday::Fri => "F",
            Weekday::Sat => "S",
            Weekday::Sun => "S",
        };

        if app.config.compact_timeline {
            // Row 0 (month): spread "Jan"/"Feb"/... across first 3 days of each month
            if current_date.month() != last_month {
                last_month = current_date.month();
                compact_month_abbr = current_date.format("%b").to_string();
                compact_month_char_idx = 0;
            }
            let month_ch = compact_month_abbr.chars().nth(compact_month_char_idx).map(|c| c.to_string()).unwrap_or_else(|| " ".to_string());
            compact_month_char_idx += 1;
            month_spans.push(Span::styled(month_ch, Style::default()));

            // Row 1 (day): weekday initial
            day_spans.push(Span::styled(weekday_char, day_style));

            weekday_spans.push(Span::raw(" "));
        } else {
            day_spans.push(Span::styled(format!("{:>2} ", current_date.day()), day_style));
            weekday_spans.push(Span::styled(format!("{:>2} ", weekday_char), day_style));
            if current_date.month() != last_month {
                last_month = current_date.month();
                month_spans.push(Span::styled(format!("{:<3}", current_date.format("%b")), Style::default()));
            } else {
                month_spans.push(Span::raw("   "));
            }
        }
    }
    
    let header_layout = Layout::default().direction(Direction::Vertical).constraints([Constraint::Length(1), Constraint::Length(1), Constraint::Length(1)]).split(header_area);
    frame.render_widget(Paragraph::new(Line::from(month_spans)).scroll((0, 0)), header_layout[0]);
    frame.render_widget(Paragraph::new(Line::from(day_spans)).scroll((0, 0)), header_layout[1]);
    frame.render_widget(Paragraph::new(Line::from(weekday_spans)).scroll((0, 0)), header_layout[2]);

    let parent_ids: HashSet<u32> = current_project.tasks.iter()
        .filter_map(|t| t.child_of_constraint)
        .collect();

    let mut lines: Vec<Line> = vec![];

    for (i, task) in current_project.tasks.iter().enumerate() {
        let is_parent = parent_ids.contains(&task.id);
        let is_selected = !app.todo_list_open && !app.task_modal_open && app.focus_area == FocusArea::Tasks && app.table_state.selected() == Some(i);

        let is_today_task = task.start_date.map_or(false, |start| {
            task.end_date.map_or(false, |end| app.today >= start && app.today <= end)
        });
        let urgency_level: Option<f32> = if let (Some(start), Some(end)) = (task.start_date, task.end_date) {
            if app.today >= start && app.today <= end {
                let days_from_start = (app.today - start).num_days() + 1;
                let total_duration = (end - start).num_days() + 1;
                if total_duration > 0 {
                    let expected_progress = days_from_start as f32 / total_duration as f32 * 100.0;
                    let progress_gap = expected_progress - task.progress as f32;
                    if progress_gap > 0.0 { Some((progress_gap / 100.0).min(1.0)) } else { None }
                } else { None }
            } else { None }
        } else { None };
        let is_overdue = task.end_date.map_or(false, |end| app.today > end && task.progress < 100);

        let base_color = if task.progress == 100 {
            palette.muted_fg
        } else if is_overdue {
            palette.overdue_fg
        } else {
            match app.highlight_mode {
                HighlightMode::Today => {
                    if is_today_task { palette.today_highlight } else { palette.primary_fg }
                }
                HighlightMode::Urgent => {
                    if let Some(level) = urgency_level {
                        palette.urgent_color(level)
                    } else { palette.primary_fg }
                }
            }
        };
        let row_style = Style::default().fg(base_color).add_modifier(if is_selected { Modifier::BOLD } else { Modifier::empty() });
        let selected_empty_bg = palette.selected_empty_bg;
        let mut bar_spans = vec![];
        if let (Some(start), Some(end)) = (task.start_date, task.end_date) {
            let progress_duration = (task.duration() as f32 * (task.progress as f32 / 100.0)).round() as i64;
            let progress_end = if progress_duration > 0 {
                add_days(start, progress_duration - 1)
            } else {
                None
            };

            for day in 0..=date_range_days {
                let Some(current_date) = add_days(min_date, day) else { break; };
                let is_today = current_date == app.today;
                let is_deadline_day = app.get_current_project().project_end_date == Some(current_date);
                let is_task_day = current_date >= start && current_date <= end;

                let content = if app.config.compact_timeline {
                    if is_task_day {
                        if is_parent {
                            if current_date == start { "[" }
                            else if current_date == end { "]" }
                            else { "=" }
                        } else {
                            let is_progress_day = progress_end.map_or(false, |end| current_date <= end);
                            if is_today { "|" }
                            else if is_progress_day { "░" }
                            else { "█" }
                        }
                    } else {
                        if is_today { "|" }
                        else if is_deadline_day { "▏" }
                        else { " " }
                    }
                } else if is_task_day {
                    if is_parent {
                        if current_date == start {
                            "[=="
                        } else if current_date == end {
                            "==]"
                        } else {
                            "==="
                        }
                    } else {
                        let is_progress_day = progress_end.map_or(false, |end| current_date <= end);
                        if is_today {
                            if is_progress_day { "|░░" } else { "|██" }
                        } else {
                            if is_progress_day { "░░░" } else { "███" }
                        }
                    }
                } else {
                    if is_today { "|  " }
                    else if is_deadline_day { "▏  " }
                    else { "   " }
                };

                let mut style = if is_today { row_style.fg(palette.cool_accent) } else { row_style };
                if is_deadline_day {
                    style = style.fg(palette.overdue_fg).bg(palette.overdue_bg);
                }
                // Apply subtle background highlight on empty (non-bar) cells for selected row
                if is_selected && !is_task_day && !is_today {
                    style = style.bg(selected_empty_bg);
                }
                bar_spans.push(Span::styled(content, style));
            }
        }
        lines.push(Line::from(bar_spans).style(row_style));
    }

    let scroll_offset = app.table_state.offset() as u16;
    frame.render_widget(Paragraph::new(lines).scroll((scroll_offset, 0)), content_area);
}

fn render_footer(frame: &mut Frame, area: Rect, app: &App) {
    let help_text = match app.input_mode {
        InputMode::Normal => "(?) Help",
        InputMode::Editing => "",
    };

    let row = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Min(0), Constraint::Length(8)])
        .split(area);

    frame.render_widget(Paragraph::new(app.status_message.clone()).alignment(Alignment::Left), row[0]);
    frame.render_widget(Paragraph::new(help_text).alignment(Alignment::Right), row[1]);
}

fn centered_fixed_rect(width: u16, height: u16, r: Rect) -> Rect {
    let width = width.min(r.width);
    let height = height.min(r.height);
    Rect {
        x: r.x + r.width.saturating_sub(width) / 2,
        y: r.y + r.height.saturating_sub(height) / 2,
        width,
        height,
    }
}

fn render_date_picker(frame: &mut Frame, app: &App) {
    let Some(picker) = app.date_picker else { return; };
    let area = centered_fixed_rect(37, 12, frame.area());
    frame.render_widget(Clear, area);
    let palette = Palette::for_theme(app.config.theme);
    let block = Block::default()
        .borders(Borders::ALL)
        .title(" Date Picker ")
        .title_alignment(Alignment::Center)
        .border_style(Style::default().fg(palette.warm_accent));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let mut lines: Vec<Line> = Vec::new();
    let month_title = format!("{} {}", month_name(picker.highlighted.month()), picker.highlighted.year());
    lines.push(Line::from(Span::styled(
        month_title,
        Style::default().fg(palette.warm_accent).add_modifier(Modifier::BOLD),
    )));
    let header_line: String = app.config.week_start.weekday_headers().iter().map(|h| format!(" {}", h)).collect();
    lines.push(Line::from(Span::styled(header_line, Style::default().fg(palette.muted_fg))));

    for week in date_picker_grid(picker.highlighted, app.config.week_start) {
        let spans: Vec<Span> = week.into_iter().map(|date| {
            let is_selected = date == picker.highlighted;
            let is_today = date == app.today;
            let in_month = date.month() == picker.highlighted.month();
            let style = if is_selected {
                let style = Style::default().fg(palette.on_focus_fg).bg(palette.focus_bg).add_modifier(Modifier::BOLD);
                if is_today { style.add_modifier(Modifier::UNDERLINED) } else { style }
            } else if is_today {
                Style::default().fg(palette.calendar_today_fg).bg(palette.calendar_today_bg)
            } else if !in_month {
                Style::default().fg(palette.muted_fg)
            } else {
                Style::default().fg(palette.primary_fg)
            };
            Span::styled(format!("{:>3}", date.day()), style)
        }).collect();
        lines.push(Line::from(spans));
    }

    if picker.text_editing {
        lines.push(Line::from(Span::styled(
            format!("Value: {}_", app.input_buffer),
            Style::default().fg(palette.edit_cell_fg).bg(palette.edit_cell_bg),
        )));
    } else {
        lines.push(Line::from(Span::styled(
            format!("Selected: {}", format_date_input(picker.highlighted, &app.config.date_format)),
            Style::default().fg(palette.primary_fg),
        )));
    }
    frame.render_widget(Paragraph::new(lines).alignment(Alignment::Center), inner);
}

fn centered_rect(percent_x: u16, percent_y: u16, r: Rect) -> Rect {
    let popup_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(r);

    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(popup_layout[1])[1]
}

fn render_column_config(frame: &mut Frame, app: &App) {
    let area = centered_fixed_rect(35, 9, frame.area());
    frame.render_widget(Clear, area);
    let palette = Palette::for_theme(app.config.theme);

    let block = Block::default()
        .title(" Column Visibility ")
        .title_alignment(Alignment::Center)
        .borders(Borders::ALL)
        .border_style(Style::default().fg(palette.cool_accent));

    let columns = [
        ("Assigned To",  app.config.column_visibility.assigned_to),
        ("Start Date",   app.config.column_visibility.start_date),
        ("End Date",     app.config.column_visibility.end_date),
        ("Duration",     app.config.column_visibility.duration),
        ("Progress %",   app.config.column_visibility.progress),
        ("Dependencies", app.config.column_visibility.dependencies),
    ];

    let mut content = vec![Line::from("")];
    for (i, (name, visible)) in columns.iter().enumerate() {
        let checkbox = if *visible { "[x]" } else { "[ ]" };
        let style = if i == app.column_config_selected {
            Style::default().bg(palette.focus_bg).fg(palette.on_focus_fg)
        } else {
            Style::default()
        };
        content.push(Line::from(format!("  {} {}", checkbox, name)).style(style));
    }

    frame.render_widget(Paragraph::new(content).block(block), area);
}

fn help_content(palette: Palette) -> Vec<Line<'static>> {
    vec![
        Line::from(Span::styled("NAVIGATION", Style::default().fg(palette.warm_accent).add_modifier(Modifier::BOLD))),
        Line::from("  j/k, Up/Down     Move up/down"),
        Line::from("  PgUp/PgDn        Page up/down (in Help)"),
        Line::from("  Home/End         Go to top/bottom (in Help)"),
        Line::from("  h/l, Left/Right  Move left/right (fields)"),
        Line::from("  Tab/Shift+Tab    Switch focus areas"),
        Line::from("  g/G              Go to top/bottom"),
        Line::from(""),
        Line::from(Span::styled("TASK OPERATIONS", Style::default().fg(palette.warm_accent).add_modifier(Modifier::BOLD))),
        Line::from("  * = manually set value (Start/Duration); unmarked = calculated"),
        Line::from("  Parent Start Date edit shifts all child dates"),
        Line::from("  a                Add sibling task"),
        Line::from("  A                Add top-level task"),
        Line::from("  s                Add subtask"),
        Line::from("  D                Delete task"),
        Line::from("  Enter            Edit selected field"),
        Line::from("  0-9, `           Set progress (`=0%, 1-9=10-90%, 0=100%) on Progress cell"),
        Line::from("  o                Open task modal (edit all task fields)"),
        Line::from("  > / <            Indent/unindent task"),
        Line::from("  K/J              Move task up/down"),
        Line::from(""),
        Line::from(Span::styled("TASK MODAL", Style::default().fg(palette.warm_accent).add_modifier(Modifier::BOLD))),
        Line::from("  j/k, Up/Down     Move between editable fields"),
        Line::from("  Enter            Edit / commit selected field"),
        Line::from("  Alt+Enter/Ctrl+J Insert newline (Comment field only)"),
        Line::from("  PgUp/PgDn        Scroll Comment when selected"),
        Line::from("  Ctrl+w           Delete previous word while editing"),
        Line::from("  ?                Open Help"),
        Line::from("  Esc              Cancel edit, or close modal"),
        Line::from("  q                Close modal (does not quit app)"),
        Line::from(""),
        Line::from(Span::styled("TODO LIST", Style::default().fg(palette.warm_accent).add_modifier(Modifier::BOLD))),
        Line::from("  T / Esc / q      Open/close todo modal (q closes modal, not app)"),
        Line::from("  j/k, Up/Down     Move between todo items / subtasks"),
        Line::from("  h/l, Left/Right  Leave / enter subtasks"),
        Line::from("  K/J              Move todo item up/down"),
        Line::from("  a                Add todo item (or subtask, inside one)"),
        Line::from("  i                Add subtask to selected item"),
        Line::from("  Enter            Edit selected todo item or subtask"),
        Line::from("  +                Add selected task to todo (outside modal)"),
        Line::from("  -                Remove todo item or subtask (inside modal)"),
        Line::from("  Space            Toggle todo complete"),
        Line::from("  Shift+C          Clear completed todos"),
        Line::from("  Ctrl+f           Push todo to phone (ntfy)"),
        Line::from("  ?                Open Help"),
        Line::from(""),
        Line::from(Span::styled("DATE PICKER", Style::default().fg(palette.warm_accent).add_modifier(Modifier::BOLD))),
        Line::from("  Enter            Open Date Picker on a date field"),
        Line::from("  hjkl/Arrows      Previous/next day or week"),
        Line::from("  H/L              Previous/next month"),
        Line::from("  K/J              Previous/next year"),
        Line::from("  t                Jump to today"),
        Line::from("  Enter            Pick highlighted date"),
        Line::from("  i/Tab            Edit date as text"),
        Line::from("  Backspace/Del    Clear field where allowed"),
        Line::from("  ?                Open Help"),
        Line::from("  Esc/q            Cancel"),
        Line::from(""),
        Line::from(Span::styled("COLUMN VISIBILITY", Style::default().fg(palette.warm_accent).add_modifier(Modifier::BOLD))),
        Line::from("  \\                Open/close column visibility popup"),
        Line::from("  j/k, Up/Down     Move between columns"),
        Line::from("  Space / Enter    Toggle selected column"),
        Line::from("  ?                Open Help"),
        Line::from("  Esc / \\          Close popup"),
        Line::from(""),
        Line::from(Span::styled("WINDOW LAYOUT", Style::default().fg(palette.warm_accent).add_modifier(Modifier::BOLD))),
        Line::from("  [ / ]            Shrink / grow Tasks Window (5%)"),
        Line::from("  { / }            Maximize/restore Tasks / Timeline Window"),
        Line::from("  =                Reset split to auto-fit"),
        Line::from(""),
        Line::from(Span::styled("TIMELINE", Style::default().fg(palette.warm_accent).add_modifier(Modifier::BOLD))),
        Line::from("  H/L              Move timeline left/right"),
        Line::from("  t                Jump to today"),
        Line::from("  O                Toggle highlight mode"),
        Line::from("  Z                Toggle compact timeline (1 char/day)"),
        Line::from(""),
        Line::from(Span::styled("PROJECT", Style::default().fg(palette.warm_accent).add_modifier(Modifier::BOLD))),
        Line::from("  N/P              Next/previous project"),
        Line::from("  C                Create new project"),
        Line::from("  X                Archive/unarchive current project"),
        Line::from("  Ctrl+b           Toggle show archived projects"),
        Line::from("  Ctrl+d           Delete project (press twice)"),
        Line::from("  Ctrl+u           Restore deleted project"),
        Line::from("  Ctrl+n/Ctrl+p    Move project order"),
        Line::from(""),
        Line::from(Span::styled("ERROR MODAL", Style::default().fg(palette.warm_accent).add_modifier(Modifier::BOLD))),
        Line::from("  Esc / q          Close"),
        Line::from("  j/k, PgUp/PgDn   Scroll error message"),
        Line::from("  ?                Open Help (normal mode)"),
        Line::from(""),
        Line::from(Span::styled("GENERAL", Style::default().fg(palette.warm_accent).add_modifier(Modifier::BOLD))),
        Line::from("  ?                Open Help (also inside modals)"),
        Line::from("  Ctrl+s           Save all projects"),
        Line::from("  u / Ctrl+r       Undo / Redo"),
        Line::from("  q                Quit"),
    ]
}

fn render_error_modal(frame: &mut Frame, app: &mut App) {
    let Some(modal) = app.error_modal.as_ref() else { return; };
    let message = modal.message.clone();
    let palette = Palette::for_theme(app.config.theme);
    let screen = frame.area();
    let width = ((screen.width as u32 * 60) / 100).clamp(1, screen.width.max(1) as u32) as u16;
    let max_height = ((screen.height as u32 * 80) / 100).clamp(1, screen.height.max(1) as u32) as u16;
    let text_width = width.saturating_sub(3).max(1) as usize;
    let lines = wrap_text(&message, text_width);
    let desired_height = (lines.len() as u32 + 3).min(u16::MAX as u32) as u16;
    let height = desired_height.min(max_height).max(3.min(screen.height));
    let area = Rect {
        x: screen.x + screen.width.saturating_sub(width) / 2,
        y: screen.y + screen.height.saturating_sub(height) / 2,
        width,
        height,
    };
    frame.render_widget(Clear, area);

    let block = Block::default()
        .title(" Error ")
        .title_alignment(Alignment::Center)
        .borders(Borders::ALL)
        .border_style(Style::default().fg(palette.error_accent));
    let inner_area = block.inner(area);
    frame.render_widget(block, area);

    let content_height = inner_area.height.saturating_sub(1);
    let visible_height = (content_height as usize).max(1);
    let max_scroll = lines.len().saturating_sub(visible_height);
    let scroll = modal.scroll.min(max_scroll as u16);
    if let Some(modal) = app.error_modal.as_mut() {
        modal.scroll = scroll;
    }

    let scroll_area = Rect {
        height: content_height,
        ..inner_area
    };
    let text_area = Rect {
        width: inner_area.width.saturating_sub(1),
        ..scroll_area
    };
    let body_lines: Vec<Line> = lines.iter().map(|line| {
        Line::from(Span::styled(line.clone(), Style::default().fg(palette.primary_fg)))
    }).collect();
    let paragraph = Paragraph::new(body_lines)
        .alignment(Alignment::Left)
        .scroll((scroll, 0));
    frame.render_widget(paragraph, text_area);

    if max_scroll > 0 {
        let mut scrollbar_state = ScrollbarState::new(max_scroll + 1)
            .position(scroll as usize)
            .viewport_content_length(visible_height);
        let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
            .thumb_style(Style::default().fg(palette.cool_accent))
            .track_style(Style::default().fg(palette.muted_fg));
        frame.render_stateful_widget(scrollbar, scroll_area, &mut scrollbar_state);
    }

    if inner_area.height > 0 {
        let hint_area = Rect {
            x: inner_area.x,
            y: inner_area.y + content_height,
            width: inner_area.width,
            height: 1,
        };
        let hint_text = if max_scroll > 0 {
            " j/k, PgUp/PgDn, g/G: Scroll | Esc/q: Close"
        } else {
            " Esc/q: Close"
        };
        let hint = Paragraph::new(Span::styled(hint_text, Style::default().fg(palette.cool_accent)));
        frame.render_widget(hint, hint_area);
    }
}

fn render_help_screen(frame: &mut Frame, app: &mut App) {
    let area = centered_rect(60, 80, frame.area());
    frame.render_widget(Clear, area);
    let palette = Palette::for_theme(app.config.theme);
    let help_content = help_content(palette);
    let line_count = help_content.len();

    let block = Block::default()
        .title(" Help ")
        .title_alignment(Alignment::Center)
        .borders(Borders::ALL)
        .border_style(Style::default().fg(palette.cool_accent));
    let inner_area = block.inner(area);
    let content_height = inner_area.height.saturating_sub(1);
    let visible_height = (content_height as usize).max(1);
    let max_scroll = line_count.saturating_sub(visible_height);
    app.help_scroll = app.help_scroll.min(max_scroll as u16);

    let scroll_area = Rect {
        height: content_height,
        ..inner_area
    };
    let text_area = Rect {
        width: inner_area.width.saturating_sub(1),
        ..scroll_area
    };
    let paragraph = Paragraph::new(help_content)
        .alignment(Alignment::Left)
        .scroll((app.help_scroll, 0));

    frame.render_widget(block, area);
    frame.render_widget(paragraph, text_area);

    let mut scrollbar_state = ScrollbarState::new(max_scroll + 1)
        .position(app.help_scroll as usize)
        .viewport_content_length(visible_height);
    let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
        .thumb_style(Style::default().fg(palette.cool_accent))
        .track_style(Style::default().fg(palette.muted_fg));
    frame.render_stateful_widget(scrollbar, scroll_area, &mut scrollbar_state);

    if inner_area.height > 0 {
        let hint_area = Rect {
            x: inner_area.x,
            y: inner_area.y + content_height,
            width: inner_area.width,
            height: 1,
        };
        let hint = Paragraph::new(Span::styled(
            " j/k, PgUp/PgDn, g/G: Scroll | ?/Esc/q: Close",
            Style::default().fg(palette.cool_accent),
        ));
        frame.render_widget(hint, hint_area);
    }
}

// --- TERMINAL SETUP & RESTORATION ---
fn setup_terminal() -> io::Result<()> {
    enable_raw_mode()?;
    let mut stdout = stdout();
    stdout.execute(EnterAlternateScreen)?;
    let original_hook = panic::take_hook();
    panic::set_hook(Box::new(move |panic_info| {
        let _ = restore_terminal();
        original_hook(panic_info);
    }));
    Ok(())
}

fn restore_terminal() -> io::Result<()> {
    let mut stdout = stdout();
    stdout.execute(LeaveAlternateScreen)?;
    disable_raw_mode()?;
    Ok(())
}

#[cfg(test)]
mod tests;
