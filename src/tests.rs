use super::*;

fn date() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 10, 17).unwrap()
}

fn task(id: u32, parent_id: Option<u32>, dependencies: &[u32], duration: i64) -> Task {
    let mut t = Task::new_blank(id, &format!("Task{id}"), "Tester");
    t.duration_constraint = Duration::try_days(duration);
    t.child_of_constraint = parent_id;
    t.depend_on_constraints = dependencies.iter().copied().collect();
    t
}

fn project(name: &str, tasks: Vec<Task>) -> ProjectData {
    ProjectData {
        project_name: name.into(), project_start_date: date(), project_end_date: None,
        day_offset: 0, tasks, archived: false,
    }
}

fn app(mut tasks: Vec<Task>) -> App {
    let parent_ids: HashSet<u32> = tasks.iter().filter_map(|t| t.child_of_constraint).collect();
    for t in &mut tasks {
        if parent_ids.contains(&t.id) {
            t.duration_constraint = None;
        }
    }
    let mut app = App::empty(PathBuf::new(), AppConfig::default_with_projects(PathBuf::new()));
    app.all_projects.projects.push(project("Test", tasks));
    app.recalculate_schedule();
    app
}

fn key(app: &mut App, code: KeyCode) {
    dispatch_event(app, Event::Key(KeyEvent::new(code, KeyModifiers::NONE)));
}

fn ctrl(app: &mut App, c: char) {
    dispatch_event(app, Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)));
}

fn error_message(app: &App) -> &str {
    app.error_modal.as_ref().map(|modal| modal.message.as_str()).unwrap_or("")
}

struct TestData(PathBuf);

impl TestData {
    fn new() -> Self {
        static ID: AtomicU64 = AtomicU64::new(0);
        let root = env::temp_dir().join(format!(
            "gantt-cli-test-{}-{}", std::process::id(), ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }

    fn path(&self) -> PathBuf { self.0.join("projects.json") }

    fn config_path(&self) -> PathBuf { self.0.join("config.toml") }

    fn config(&self) -> AppConfig {
        AppConfig::default_with_projects(self.path())
    }

    fn prepare_config(&self) {
        write_config_file(&self.config_path(), &self.config()).unwrap();
    }

    fn write(&self, data: &AllProjectsData) {
        fs::write(self.path(), serde_json::to_vec(data).unwrap()).unwrap();
    }

    fn from_path(&self) -> io::Result<App> {
        App::from_path(self.config_path(), self.config())
    }

    fn new_app(&self) -> App {
        self.prepare_config();
        self.from_path().unwrap()
    }

    fn load(&self, data: &AllProjectsData) -> App {
        self.write(data);
        self.prepare_config();
        App::from_path(self.config_path(), self.config()).unwrap()
    }
}

impl Drop for TestData {
    fn drop(&mut self) { fs::remove_dir_all(&self.0).unwrap(); }
}

#[test]
fn corrupt_file_is_not_replaced_with_examples() {
    let file = TestData::new();
    let bytes = b"{\"projects\":[{\"project_name\":\"Important\"}";
    fs::write(file.path(), bytes).unwrap();
    assert!(file.from_path().is_err());
    assert_eq!(fs::read(file.path()).unwrap(), bytes);
    assert_eq!(fs::read_dir(&file.0).unwrap().count(), 1);
}

#[test]
fn invalid_project_structure_is_rejected_without_writing() {
    let file = TestData::new();
    let mut data = app(vec![]).all_projects;
    for invalid in 0..2 {
        if invalid == 0 { data.projects.clear(); }
        else { data.projects = vec![project("Only", vec![])]; data.active_project_index = 7; }
        file.write(&data);
        let before = fs::read(file.path()).unwrap();
        assert!(file.from_path().is_err());
        assert_eq!(before, fs::read(file.path()).unwrap());
    }
}

#[test]
fn cyclic_parent_data_is_rejected_without_recursing() {
    let file = TestData::new();
    let mut data = app(vec![]).all_projects;
    data.projects[0].tasks = vec![task(1, Some(2), &[], 1), task(2, Some(1), &[], 1)];
    file.write(&data);
    let before = fs::read(file.path()).unwrap();
    assert!(file.from_path().is_err());
    assert_eq!(before, fs::read(file.path()).unwrap());
}

#[test]
fn duplicate_ids_and_missing_references_are_rejected() {
    let file = TestData::new();
    for tasks in [
        vec![task(1, None, &[], 1), task(1, None, &[], 1)],
        vec![task(1, Some(99), &[], 1)],
        vec![task(1, None, &[99], 1)],
    ] {
        let mut data = app(vec![]).all_projects;
        data.projects[0].tasks = tasks;
        file.write(&data);
        let before = fs::read(file.path()).unwrap();
        assert!(file.from_path().is_err());
        assert_eq!(before, fs::read(file.path()).unwrap());
    }
}

#[test]
fn invalid_loaded_duration_is_rejected_without_writing() {
    let file = TestData::new();
    for duration in [
        Duration::try_days(0).unwrap(),
        Duration::try_days(-1).unwrap(),
        Duration::try_days(100_000_000).unwrap(),
    ] {
        let mut data = app(vec![]).all_projects;
        let mut t = task(1, None, &[], 1);
        t.duration_constraint = Some(duration);
        data.projects[0].tasks.push(t);
        file.write(&data);
        let before = fs::read(file.path()).unwrap();
        assert!(file.from_path().is_err());
        assert_eq!(before, fs::read(file.path()).unwrap());
    }

    let legacy = r#"{"projects":[{"project_name":"P","project_start_date":"2026-10-17","project_end_date":null,"day_offset":0,"tasks":[{"id":1,"name":"T","assigned_to":"A","duration":9223372036854775807,"progress":0,"dependencies":[],"manual_start_date":null,"parent_id":null}],"archived":false}],"active_project_index":0,"todo_list":[]}"#;
    fs::write(file.path(), legacy).unwrap();
    let before = fs::read(file.path()).unwrap();
    assert!(file.from_path().is_err());
    assert_eq!(before, fs::read(file.path()).unwrap());
}

#[test]
fn first_run_examples_have_unique_ids_and_a_valid_dependency() {
    let file = TestData::new();
    let app = file.new_app();
    let tasks = &app.get_current_project().tasks;
    assert_eq!(tasks.iter().map(|t| t.id).collect::<Vec<_>>(), vec![1, 2]);
    assert_eq!(tasks[1].depend_on_constraints, BTreeSet::from([1]));
    assert_eq!(tasks[1].start_date, add_days(tasks[0].end_date.unwrap(), 1));
    assert!(file.from_path().is_ok());
}

#[test]
fn undoing_added_task_clears_stale_selection() {
    let mut app = app(vec![]);
    key(&mut app, KeyCode::Char('A'));
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Char('u'));
    key(&mut app, KeyCode::Char('u'));
    assert!(app.get_current_project().tasks.is_empty());
    assert_eq!(app.table_state.selected(), None);
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Char('a'));
    assert_eq!(app.get_current_project().tasks.len(), 1);
}

#[test]
fn newly_created_tasks_default_to_derived_one_day_duration() {
    let mut app = app(vec![]);
    key(&mut app, KeyCode::Char('A'));
    assert!(app.error_modal.is_none());
    let task = &app.get_current_project().tasks[0];
    assert_eq!(task.duration_constraint, None);
    assert_eq!(task.start_date_constraint, None);
    assert_eq!(task.start_date, Some(date()));
    assert_eq!(task.end_date, Some(date()));
    assert_eq!(task.duration(), 1);
    assert_eq!(app.history.len(), 1);
    assert!(app.is_dirty);
}

#[test]
fn adding_subtask_under_pinned_duration_parent_stretches_derived_span() {
    let mut app = app(vec![task(1, None, &[], 14)]);
    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(0));
    key(&mut app, KeyCode::Char('s'));

    assert!(app.error_modal.is_none());
    let tasks = &app.get_current_project().tasks;
    assert_eq!(tasks.len(), 2);
    let parent = &tasks[0];
    let child = &tasks[1];
    assert_eq!(parent.duration_constraint, Duration::try_days(14));
    assert_eq!(parent.start_date_constraint, None);
    assert_eq!(parent.start_date, Some(date()));
    assert_eq!(parent.end_date, add_days(date(), 13));
    assert_eq!(child.name, "New Sub-task");
    assert_eq!(child.child_of_constraint, Some(parent.id));
    assert_eq!(child.start_date_constraint, None);
    assert_eq!(child.duration_constraint, None);
    assert_eq!(child.start_date, Some(date()));
    assert_eq!(child.end_date, add_days(date(), 13));
    assert_eq!(child.duration(), 14);
    assert_eq!(app.history.len(), 1);
    assert!(app.is_dirty);
}

#[test]
fn adding_subtask_keeps_existing_parent_start_pin_without_pinning_child() {
    let mut app = app(vec![task(1, None, &[], 14)]);
    app.get_current_project_mut().tasks[0].start_date_constraint = Some(date());
    app.recalculate_schedule();
    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(0));
    key(&mut app, KeyCode::Char('s'));

    assert!(app.error_modal.is_none());
    let tasks = &app.get_current_project().tasks;
    assert_eq!(tasks[0].start_date_constraint, Some(date()));
    assert_eq!(tasks[1].start_date_constraint, None);
    assert_eq!(tasks[1].start_date, Some(date()));
    assert_eq!(tasks[1].end_date, add_days(date(), 13));
}

#[test]
fn pinning_subtask_duration_against_pinned_parent_is_rejected_atomically() {
    let mut app = app(vec![
        task(1, None, &[], 14),
        task(2, Some(1), &[], 14),
    ]);
    {
        let tasks = &mut app.get_current_project_mut().tasks;
        tasks[0].duration_constraint = Some(Duration::try_days(14).unwrap());
        tasks[1].start_date_constraint = Some(date());
    }
    app.recalculate_schedule();
    assert!(app.error_modal.is_none());

    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(1));
    app.selected_task_field = TaskField::Duration;
    key(&mut app, KeyCode::Enter);
    app.input_buffer = "1".into();
    key(&mut app, KeyCode::Enter);

    assert!(app.error_modal.is_some());
    let message = error_message(&app);
    assert!(message.contains("Constraint rejected"));
    assert!(message.contains("duration constraint (14 days) on task 1 'Task1'"));
    assert!(message.contains("duration constraint (1 day) on task 1a 'Task2'"));
    let tasks = &app.get_current_project().tasks;
    assert_eq!(tasks[1].duration_constraint, Some(Duration::try_days(14).unwrap()));
    assert_eq!(tasks[1].start_date, Some(date()));
    assert_eq!(tasks[1].end_date, add_days(date(), 13));
    assert_eq!(app.history.len(), 0);
    assert!(!app.is_dirty);
}

#[test]
fn deleting_child_from_pinned_parent_is_rejected_atomically() {
    let mut app = app(vec![
        task(1, None, &[], 1),
        task(2, Some(1), &[], 3),
        task(3, Some(1), &[], 7),
    ]);
    {
        let tasks = &mut app.get_current_project_mut().tasks;
        tasks[0].duration_constraint = Some(Duration::try_days(10).unwrap());
        tasks[1].start_date_constraint = Some(date());
        tasks[2].start_date_constraint = add_days(date(), 3);
    }
    app.recalculate_schedule();
    assert!(app.error_modal.is_none());
    assert_eq!(app.get_current_project().tasks[0].duration(), 10);

    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(2));
    key(&mut app, KeyCode::Char('D'));

    assert!(app.error_modal.is_some());
    assert!(error_message(&app).contains("duration constraint (10 days) on task 1 'Task1'"));
    let tasks = &app.get_current_project().tasks;
    assert_eq!(tasks.len(), 3);
    assert_eq!(tasks.iter().map(|t| t.id).collect::<Vec<_>>(), vec![1, 2, 3]);
    assert_eq!(tasks[0].duration_constraint, Some(Duration::try_days(10).unwrap()));
    assert_eq!(tasks[2].start_date_constraint, add_days(date(), 3));
    assert_eq!(app.table_state.selected(), Some(2));
    assert_eq!(app.history.len(), 0);
    assert!(!app.is_dirty);
}

#[test]
fn switching_to_empty_project_allows_a_new_task() {
    let file = TestData::new();
    let mut data = app(vec![task(1, None, &[], 1)]).all_projects;
    data.projects.push(project("Empty", vec![]));
    let mut app = file.load(&data);
    key(&mut app, KeyCode::Char('N'));
    assert_eq!(app.current_project_index, 1);
    assert_eq!(app.table_state.selected(), None);
    key(&mut app, KeyCode::Char('a'));
    assert_eq!(app.get_current_project().tasks.len(), 1);
}

#[test]
fn deleting_project_clears_selection_from_the_previous_project() {
    let mut app = app(vec![task(1, None, &[], 1), task(2, None, &[], 1)]);
    app.all_projects.projects.push(project("Empty", vec![]));
    key(&mut app, KeyCode::Char('G'));
    ctrl(&mut app, 'd'); ctrl(&mut app, 'd');
    assert_eq!(app.get_current_project().project_name, "Empty");
    assert_eq!(app.table_state.selected(), None);
    key(&mut app, KeyCode::Enter);
}

#[test]
fn sibling_insertion_and_movement_keep_parent_before_children() {
    let mut app = app(vec![task(1, None, &[], 1), task(2, Some(1), &[], 1), task(3, None, &[], 1)]);
    app.table_state.select(Some(0));
    key(&mut app, KeyCode::Char('a'));
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.get_current_project().tasks[1].name, "Task2");
    key(&mut app, KeyCode::Char('g'));
    key(&mut app, KeyCode::Char('J'));
    let tasks = &app.get_current_project().tasks;
    let parent = tasks.iter().position(|t| t.name == "Task1").unwrap();
    let child = tasks.iter().position(|t| t.name == "Task2").unwrap();
    assert_eq!(child, parent + 1);
    assert_eq!(tasks[child].child_of_constraint, Some(tasks[parent].id));
    assert!(!app.generate_task_display_ids().values().any(|id| id == "?"));
}

#[test]
fn indent_and_unindent_move_exactly_one_level() {
    let mut app = app(vec![
        task(1, None, &[], 1), task(2, Some(1), &[], 1),
        task(3, None, &[], 1), task(4, Some(3), &[], 1),
    ]);
    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(2));

    key(&mut app, KeyCode::Char('>'));
    let task3 = app.get_current_project().tasks.iter().find(|t| t.id == 3).unwrap();
    assert_eq!(task3.child_of_constraint, Some(1));
    assert_eq!(app.get_task_level(task3), 1);
    assert_eq!(app.get_current_project().tasks.len(), 4);

    key(&mut app, KeyCode::Char('>'));
    let task3 = app.get_current_project().tasks.iter().find(|t| t.id == 3).unwrap();
    assert_eq!(task3.child_of_constraint, Some(2));
    assert_eq!(app.get_task_level(task3), 2);

    let history_len = app.history.len();
    key(&mut app, KeyCode::Char('>'));
    let task3 = app.get_current_project().tasks.iter().find(|t| t.id == 3).unwrap();
    assert_eq!(task3.child_of_constraint, Some(2));
    assert_eq!(app.get_task_level(task3), 2);
    assert_eq!(app.history.len(), history_len);

    key(&mut app, KeyCode::Char('<'));
    let task3 = app.get_current_project().tasks.iter().find(|t| t.id == 3).unwrap();
    assert_eq!(task3.child_of_constraint, Some(1));
    assert_eq!(app.get_task_level(task3), 1);

    key(&mut app, KeyCode::Char('<'));
    let task3 = app.get_current_project().tasks.iter().find(|t| t.id == 3).unwrap();
    assert_eq!(task3.child_of_constraint, None);
    assert_eq!(app.get_task_level(task3), 0);

    let history_len = app.history.len();
    key(&mut app, KeyCode::Char('<'));
    let task3 = app.get_current_project().tasks.iter().find(|t| t.id == 3).unwrap();
    assert_eq!(task3.child_of_constraint, None);
    assert_eq!(app.history.len(), history_len);
}

#[test]
fn unindenting_a_subtree_keeps_remaining_children_with_their_parent() {
    let mut app = app(vec![
        task(1, None, &[], 1), task(2, Some(1), &[], 1),
        task(3, Some(2), &[], 1), task(4, Some(1), &[], 1),
    ]);
    app.table_state.select(Some(1));
    app.unindent_task();
    let tasks = &app.get_current_project().tasks;
    assert_eq!(tasks.iter().map(|t| t.id).collect::<Vec<_>>(), vec![1, 4, 2, 3]);
    assert_eq!(tasks[2].child_of_constraint, None);
    assert_eq!(tasks[3].child_of_constraint, Some(2));
    assert_eq!(app.table_state.selected(), Some(2));
}

#[test]
fn downstream_task_waits_for_the_final_parent_end() {
    let mut app = app(vec![task(1, None, &[], 1), task(2, Some(1), &[], 10), task(3, None, &[1], 1)]);
    let tasks = &app.get_current_project().tasks;
    assert_eq!(tasks[0].end_date, add_days(date(), 9));
    assert_eq!(tasks[2].start_date, add_days(date(), 10));
    assert_eq!(tasks[0].duration(), 10);
    app.recalculate_schedule();
    assert_eq!(app.get_current_project().tasks[2].start_date, add_days(date(), 10));
}

#[test]
fn nested_parents_finish_before_their_dependants_start() {
    let app = app(vec![
        task(1, None, &[], 1), task(2, Some(1), &[], 1),
        task(3, Some(2), &[], 7), task(4, None, &[1], 2),
    ]);
    assert_eq!(app.get_current_project().tasks[3].start_date, add_days(date(), 7));
}

#[test]
fn valid_dependency_chain_has_no_fixed_iteration_limit() {
    let tasks = (1..=150).rev().map(|id| task(id, None, &if id == 1 { vec![] } else { vec![id-1] }, 1)).collect();
    let app = app(tasks);
    let last = app.get_current_project().tasks.iter().find(|t| t.id == 150).unwrap();
    assert_eq!(last.start_date, add_days(date(), 149));
    assert!(!app.status_message.contains("could not be scheduled"));
}

#[test]
fn dependency_cycle_is_reported_without_hanging() {
    let app = app(vec![task(1, None, &[2], 1), task(2, None, &[1], 1)]);
    assert!(app.get_current_project().tasks.iter().all(|t| t.start_date.is_none()));
    assert!(error_message(&app).contains("could not be scheduled"));
}

#[test]
fn durations_are_positive_checked_and_support_units() {
    for value in ["0", "-1", "9223372036854775807", "9223372036854775807w", "bad"] {
        assert_eq!(parse_duration_input(value, date()), None, "{value}");
    }
    assert_eq!(parse_duration_input("2w", date()), Some(14));
    assert_eq!(parse_duration_input("3m", date()), Some(90));
    assert_eq!(parse_duration_input("1y", date()), Some(365));
    assert_eq!(parse_duration_input("2", NaiveDate::MAX), None);
}

#[test]
fn invalid_duration_edit_preserves_previous_value() {
    let mut app = app(vec![task(1, None, &[], 3)]);
    app.table_state.select(Some(0)); app.focus_area = FocusArea::Tasks;
    app.selected_task_field = TaskField::Duration;
    for value in ["0", "-2", "9223372036854775807"] {
        app.input_buffer = value.into();
        save_buffer_to_task(&mut app);
        app.recalculate_schedule();
        assert_eq!(app.get_current_project().tasks[0].duration(), 3);
    }
}

#[test]
fn child_outline_ids_remain_unique_after_twenty_six_siblings() {
    let mut tasks = vec![task(1, None, &[], 1)];
    tasks.extend((2..=80).map(|id| task(id, Some(1), &[], 1)));
    let app = app(tasks);
    let ids = app.generate_task_display_ids();
    assert_eq!(ids[&2], "1a");
    assert_eq!(ids[&28], "1aa");
    assert_eq!(ids.values().collect::<HashSet<_>>().len(), ids.len());
}

#[test]
fn progress_shortcut_keys_set_progress_only_on_focused_progress_cell() {
    let mut app = app(vec![task(1, None, &[], 2)]);
    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(0));
    app.selected_task_field = TaskField::Progress;
    app.history.clear();
    app.redo_history.clear();
    app.is_dirty = false;

    key(&mut app, KeyCode::Char('`'));
    assert_eq!(app.get_current_project().tasks[0].progress, 0);
    assert!(app.history.is_empty());
    assert!(!app.is_dirty);

    key(&mut app, KeyCode::Char('0'));
    assert_eq!(app.get_current_project().tasks[0].progress, 100);
    assert_eq!(app.history.len(), 1);
    assert!(app.is_dirty);

    key(&mut app, KeyCode::Char('0'));
    assert_eq!(app.get_current_project().tasks[0].progress, 100);
    assert_eq!(app.history.len(), 1);

    for (digit, expected) in [('1', 10), ('2', 20), ('3', 30), ('4', 40), ('5', 50), ('6', 60), ('7', 70), ('8', 80), ('9', 90)] {
        key(&mut app, KeyCode::Char(digit));
        assert_eq!(app.get_current_project().tasks[0].progress, expected);
    }

    let history_len = app.history.len();
    key(&mut app, KeyCode::Char('`'));
    assert_eq!(app.get_current_project().tasks[0].progress, 0);
    assert_eq!(app.history.len(), history_len + 1);

    app.selected_task_field = TaskField::Name;
    key(&mut app, KeyCode::Char('1'));
    assert_eq!(app.get_current_project().tasks[0].progress, 0);

    app.selected_task_field = TaskField::Progress;
    app.focus_area = FocusArea::Project(ProjectField::Name);
    key(&mut app, KeyCode::Char('1'));
    assert_eq!(app.get_current_project().tasks[0].progress, 0);

    app.focus_area = FocusArea::Tasks;
    key(&mut app, KeyCode::Char('o'));
    assert!(app.task_modal_open);
    app.task_modal_field = TaskField::Progress;
    key(&mut app, KeyCode::Char('1'));
    assert_eq!(app.get_current_project().tasks[0].progress, 0);
    assert_eq!(app.input_mode, InputMode::Normal);
    key(&mut app, KeyCode::Esc);

    key(&mut app, KeyCode::Enter);
    assert_eq!(app.input_mode, InputMode::Editing);
    assert_eq!(app.input_buffer, "0");
    key(&mut app, KeyCode::Char('1'));
    assert_eq!(app.input_buffer, "01");
    assert_eq!(app.get_current_project().tasks[0].progress, 0);
    key(&mut app, KeyCode::Esc);
}

#[test]
fn progress_digit_shortcut_is_undoable_and_same_value_is_a_noop() {
    let mut app = app(vec![task(1, None, &[], 2)]);
    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(0));
    app.selected_task_field = TaskField::Progress;
    app.history.clear();
    app.redo_history.clear();
    app.is_dirty = false;

    key(&mut app, KeyCode::Char('4'));
    assert_eq!(app.get_current_project().tasks[0].progress, 40);
    assert_eq!(app.history.len(), 1);
    assert!(app.is_dirty);

    key(&mut app, KeyCode::Char('4'));
    assert_eq!(app.history.len(), 1);

    key(&mut app, KeyCode::Char('u'));
    assert_eq!(app.get_current_project().tasks[0].progress, 0);
    assert_eq!(app.redo_history.len(), 1);

    key(&mut app, KeyCode::Char('6'));
    assert_eq!(app.get_current_project().tasks[0].progress, 60);
    assert_eq!(app.history.len(), 1);
    assert!(app.redo_history.is_empty());
}

#[test]
fn large_progress_is_clamped_before_narrowing_to_u8() {
    for value in ["101", "255", "256", "100000", "18446744073709551615"] {
        assert_eq!(parse_progress_input(value), Some(100));
    }
    let mut app = app(vec![task(1, None, &[], 1)]);
    app.table_state.select(Some(0)); app.focus_area = FocusArea::Tasks;
    app.selected_task_field = TaskField::Progress; app.input_buffer = "256".into();
    save_buffer_to_task(&mut app);
    assert_eq!(app.get_current_project().tasks[0].progress, 100);
}

#[test]
fn existing_todo_name_can_be_edited_and_undone() {
    let mut app = app(vec![]);
    app.all_projects.todo_list.push(TodoItem { text: "Old".into(), completed: false, subtasks: vec![] });
    key(&mut app, KeyCode::Char('T'));
    key(&mut app, KeyCode::Enter);
    assert!(app.editing_todo_name);
    assert_eq!(app.input_buffer, "Old");
    app.input_buffer = "Renamed".into();
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.all_projects.todo_list[0].text, "Renamed");
    assert!(app.todo_list_open);
    key(&mut app, KeyCode::Char('u'));
    assert_eq!(app.all_projects.todo_list[0].text, "Renamed");
    key(&mut app, KeyCode::Esc);
    assert!(!app.todo_list_open);
    key(&mut app, KeyCode::Char('u'));
    assert_eq!(app.all_projects.todo_list[0].text, "Old");
}

#[test]
fn todo_modal_captures_input_and_restores_focus() {
    let mut app = app(vec![task(1, None, &[], 3)]);
    app.all_projects.todo_list.push(TodoItem { text: "Todo".into(), completed: false, subtasks: vec![] });
    app.focus_area = FocusArea::Project(ProjectField::Name);

    key(&mut app, KeyCode::Char('T'));
    assert!(app.todo_list_open);

    key(&mut app, KeyCode::Char('D'));
    assert_eq!(app.get_current_project().tasks.len(), 1);
    key(&mut app, KeyCode::Char('X'));
    assert!(!app.get_current_project().archived);
    key(&mut app, KeyCode::Char('N'));
    assert_eq!(app.current_project_index, 0);
    key(&mut app, KeyCode::Char('?'));
    assert!(app.help_open);
    assert!(app.todo_list_open);
    key(&mut app, KeyCode::Esc);
    assert!(!app.help_open);
    assert!(app.todo_list_open);
    key(&mut app, KeyCode::Char('\\'));
    assert!(!app.column_config_open);
    key(&mut app, KeyCode::Tab);
    assert_eq!(app.focus_area, FocusArea::Project(ProjectField::Name));
    key(&mut app, KeyCode::Char('q'));
    assert!(!app.should_quit);
    assert!(!app.todo_list_open);
    assert_eq!(app.focus_area, FocusArea::Project(ProjectField::Name));

    key(&mut app, KeyCode::Char('T'));
    assert!(app.todo_list_open);
    key(&mut app, KeyCode::Char('T'));
    assert!(!app.todo_list_open);
    assert_eq!(app.focus_area, FocusArea::Project(ProjectField::Name));

    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(0));
    key(&mut app, KeyCode::Char('T'));
    key(&mut app, KeyCode::Esc);
    assert!(!app.todo_list_open);
    assert_eq!(app.focus_area, FocusArea::Tasks);
}

#[test]
fn todo_modal_escape_cancels_edit_before_closing() {
    let mut app = app(vec![]);
    app.all_projects.todo_list.push(TodoItem { text: "Old".into(), completed: false, subtasks: vec![] });

    key(&mut app, KeyCode::Char('T'));
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.input_mode, InputMode::Editing);
    app.input_buffer = "Changed".into();
    key(&mut app, KeyCode::Esc);
    assert!(app.todo_list_open);
    assert_eq!(app.input_mode, InputMode::Normal);
    assert_eq!(app.all_projects.todo_list[0].text, "Old");
    key(&mut app, KeyCode::Esc);
    assert!(!app.todo_list_open);
}

#[test]
fn completing_linked_todo_closes_modal_and_opens_task_progress() {
    let mut app = app(vec![task(1, None, &[], 3)]);
    app.get_current_project_mut().tasks[0].name = "Linked".into();
    app.all_projects.todo_list.push(TodoItem { text: "Linked".into(), completed: false, subtasks: vec![] });
    app.focus_area = FocusArea::Project(ProjectField::Name);

    key(&mut app, KeyCode::Char('T'));
    key(&mut app, KeyCode::Char(' '));
    assert!(app.all_projects.todo_list[0].completed);
    assert!(!app.todo_list_open);
    assert_eq!(app.focus_area, FocusArea::Tasks);
    assert_eq!(app.table_state.selected(), Some(0));
    assert_eq!(app.selected_task_field, TaskField::Progress);
    assert_eq!(app.input_mode, InputMode::Editing);
    assert_eq!(app.input_buffer, "0");
}

#[test]
fn todo_modal_editing_does_not_bleed_input_into_background() {
    let mut app = app(vec![task(1, None, &[], 3)]);
    app.all_projects.todo_list.push(TodoItem { text: "Todo".into(), completed: false, subtasks: vec![] });
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(160, 40)).unwrap();

    for focus in [FocusArea::Tasks, FocusArea::Project(ProjectField::Name)] {
        app.focus_area = focus;
        key(&mut app, KeyCode::Char('T'));
        key(&mut app, KeyCode::Enter);
        app.input_buffer = "SECRET".into();
        terminal.draw(|frame| ui(frame, &mut app)).unwrap();
        let rendered: String = terminal.backend().buffer().content().iter().map(|cell| cell.symbol()).collect();
        assert_eq!(rendered.matches("SECRET").count(), 1, "input leaked into background for {:?}", focus);
        key(&mut app, KeyCode::Esc);
        key(&mut app, KeyCode::Esc);
        assert!(!app.todo_list_open);
    }
}

#[test]
fn ctrl_f_is_available_inside_todo_modal() {
    let mut app = app(vec![]);
    key(&mut app, KeyCode::Char('T'));
    assert!(app.todo_list_open);
    ctrl(&mut app, 'f');
    assert_eq!(app.status_message, "Todo list is empty!");
    assert!(app.todo_list_open);
}

#[test]
fn task_modal_opens_from_focused_task_and_captures_input() {
    let mut app = app(vec![task(1, None, &[], 3)]);
    app.focus_area = FocusArea::Tasks;
    app.table_state.select(None);
    key(&mut app, KeyCode::Char('o'));
    assert!(!app.task_modal_open);
    assert_eq!(app.status_message, "Select a task to open the Task Modal.");

    app.focus_area = FocusArea::Project(ProjectField::Name);
    app.table_state.select(Some(0));
    key(&mut app, KeyCode::Char('o'));
    assert!(!app.task_modal_open);

    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(0));
    app.selected_task_field = TaskField::Progress;
    key(&mut app, KeyCode::Char('o'));
    assert!(app.task_modal_open);
    assert_eq!(app.task_modal_field, TaskField::Progress);

    app.status_message = "untouched".into();
    ctrl(&mut app, 's');
    assert_eq!(app.status_message, "untouched");
    key(&mut app, KeyCode::Char('T'));
    assert!(!app.todo_list_open);
    key(&mut app, KeyCode::Char('?'));
    assert!(app.help_open);
    assert!(app.task_modal_open);
    key(&mut app, KeyCode::Esc);
    assert!(!app.help_open);
    assert!(app.task_modal_open);
    key(&mut app, KeyCode::Char('D'));
    assert_eq!(app.get_current_project().tasks.len(), 1);
    key(&mut app, KeyCode::Char('o'));
    assert!(app.task_modal_open);

    key(&mut app, KeyCode::Char('q'));
    assert!(!app.task_modal_open);
    assert!(!app.should_quit);
    assert_eq!(app.focus_area, FocusArea::Tasks);
    assert_eq!(app.selected_task_field, TaskField::Progress);
}

#[test]
fn task_modal_navigation_clamps_through_editable_fields_only() {
    let mut app = app(vec![task(1, None, &[], 3)]);
    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(0));
    app.selected_task_field = TaskField::Name;
    key(&mut app, KeyCode::Char('o'));

    key(&mut app, KeyCode::Down);
    assert_eq!(app.task_modal_field, TaskField::AssignedTo);
    key(&mut app, KeyCode::Up);
    assert_eq!(app.task_modal_field, TaskField::Name);

    for expected in &TASK_FIELDS[1..] {
        key(&mut app, KeyCode::Char('j'));
        assert_eq!(app.task_modal_field, *expected);
    }
    key(&mut app, KeyCode::Char('j'));
    assert_eq!(app.task_modal_field, TaskField::Comment);
    for expected in TASK_FIELDS[..TASK_FIELDS.len() - 1].iter().rev() {
        key(&mut app, KeyCode::Char('k'));
        assert_eq!(app.task_modal_field, *expected);
    }
    key(&mut app, KeyCode::Char('k'));
    assert_eq!(app.task_modal_field, TaskField::Name);
}

#[test]
fn task_modal_edits_commit_per_field_recalculate_and_undo() {
    let mut app = app(vec![task(1, None, &[], 3)]);
    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(0));
    app.selected_task_field = TaskField::Duration;
    key(&mut app, KeyCode::Char('o'));

    key(&mut app, KeyCode::Enter);
    assert_eq!(app.input_mode, InputMode::Editing);
    assert_eq!(app.input_buffer, "3");
    app.input_buffer = "5".into();
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.input_mode, InputMode::Normal);
    assert!(app.task_modal_open);
    assert_eq!(app.get_current_project().tasks[0].duration(), 5);
    assert_eq!(app.get_current_project().tasks[0].end_date, add_days(date(), 4));
    assert!(app.is_dirty);
    assert_eq!(app.history.len(), 1);

    key(&mut app, KeyCode::Char('k'));
    key(&mut app, KeyCode::Char('k'));
    key(&mut app, KeyCode::Char('k'));
    assert_eq!(app.task_modal_field, TaskField::AssignedTo);
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.input_buffer, "Tester");
    app.input_buffer = "Alice".into();
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.get_current_project().tasks[0].assigned_to, "Alice");
    assert_eq!(app.history.len(), 2);

    key(&mut app, KeyCode::Char('u'));
    assert_eq!(app.get_current_project().tasks[0].assigned_to, "Alice");
    assert_eq!(app.history.len(), 2);

    key(&mut app, KeyCode::Esc);
    assert!(!app.task_modal_open);
    assert_eq!(app.selected_task_field, TaskField::AssignedTo);
    key(&mut app, KeyCode::Char('u'));
    assert_eq!(app.get_current_project().tasks[0].assigned_to, "Tester");
    key(&mut app, KeyCode::Char('u'));
    assert_eq!(app.get_current_project().tasks[0].duration(), 3);
    assert_eq!(app.get_current_project().tasks[0].end_date, add_days(date(), 2));
}

#[test]
fn task_modal_invalid_and_unchanged_edits_stay_and_skip_history() {
    let mut app = app(vec![task(1, None, &[], 3)]);
    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(0));
    app.selected_task_field = TaskField::Duration;
    key(&mut app, KeyCode::Char('o'));

    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.input_mode, InputMode::Normal);
    assert!(app.task_modal_open);
    assert_eq!(app.history.len(), 0);
    assert!(!app.is_dirty);

    key(&mut app, KeyCode::Enter);
    app.input_buffer = "bad".into();
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.input_mode, InputMode::Editing);
    assert_eq!(app.get_current_project().tasks[0].duration(), 3);
    assert_eq!(app.history.len(), 0);
    assert!(!app.is_dirty);
    assert!(error_message(&app).contains("Invalid duration"));
    assert_eq!(app.input_buffer, "bad");
    key(&mut app, KeyCode::Esc);
    assert!(app.error_modal.is_none());
    assert!(app.task_modal_open);
    assert_eq!(app.input_mode, InputMode::Editing);
    assert_eq!(app.input_buffer, "bad");

    app.input_buffer = "4".into();
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.input_mode, InputMode::Normal);
    assert_eq!(app.get_current_project().tasks[0].duration(), 4);
    assert_eq!(app.history.len(), 1);
    assert!(app.is_dirty);

    key(&mut app, KeyCode::Enter);
    app.input_buffer = "9".into();
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.input_mode, InputMode::Normal);
    assert!(app.task_modal_open);
    assert_eq!(app.get_current_project().tasks[0].duration(), 4);
    key(&mut app, KeyCode::Esc);
    assert!(!app.task_modal_open);
}

#[test]
fn task_modal_start_date_constraint_coexists_with_dependencies() {
    let mut app = app(vec![task(1, None, &[], 2), task(2, None, &[1], 1)]);
    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(1));
    app.selected_task_field = TaskField::StartDate;
    key(&mut app, KeyCode::Char('o'));

    key(&mut app, KeyCode::Enter);
    assert!(app.date_picker.is_some());
    assert_eq!(app.input_mode, InputMode::Normal);
    key(&mut app, KeyCode::Char('i'));
    assert_eq!(app.input_mode, InputMode::Editing);
    app.input_buffer = "12/31/2027".into();
    key(&mut app, KeyCode::Enter);
    let task = &app.get_current_project().tasks[1];
    assert_eq!(task.start_date_constraint, Some(NaiveDate::from_ymd_opt(2027, 12, 31).unwrap()));
    assert_eq!(task.start_date, NaiveDate::from_ymd_opt(2027, 12, 31));
    assert_eq!(task.depend_on_constraints, BTreeSet::from([1]));
    assert_eq!(app.history.len(), 1);
    assert!(app.task_modal_open);
}

#[test]
fn task_modal_edits_name_progress_dependencies_and_end_date() {
    let mut app = app(vec![task(1, None, &[], 3), task(2, None, &[], 2)]);
    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(0));
    app.selected_task_field = TaskField::Name;
    key(&mut app, KeyCode::Char('o'));

    key(&mut app, KeyCode::Enter);
    app.input_buffer = "Renamed".into();
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.get_current_project().tasks[0].name, "Renamed");
    for _ in 0..5 {
        key(&mut app, KeyCode::Char('j'));
    }
    assert_eq!(app.task_modal_field, TaskField::Progress);
    key(&mut app, KeyCode::Enter);
    app.input_buffer = "256".into();
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.get_current_project().tasks[0].progress, 100);

    key(&mut app, KeyCode::Esc);
    app.table_state.select(Some(1));
    app.selected_task_field = TaskField::Dependencies;
    key(&mut app, KeyCode::Char('o'));
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.input_buffer, "");
    app.input_buffer = "1, bogus".into();
    key(&mut app, KeyCode::Enter);
    let task = &app.get_current_project().tasks[1];
    assert_eq!(task.depend_on_constraints, BTreeSet::from([1]));
    assert_eq!(task.start_date_constraint, None);
    assert!(app.status_message.contains("Unknown dependency ID(s) ignored: bogus"));

    for _ in 0..3 {
        key(&mut app, KeyCode::Char('k'));
    }
    assert_eq!(app.task_modal_field, TaskField::EndDate);
    key(&mut app, KeyCode::Enter);
    assert!(app.date_picker.is_some());
    key(&mut app, KeyCode::Char('i'));
    app.input_buffer = "10/23/2026".into();
    key(&mut app, KeyCode::Enter);
    let task2 = &app.get_current_project().tasks[1];
    assert_eq!(task2.end_date_constraint, Some(NaiveDate::from_ymd_opt(2026, 10, 23).unwrap()));
    assert_eq!(task2.start_date, NaiveDate::from_ymd_opt(2026, 10, 22));
    assert_eq!(task2.duration(), 2);
}

#[test]
fn task_modal_renders_all_fields_when_columns_hidden_and_keeps_input_inside_modal() {
    let mut app = app(vec![task(1, None, &[], 3), task(2, Some(1), &[], 2)]);
    app.config.column_visibility = ColumnVisibility {
        assigned_to: false, start_date: false, end_date: false,
        duration: false, progress: false, dependencies: false,
    };
    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(1));
    app.selected_task_field = TaskField::Name;
    key(&mut app, KeyCode::Char('o'));
    key(&mut app, KeyCode::Enter);
    app.input_buffer = "SECRET".into();

    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(160, 40)).unwrap();
    terminal.draw(|frame| ui(frame, &mut app)).unwrap();
    let buffer = terminal.backend().buffer().clone();
    let rendered: String = buffer.content().iter().map(|cell| cell.symbol()).collect();
    for label in [
        "Outline ID", "Name", "Assigned To", "Start Date", "Scheduled Start",
        "End Date", "Scheduled End", "Duration", "Progress", "Dependencies", "Link",
        "Parent", "Comment",
    ] {
        assert!(rendered.contains(label), "missing modal label: {label}");
    }
    assert_eq!(rendered.matches("SECRET").count(), 1, "input leaked into background");
    assert!(rendered.contains("SECRET_"));
}

#[test]
fn all_date_editors_accept_configured_format_dates() {
    let expected = NaiveDate::from_ymd_opt(2027, 12, 31).unwrap();
    assert_eq!(parse_date_input("12/31/2027", DEFAULT_DATE_FORMAT), Some(expected));
    assert_eq!(parse_date_input("12/31/27", DEFAULT_DATE_FORMAT), None);
    assert_eq!(parse_date_input("12/31/27", "%m/%d/%y"), Some(expected));
    assert_eq!(parse_date_input("31.12.2027", "%d.%m.%Y"), Some(expected));
    assert_eq!(parse_date_input("31.12.2027", DEFAULT_DATE_FORMAT), None);
    assert_eq!(parse_date_input("TODAY", "%d.%m.%Y"), Some(Local::now().date_naive()));
    let mut app = app(vec![task(1, None, &[], 1)]);
    for field in [ProjectField::StartDate, ProjectField::EndDate] {
        app.focus_area = FocusArea::Project(field); app.input_buffer = "12/31/2027".into();
        save_buffer_to_task(&mut app);
    }
    assert_eq!(app.get_current_project().project_start_date, expected);
    assert_eq!(app.get_current_project().project_end_date, Some(expected));
    app.focus_area = FocusArea::Tasks; app.table_state.select(Some(0));
    app.selected_task_field = TaskField::StartDate; app.input_buffer = "12/31/2027".into();
    save_buffer_to_task(&mut app); app.recalculate_schedule();
    assert_eq!(app.get_current_project().tasks[0].start_date_constraint, Some(expected));
    app.selected_task_field = TaskField::Duration; app.input_buffer = String::new();
    save_buffer_to_task(&mut app);
    assert_eq!(app.get_current_project().tasks[0].duration_constraint, None);
    app.selected_task_field = TaskField::EndDate; app.input_buffer = "01/02/2028".into();
    save_buffer_to_task(&mut app);
    app.recalculate_schedule();
    assert_eq!(app.get_current_project().tasks[0].duration(), 3);
    app.selected_task_field = TaskField::StartDate;
    load_buffer_for_editing(&mut app);
    assert_eq!(app.input_buffer, "12/31/2027");
}

#[test]
fn custom_date_format_applies_to_editing_display_and_errors() {
    let mut app = app(vec![task(1, None, &[], 3)]);
    app.config.date_format = "%Y-%m-%d".into();
    app.focus_area = FocusArea::Project(ProjectField::StartDate);
    load_buffer_for_editing(&mut app);
    assert_eq!(app.input_buffer, "2026-10-17");
    app.input_buffer = "2027-12-31".into();
    save_buffer_to_task(&mut app);
    assert_eq!(app.get_current_project().project_start_date, NaiveDate::from_ymd_opt(2027, 12, 31).unwrap());
    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(0));
    app.selected_task_field = TaskField::StartDate;
    app.input_buffer = "2027-12-31".into();
    save_buffer_to_task(&mut app);
    app.recalculate_schedule();
    assert_eq!(app.get_current_project().tasks[0].start_date, NaiveDate::from_ymd_opt(2027, 12, 31));
    load_buffer_for_editing(&mut app);
    assert_eq!(app.input_buffer, "2027-12-31");
    app.input_buffer = "12/31/2027".into();
    save_buffer_to_task(&mut app);
    assert!(error_message(&app).contains("%Y-%m-%d"));

    app.get_current_project_mut().project_start_date = NaiveDate::from_ymd_opt(2027, 12, 31).unwrap();
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(160, 40)).unwrap();
    terminal.draw(|frame| ui(frame, &mut app)).unwrap();
    let rendered: String = terminal.backend().buffer().content().iter().map(|cell| cell.symbol()).collect();
    assert!(rendered.contains("2027-12-31"));
}

#[test]
fn date_format_validation_requires_complete_date_with_year() {
    assert!(validate_date_format("%m/%d/%Y").is_ok());
    assert!(validate_date_format("%d.%m.%y").is_ok());
    assert!(validate_date_format("%Y-%m-%d").is_ok());
    for bad in ["", "   ", "%Y-%m-%d %Q", "%m/%d", "%Y", "%Y-%m-%d %H:%M"] {
        assert!(validate_date_format(bad).is_err(), "expected {bad:?} to be rejected");
    }
}

#[test]
fn atomic_save_leaves_no_temporary_files() {
    let file = TestData::new();
    let mut app = file.new_app();
    app.get_current_project_mut().project_name = "Saved".into();
    app.save_all_projects().unwrap();
    let saved: AllProjectsData = serde_json::from_slice(&fs::read(file.path()).unwrap()).unwrap();
    assert_eq!(saved.projects[0].project_name, "Saved");
    let names: Vec<String> = fs::read_dir(&file.0).unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names.len(), 2);
    assert!(names.contains(&"projects.json".to_string()));
    assert!(names.contains(&"config.toml".to_string()));
}

#[test]
fn automatic_saves_never_overwrite_external_changes() {
    let file = TestData::new();
    let mut original = app(vec![]).all_projects;
    original.projects.push(project("Second", vec![]));
    for operation in 0..3 {
        let mut app = file.load(&original);
        let external = b"changed by another instance";
        fs::write(file.path(), external).unwrap();
        match operation {
            0 => app.add_new_project(),
            1 => app.next_project(),
            _ => app.previous_project(),
        }
        assert_eq!(fs::read(file.path()).unwrap(), external);
        assert_eq!(app.current_project_index, 0);
        assert_eq!(app.all_projects.projects.len(), 2);
        assert!(error_message(&app).contains("externally"));
        assert!(app.status_message.starts_with("Projects loaded successfully"));
    }
}

#[test]
fn deleting_the_data_file_is_also_a_save_conflict() {
    let file = TestData::new();
    let mut app = file.new_app();
    fs::remove_file(file.path()).unwrap();
    assert_eq!(app.save_all_projects().unwrap_err().kind(), io::ErrorKind::AlreadyExists);
    assert!(!file.path().exists());
}

#[test]
fn explicit_overwrite_requires_two_consecutive_save_keys() {
    let file = TestData::new();
    let mut app = file.new_app();
    let external = b"external content";
    fs::write(file.path(), external).unwrap();
    ctrl(&mut app, 's');
    assert!(app.save_conflict_pending);
    assert_eq!(fs::read(file.path()).unwrap(), external);
    key(&mut app, KeyCode::Char('?'));
    key(&mut app, KeyCode::Char('?'));
    ctrl(&mut app, 's');
    assert!(app.save_conflict_pending);
    assert_eq!(fs::read(file.path()).unwrap(), external);
    ctrl(&mut app, 's');
    assert!(!app.save_conflict_pending);
    assert!(serde_json::from_slice::<AllProjectsData>(&fs::read(file.path()).unwrap()).is_ok());
}

#[test]
fn archive_and_project_order_have_independent_undo_steps() {
    let mut app = app(vec![]);
    app.all_projects.projects.push(project("Second", vec![]));
    app.archive_current_project();
    assert!(app.all_projects.projects[0].archived);
    app.undo();
    assert!(!app.all_projects.projects[0].archived);
    assert_eq!(app.current_project_index, 0);
    app.move_project_forward();
    assert_eq!(app.current_project_index, 1);
    app.undo();
    assert_eq!(app.current_project_index, 0);
    assert_eq!(app.all_projects.projects[0].project_name, "Test");
    app.redo();
    assert_eq!(app.current_project_index, 1);
}

#[test]
fn column_and_timeline_settings_can_be_undone() {
    let mut app = app(vec![]);
    key(&mut app, KeyCode::Char('Z'));
    assert!(app.config.compact_timeline);
    key(&mut app, KeyCode::Char('u'));
    assert!(!app.config.compact_timeline);
    key(&mut app, KeyCode::Char('\\'));
    key(&mut app, KeyCode::Enter);
    assert!(!app.config.column_visibility.assigned_to);
    key(&mut app, KeyCode::Char('\\'));
    key(&mut app, KeyCode::Char('u'));
    assert!(app.config.column_visibility.assigned_to);
}

#[test]
fn restoring_after_undoing_deletion_does_not_duplicate_project() {
    let mut app = app(vec![]);
    app.all_projects.projects.push(project("Second", vec![]));
    app.delete_current_project();
    app.undo();
    app.restore_deleted_project();
    assert_eq!(app.all_projects.projects.len(), 2);
    assert!(app.deleted_projects.is_empty());
}

#[test]
fn dates_at_supported_limits_render_without_overflow() {
    for date in [NaiveDate::MIN, NaiveDate::MAX] {
        let mut app = app(vec![task(1, None, &[], 1)]);
        app.get_current_project_mut().project_start_date = date;
        app.get_current_project_mut().day_offset = i64::MAX;
        app.recalculate_schedule();
        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(160, 40)).unwrap();
        terminal.draw(|frame| ui(frame, &mut app)).unwrap();
    }
}

#[test]
fn viewport_scrolling_is_saturating_and_not_undoable() {
    let mut app = app(vec![task(1, None, &[], 1)]);
    app.get_current_project_mut().day_offset = i64::MAX;
    key(&mut app, KeyCode::Char('L'));
    assert_eq!(app.get_current_project().day_offset, i64::MAX);
    key(&mut app, KeyCode::Char('H'));
    assert_eq!(app.get_current_project().day_offset, i64::MAX - 1);
    assert!(!app.is_dirty);
    assert!(app.history.is_empty());
}

#[test]
fn footer_shows_only_status_and_help_hint() {
    let mut app = app(vec![]);
    app.config.ntfy_topic = Some("secret-topic".into());
    app.status_message = "Status text".into();
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(120, 30)).unwrap();

    terminal.draw(|frame| ui(frame, &mut app)).unwrap();
    let normal: String = terminal.backend().buffer().content().iter().map(|cell| cell.symbol()).collect();
    assert!(normal.contains("Status text"));
    assert!(normal.contains("(?) Help"));
    assert!(!normal.contains("ntfy"));
    assert!(!normal.contains("secret-topic"));

    app.focus_area = FocusArea::Project(ProjectField::Name);
    key(&mut app, KeyCode::Enter);
    app.status_message = "Editing status".into();
    terminal.draw(|frame| ui(frame, &mut app)).unwrap();
    let editing: String = terminal.backend().buffer().content().iter().map(|cell| cell.symbol()).collect();
    assert!(editing.contains("Editing status"));
    assert!(!editing.contains("(?) Help"));
    assert!(!editing.contains("Editing..."));
    assert!(!editing.contains("Ctrl-w"));
}

#[test]
fn theme_config_defaults_to_dark_and_rejects_unknown_values() {
    let default: AppConfigRaw = toml_edit::de::from_str("projects_file = \"/tmp/projects.json\"\n").unwrap();
    assert_eq!(default.theme, Theme::Dark);
    assert_eq!(default.date_format, DEFAULT_DATE_FORMAT);
    assert_eq!(default.week_start, WeekStart::Monday);
    let light: AppConfigRaw = toml_edit::de::from_str(
        "projects_file = \"/tmp/projects.json\"\ntheme = \"light\"\ndate_format = \"%Y-%m-%d\"\n",
    ).unwrap();
    assert_eq!(light.theme, Theme::Light);
    assert_eq!(light.date_format, "%Y-%m-%d");
    assert!(toml_edit::de::from_str::<AppConfigRaw>(
        "projects_file = \"/tmp/projects.json\"\ntheme = \"sepia\"\n",
    ).is_err());
}

#[test]
fn missing_theme_is_written_on_save_while_preserving_comments() {
    let file = TestData::new();
    fs::write(file.config_path(), "# keep this comment\nprojects_file = \"/tmp/projects.json\"\n").unwrap();
    let config = AppConfig::default_with_projects(PathBuf::from("/tmp/projects.json"));
    save_config_preserving_edits(&file.config_path(), &config).unwrap();
    let saved = fs::read_to_string(file.config_path()).unwrap();
    assert!(saved.contains("# keep this comment"));
    assert!(saved.contains("theme = \"dark\""));
    assert!(saved.contains("date_format = \"%m/%d/%Y\""));
    assert!(saved.contains("week_start = \"monday\""));
    let raw: AppConfigRaw = toml_edit::de::from_str(&saved).unwrap();
    assert_eq!(raw.theme, Theme::Dark);
    assert_eq!(raw.date_format, DEFAULT_DATE_FORMAT);
    assert_eq!(raw.week_start, WeekStart::Monday);
}

#[test]
fn both_themes_render_all_surfaces() {
    for theme in [Theme::Dark, Theme::Light] {
        let mut app = app(vec![task(1, None, &[], 3), task(2, None, &[1], 2)]);
        app.config.theme = theme;
        app.all_projects.todo_list.push(TodoItem {
            text: "Todo".into(),
            completed: false,
            subtasks: vec![SubTask { text: "Sub".into(), completed: false }],
        });
        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(160, 40)).unwrap();
        terminal.draw(|frame| ui(frame, &mut app)).unwrap();
        app.todo_list_open = true;
        terminal.draw(|frame| ui(frame, &mut app)).unwrap();
        app.todo_list_open = false;
        app.help_open = true;
        terminal.draw(|frame| ui(frame, &mut app)).unwrap();
        app.help_open = false;
        app.column_config_open = true;
        terminal.draw(|frame| ui(frame, &mut app)).unwrap();
        app.column_config_open = false;
        app.task_modal_open = true;
        app.table_state.select(Some(0));
        app.task_modal_field = TaskField::Name;
        app.input_mode = InputMode::Editing;
        app.input_buffer = "Edit".into();
        terminal.draw(|frame| ui(frame, &mut app)).unwrap();
        app.task_modal_open = false;
        app.input_mode = InputMode::Normal;
        app.show_error("Theme failure.");
        terminal.draw(|frame| ui(frame, &mut app)).unwrap();
        let rendered: String = terminal.backend().buffer().content().iter().map(|cell| cell.symbol()).collect();
        assert!(rendered.contains("Theme failure."));
    }
}

fn find_text_in_buffer(buffer: &ratatui::buffer::Buffer, needle: &str) -> Option<(u16, u16)> {
    for y in 0..buffer.area.height {
        let row: String = (0..buffer.area.width)
            .map(|x| buffer.cell(ratatui::layout::Position::new(x, y)).unwrap().symbol())
            .collect();
        if let Some(byte_index) = row.find(needle) {
            let x = row[..byte_index].chars().count() as u16;
            return Some((x, y));
        }
    }
    None
}

#[test]
fn active_task_cell_is_colored_without_a_marker() {
    for editing in [false, true] {
        let mut app = app(vec![task(1, None, &[], 3), task(2, None, &[], 2)]);
        app.get_current_project_mut().tasks[0].name = "Alpha".into();
        app.focus_area = FocusArea::Tasks;
        app.table_state.select(Some(0));
        app.selected_task_field = TaskField::Name;
        if editing {
            app.input_mode = InputMode::Editing;
            app.input_buffer = "Beta".into();
        }

        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(160, 40)).unwrap();
        terminal.draw(|frame| ui(frame, &mut app)).unwrap();
        let buffer = terminal.backend().buffer().clone();
        let rendered: String = buffer.content().iter().map(|cell| cell.symbol()).collect();
        assert!(!rendered.contains("> "), "marker leaked into rendered UI");

        let visible_text = if editing { "Beta" } else { "Alpha" };
        let (x, y) = find_text_in_buffer(&buffer, visible_text).expect("task text rendered");
        let palette = Palette::for_theme(Theme::Dark);
        let expected_bg = if editing { palette.edit_cell_bg } else { palette.focus_bg };
        assert_eq!(
            buffer.cell(ratatui::layout::Position::new(x, y)).unwrap().bg,
            expected_bg
        );

        if editing {
            let expected_cursor = ratatui::layout::Position::new(
                x + UnicodeWidthStr::width(visible_text) as u16,
                y,
            );
            assert_eq!(terminal.get_cursor_position().unwrap(), expected_cursor);
        }
    }
}

#[test]
fn selected_todo_item_is_colored_without_a_marker() {
    let mut app = app(vec![]);
    app.all_projects.todo_list.push(TodoItem {
        text: "TodoEntry".into(),
        completed: false,
        subtasks: vec![],
    });
    app.todo_list_open = true;
    app.todo_list_state.select(Some(0));

    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(160, 40)).unwrap();
    terminal.draw(|frame| ui(frame, &mut app)).unwrap();
    let buffer = terminal.backend().buffer().clone();
    let rendered: String = buffer.content().iter().map(|cell| cell.symbol()).collect();
    assert!(!rendered.contains("> "), "marker leaked into todo list");

    let (x, y) = find_text_in_buffer(&buffer, "TodoEntry").expect("todo text rendered");
    let palette = Palette::for_theme(Theme::Dark);
    assert_eq!(
        buffer.cell(ratatui::layout::Position::new(x, y)).unwrap().bg,
        palette.focus_bg
    );
}

#[test]
fn help_modal_scrolls_and_closes_with_q() {
    let mut app = app(vec![task(1, None, &[], 3)]);
    let last_line = help_content(Palette::for_theme(app.config.theme)).len() as u16 - 1;

    key(&mut app, KeyCode::Char('?'));
    assert!(app.help_open);
    assert_eq!(app.help_scroll, 0);

    key(&mut app, KeyCode::Char('j'));
    key(&mut app, KeyCode::Down);
    assert_eq!(app.help_scroll, 2);
    key(&mut app, KeyCode::PageDown);
    assert_eq!(app.help_scroll, 12);
    key(&mut app, KeyCode::Char('k'));
    assert_eq!(app.help_scroll, 11);
    key(&mut app, KeyCode::PageUp);
    assert_eq!(app.help_scroll, 1);
    key(&mut app, KeyCode::Char('g'));
    assert_eq!(app.help_scroll, 0);
    key(&mut app, KeyCode::Char('G'));
    assert_eq!(app.help_scroll, last_line);
    key(&mut app, KeyCode::Home);
    assert_eq!(app.help_scroll, 0);
    key(&mut app, KeyCode::End);
    assert_eq!(app.help_scroll, last_line);

    key(&mut app, KeyCode::Char('q'));
    assert!(!app.help_open);
    assert!(!app.should_quit);

    key(&mut app, KeyCode::Char('?'));
    assert!(app.help_open);
    assert_eq!(app.help_scroll, 0);
    key(&mut app, KeyCode::Esc);
    assert!(!app.help_open);
}

#[test]
fn help_modal_keeps_hints_visible_and_scrollbar_reaches_bottom() {
    let mut app = app(vec![task(1, None, &[], 3)]);
    app.help_open = true;
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(120, 24)).unwrap();

    terminal.draw(|frame| ui(frame, &mut app)).unwrap();
    let buffer = terminal.backend().buffer();
    assert!(find_text_in_buffer(buffer, "NAVIGATION").is_some());
    assert!(find_text_in_buffer(buffer, "Undo / Redo").is_none());
    assert!(find_text_in_buffer(buffer, "Close").is_some());

    let area = centered_rect(60, 80, ratatui::layout::Rect::new(0, 0, 120, 24));
    let inner = Block::default().borders(Borders::ALL).inner(area);
    let scroll_height = inner.height - 1;
    let scrollbar_x = inner.x + inner.width - 1;
    let bottom_track_y = inner.y + scroll_height - 2;
    assert_eq!(
        buffer.cell(ratatui::layout::Position::new(scrollbar_x, bottom_track_y)).unwrap().symbol(),
        "║"
    );

    app.help_scroll = u16::MAX;
    terminal.draw(|frame| ui(frame, &mut app)).unwrap();
    let buffer = terminal.backend().buffer();
    assert!(find_text_in_buffer(buffer, "NAVIGATION").is_none());
    assert!(find_text_in_buffer(buffer, "Undo / Redo").is_some());
    assert!(find_text_in_buffer(buffer, "Close").is_some());
    assert!(app.help_scroll < u16::MAX);
    assert_eq!(
        buffer.cell(ratatui::layout::Position::new(scrollbar_x, bottom_track_y)).unwrap().symbol(),
        "█"
    );
}

#[test]
fn help_modal_opens_over_every_modal_and_returns_to_it() {
    let mut app = app(vec![task(1, None, &[], 3)]);
    app.all_projects.todo_list.push(TodoItem { text: "Todo".into(), completed: false, subtasks: vec![] });
    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(0));
    app.selected_task_field = TaskField::Name;

    key(&mut app, KeyCode::Char('o'));
    assert!(app.task_modal_open);
    key(&mut app, KeyCode::Char('j'));
    let modal_field = app.task_modal_field;
    key(&mut app, KeyCode::Char('?'));
    assert!(app.help_open);
    assert!(app.task_modal_open);
    key(&mut app, KeyCode::Char('j'));
    assert_eq!(app.help_scroll, 1);
    assert_eq!(app.task_modal_field, modal_field);
    key(&mut app, KeyCode::Char('?'));
    assert!(!app.help_open);
    assert!(app.task_modal_open);
    assert_eq!(app.task_modal_field, modal_field);
    key(&mut app, KeyCode::Esc);
    assert!(!app.task_modal_open);

    key(&mut app, KeyCode::Char('T'));
    assert!(app.todo_list_open);
    key(&mut app, KeyCode::Char('?'));
    assert!(app.help_open);
    assert!(app.todo_list_open);
    key(&mut app, KeyCode::Char('q'));
    assert!(!app.help_open);
    assert!(app.todo_list_open);
    assert!(!app.should_quit);
    key(&mut app, KeyCode::Esc);
    assert!(!app.todo_list_open);

    key(&mut app, KeyCode::Char('\\'));
    assert!(app.column_config_open);
    let column = app.column_config_selected;
    key(&mut app, KeyCode::Char('?'));
    assert!(app.help_open);
    assert!(app.column_config_open);
    key(&mut app, KeyCode::Char('j'));
    assert_eq!(app.help_scroll, 1);
    assert_eq!(app.column_config_selected, column);
    key(&mut app, KeyCode::Esc);
    assert!(!app.help_open);
    assert!(app.column_config_open);
    key(&mut app, KeyCode::Esc);
    assert!(!app.column_config_open);

    app.focus_area = FocusArea::Project(ProjectField::StartDate);
    key(&mut app, KeyCode::Enter);
    assert!(app.date_picker.is_some());
    let highlighted = app.date_picker.unwrap().highlighted;
    key(&mut app, KeyCode::Char('?'));
    assert!(app.help_open);
    assert!(app.date_picker.is_some());
    key(&mut app, KeyCode::Char('l'));
    assert_eq!(app.date_picker.unwrap().highlighted, highlighted);
    key(&mut app, KeyCode::Esc);
    assert!(!app.help_open);
    assert!(app.date_picker.is_some());
    assert_eq!(app.date_picker.unwrap().highlighted, highlighted);
    key(&mut app, KeyCode::Esc);
    assert!(app.date_picker.is_none());
}

#[test]
fn question_mark_is_literal_text_while_editing_inside_modals() {
    let mut app = app(vec![task(1, None, &[], 3)]);
    app.all_projects.todo_list.push(TodoItem { text: "Todo".into(), completed: false, subtasks: vec![] });
    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(0));

    key(&mut app, KeyCode::Char('o'));
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.input_mode, InputMode::Editing);
    app.input_buffer.clear();
    key(&mut app, KeyCode::Char('?'));
    assert!(!app.help_open);
    assert_eq!(app.input_buffer, "?");
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Esc);
    assert!(!app.task_modal_open);

    key(&mut app, KeyCode::Char('T'));
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.input_mode, InputMode::Editing);
    app.input_buffer.clear();
    key(&mut app, KeyCode::Char('?'));
    assert!(!app.help_open);
    assert_eq!(app.input_buffer, "?");
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Esc);

    app.focus_area = FocusArea::Project(ProjectField::StartDate);
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Char('i'));
    assert_eq!(app.input_mode, InputMode::Editing);
    app.input_buffer.clear();
    key(&mut app, KeyCode::Char('?'));
    assert!(!app.help_open);
    assert_eq!(app.input_buffer, "?");
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Esc);
}

#[test]
fn modals_render_without_inline_hotkey_tips() {
    let mut app = app(vec![task(1, None, &[], 3)]);
    app.all_projects.todo_list.push(TodoItem { text: "Todo".into(), completed: false, subtasks: vec![] });
    app.table_state.select(Some(0));
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(160, 40)).unwrap();

    app.task_modal_open = true;
    terminal.draw(|frame| ui(frame, &mut app)).unwrap();
    let rendered: String = terminal.backend().buffer().content().iter().map(|cell| cell.symbol()).collect();
    assert!(rendered.contains("Task Modal"));
    assert!(!rendered.contains("j/k: Field"));
    app.task_modal_open = false;

    app.todo_list_open = true;
    terminal.draw(|frame| ui(frame, &mut app)).unwrap();
    let rendered: String = terminal.backend().buffer().content().iter().map(|cell| cell.symbol()).collect();
    assert!(rendered.contains("Todo List"));
    assert!(!rendered.contains("a/i: Add subtask"));
    app.todo_list_open = false;

    app.column_config_open = true;
    terminal.draw(|frame| ui(frame, &mut app)).unwrap();
    let rendered: String = terminal.backend().buffer().content().iter().map(|cell| cell.symbol()).collect();
    assert!(rendered.contains("Column Visibility"));
    assert!(!rendered.contains("j/k: move"));
    app.column_config_open = false;

    app.focus_area = FocusArea::Project(ProjectField::StartDate);
    key(&mut app, KeyCode::Enter);
    terminal.draw(|frame| ui(frame, &mut app)).unwrap();
    let rendered: String = terminal.backend().buffer().content().iter().map(|cell| cell.symbol()).collect();
    assert!(rendered.contains("Date Picker"));
    assert!(!rendered.contains("hjkl: day"));
}

#[test]
fn task_link_and_comment_defaults_and_serialization() {
    let json = r#"{"projects":[{"project_name":"P","project_start_date":"2026-10-17","project_end_date":null,"day_offset":0,"tasks":[{"id":1,"name":"T","assigned_to":"A","duration":1,"progress":0,"dependencies":[],"manual_start_date":null,"parent_id":null}],"archived":false}],"active_project_index":0,"todo_list":[]}"#;
    let data: AllProjectsData = serde_json::from_str(json).unwrap();
    let loaded = &data.projects[0].tasks[0];
    assert_eq!(loaded.link, None);
    assert_eq!(loaded.comment, "");

    let mut t = task(1, None, &[], 1);
    let value = serde_json::to_value(&t).unwrap();
    assert!(value.get("link").is_none());
    assert_eq!(value.get("comment").unwrap().as_str(), Some(""));
    t.link = Some("https://example.com".into());
    t.comment = "line1\nline2".into();
    let round_trip: Task = serde_json::from_str(&serde_json::to_string(&t).unwrap()).unwrap();
    assert_eq!(round_trip.link.as_deref(), Some("https://example.com"));
    assert_eq!(round_trip.comment, "line1\nline2");
}

#[test]
fn link_and_comment_are_modal_only_fields() {
    let mut app = app(vec![task(1, None, &[], 3)]);
    assert!(!task_field_visible(&app, TaskField::Link));
    assert!(!task_field_visible(&app, TaskField::Comment));
    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(0));
    app.selected_task_field = TaskField::Dependencies;
    select_next_field(&mut app);
    assert_eq!(app.selected_task_field, TaskField::Name);
    select_previous_field(&mut app);
    assert_eq!(app.selected_task_field, TaskField::Dependencies);
}

#[test]
fn task_modal_edits_link_trims_and_clears() {
    let mut app = app(vec![task(1, None, &[], 3)]);
    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(0));
    app.selected_task_field = TaskField::Link;
    key(&mut app, KeyCode::Char('o'));
    assert_eq!(app.task_modal_field, TaskField::Link);

    key(&mut app, KeyCode::Enter);
    assert_eq!(app.input_mode, InputMode::Editing);
    assert_eq!(app.input_buffer, "");
    app.input_buffer = "  https://example.com/a  ".into();
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.input_mode, InputMode::Normal);
    assert_eq!(app.get_current_project().tasks[0].link.as_deref(), Some("https://example.com/a"));
    assert!(app.is_dirty);
    assert_eq!(app.history.len(), 1);

    key(&mut app, KeyCode::Enter);
    assert_eq!(app.input_buffer, "https://example.com/a");
    app.input_buffer = "   ".into();
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.get_current_project().tasks[0].link, None);
    assert_eq!(app.history.len(), 2);
}

#[test]
fn task_modal_edits_multiline_comment_and_newlines_only_in_comment() {
    let mut app = app(vec![task(1, None, &[], 3)]);
    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(0));
    app.selected_task_field = TaskField::Comment;
    key(&mut app, KeyCode::Char('o'));
    assert_eq!(app.task_modal_field, TaskField::Comment);

    key(&mut app, KeyCode::Enter);
    assert_eq!(app.input_mode, InputMode::Editing);
    for c in "First".chars() {
        key(&mut app, KeyCode::Char(c));
    }
    dispatch_event(&mut app, Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT)));
    dispatch_event(&mut app, Event::Key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::CONTROL)));
    for c in "  second  ".chars() {
        key(&mut app, KeyCode::Char(c));
    }
    assert_eq!(app.input_buffer, "First\n\n  second  ");
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.get_current_project().tasks[0].comment, "First\n\n  second  ");
    assert_eq!(app.input_mode, InputMode::Normal);
    assert_eq!(app.history.len(), 1);
    assert!(app.is_dirty);

    key(&mut app, KeyCode::Enter);
    app.input_buffer = " \n \n".into();
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.get_current_project().tasks[0].comment, "");
    assert_eq!(app.history.len(), 2);

    key(&mut app, KeyCode::Esc);
    assert!(!app.task_modal_open);
    app.selected_task_field = TaskField::Name;
    key(&mut app, KeyCode::Char('o'));
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.input_buffer, "Task1");
    dispatch_event(&mut app, Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT)));
    dispatch_event(&mut app, Event::Key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::CONTROL)));
    assert_eq!(app.input_buffer, "Task1");
    assert_eq!(app.input_mode, InputMode::Editing);
    key(&mut app, KeyCode::Esc);
}

#[test]
fn wrap_text_preserves_newlines_and_hard_breaks_long_tokens() {
    assert_eq!(wrap_text("hello world", 7), vec!["hello", "world"]);
    assert_eq!(wrap_text("one two three", 7), vec!["one two", "three"]);
    assert_eq!(wrap_text("a\n\nb", 10), vec!["a", "", "b"]);
    assert_eq!(wrap_text("abcdefgh", 3), vec!["abc", "def", "gh"]);
    assert_eq!(wrap_text("", 5), vec![""]);
}

#[test]
fn task_modal_comment_scrolls_and_follows_end_while_editing() {
    let mut app = app(vec![task(1, None, &[], 3)]);
    app.get_current_project_mut().tasks[0].comment = (1..=30)
        .map(|i| format!("line {i:02}"))
        .collect::<Vec<_>>()
        .join("\n");
    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(0));
    app.selected_task_field = TaskField::Comment;
    key(&mut app, KeyCode::Char('o'));

    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
    terminal.draw(|frame| ui(frame, &mut app)).unwrap();
    assert!(app.comment_max_scroll > 0);
    assert_eq!(app.comment_scroll, 0);
    let rendered: String = terminal.backend().buffer().content().iter().map(|cell| cell.symbol()).collect();
    assert!(rendered.contains("line 01"));
    assert!(!rendered.contains("line 30"));

    key(&mut app, KeyCode::PageDown);
    assert!(app.comment_scroll > 0);
    key(&mut app, KeyCode::PageUp);
    assert_eq!(app.comment_scroll, 0);

    key(&mut app, KeyCode::Enter);
    terminal.draw(|frame| ui(frame, &mut app)).unwrap();
    assert_eq!(app.comment_scroll, app.comment_max_scroll);
    let rendered: String = terminal.backend().buffer().content().iter().map(|cell| cell.symbol()).collect();
    assert!(rendered.contains("line 30"));
    assert!(!rendered.contains("line 01"));
}

#[test]
fn week_start_config_is_case_insensitive_validated_and_preserved() {
    let parse = |week_start: &str| -> Result<AppConfigRaw, _> {
        toml_edit::de::from_str(&format!(
            "projects_file = \"/tmp/projects.json\"\nweek_start = \"{week_start}\"\n"
        ))
    };
    assert_eq!(parse("monday").unwrap().week_start, WeekStart::Monday);
    assert_eq!(parse("SUNDAY").unwrap().week_start, WeekStart::Sunday);
    assert_eq!(parse("Saturday").unwrap().week_start, WeekStart::Saturday);
    for bad in ["mon", "sun", "friday", "1"] {
        assert!(parse(bad).is_err(), "expected week_start {bad:?} to be rejected");
    }

    let file = TestData::new();
    fs::write(
        file.config_path(),
        "# keep me\nprojects_file = \"/tmp/projects.json\"\nweek_start = \"sunday\"\n# and me\n",
    ).unwrap();
    let mut config = AppConfig::default_with_projects(PathBuf::from("/tmp/projects.json"));
    config.week_start = WeekStart::Sunday;
    config.compact_timeline = true;
    save_config_preserving_edits(&file.config_path(), &config).unwrap();
    let saved = fs::read_to_string(file.config_path()).unwrap();
    assert!(saved.contains("# keep me"));
    assert!(saved.contains("# and me"));
    assert!(saved.contains("week_start = \"sunday\""));
    assert!(saved.contains("compact_timeline = true"));
    let raw: AppConfigRaw = toml_edit::de::from_str(&saved).unwrap();
    assert_eq!(raw.week_start, WeekStart::Sunday);
}

#[test]
fn date_picker_navigation_moves_days_weeks_months_years_and_today() {
    let mut app = app(vec![task(1, None, &[], 3)]);
    let leap_day = NaiveDate::from_ymd_opt(2024, 2, 29).unwrap();
    app.get_current_project_mut().project_start_date = leap_day;
    app.recalculate_schedule();
    app.focus_area = FocusArea::Project(ProjectField::StartDate);
    key(&mut app, KeyCode::Enter);
    let highlighted = |app: &App| app.date_picker.unwrap().highlighted;
    assert_eq!(highlighted(&app), leap_day);

    key(&mut app, KeyCode::Char('h'));
    assert_eq!(highlighted(&app), NaiveDate::from_ymd_opt(2024, 2, 28).unwrap());
    key(&mut app, KeyCode::Right);
    assert_eq!(highlighted(&app), leap_day);
    key(&mut app, KeyCode::Char('k'));
    assert_eq!(highlighted(&app), NaiveDate::from_ymd_opt(2024, 2, 22).unwrap());
    key(&mut app, KeyCode::Down);
    assert_eq!(highlighted(&app), leap_day);
    key(&mut app, KeyCode::Up);
    assert_eq!(highlighted(&app), NaiveDate::from_ymd_opt(2024, 2, 22).unwrap());
    key(&mut app, KeyCode::Char('j'));
    assert_eq!(highlighted(&app), leap_day);

    key(&mut app, KeyCode::Char('J'));
    assert_eq!(highlighted(&app), NaiveDate::from_ymd_opt(2025, 2, 28).unwrap());
    key(&mut app, KeyCode::Char('K'));
    assert_eq!(highlighted(&app), NaiveDate::from_ymd_opt(2024, 2, 28).unwrap());

    app.date_picker.as_mut().unwrap().highlighted = NaiveDate::from_ymd_opt(2024, 12, 31).unwrap();
    key(&mut app, KeyCode::Char('L'));
    assert_eq!(highlighted(&app), NaiveDate::from_ymd_opt(2025, 1, 31).unwrap());
    key(&mut app, KeyCode::Char('H'));
    assert_eq!(highlighted(&app), NaiveDate::from_ymd_opt(2024, 12, 31).unwrap());
    key(&mut app, KeyCode::Char('l'));
    assert_eq!(highlighted(&app), NaiveDate::from_ymd_opt(2025, 1, 1).unwrap());
    key(&mut app, KeyCode::Char('H'));
    assert_eq!(highlighted(&app), NaiveDate::from_ymd_opt(2024, 12, 1).unwrap());

    key(&mut app, KeyCode::Char('t'));
    assert_eq!(highlighted(&app), Local::now().date_naive());
}

#[test]
fn date_picker_grid_respects_week_start() {
    let saturday = NaiveDate::from_ymd_opt(2026, 10, 17).unwrap();
    for (week_start, expected_first, expected_header) in [
        (WeekStart::Monday, Weekday::Mon, " Mo Tu We Th Fr Sa Su"),
        (WeekStart::Sunday, Weekday::Sun, " Su Mo Tu We Th Fr Sa"),
        (WeekStart::Saturday, Weekday::Sat, " Sa Su Mo Tu We Th Fr"),
    ] {
        let grid = date_picker_grid(saturday, week_start);
        assert_eq!(grid.len(), 7);
        assert!(grid.iter().all(|week| week.len() == 7));
        assert_eq!(grid[0][0].weekday(), expected_first);
        assert_eq!(grid[1][0], add_days(grid[0][0], 7).unwrap());
        assert_eq!(grid[6][6], add_days(grid[0][0], 48).unwrap());
        let centered_column = (saturday.weekday().num_days_from_monday() as i64 + 7 - week_start.monday_offset()) % 7;
        assert_eq!(grid[3][centered_column as usize], saturday);
        let header: String = week_start.weekday_headers().iter().map(|h| format!(" {}", h)).collect();
        assert_eq!(header, expected_header);
    }
    let grid = date_picker_grid(saturday, WeekStart::Monday);
    assert_eq!(grid[0][0], NaiveDate::from_ymd_opt(2026, 9, 21).unwrap());
    assert_eq!(grid[3][5], saturday);
    assert_eq!(grid[3][6], NaiveDate::from_ymd_opt(2026, 10, 18).unwrap());
}

#[test]
fn table_marks_pinned_constraints_and_parent_pins_are_kept() {
    let mut app = app(vec![
        task(1, None, &[], 2),
        task(2, Some(1), &[], 3),
        task(3, Some(1), &[2], 1),
    ]);
    {
        let tasks = &mut app.get_current_project_mut().tasks;
        tasks[0].start_date_constraint = Some(date());
        tasks[1].start_date_constraint = Some(date());
    }
    app.recalculate_schedule();
    let parent = &app.get_current_project().tasks[0];
    assert_eq!(parent.start_date_constraint, Some(date()));
    assert_eq!(parent.start_date, Some(date()));

    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(160, 30)).unwrap();
    terminal.draw(|frame| ui(frame, &mut app)).unwrap();
    let rendered: String = terminal.backend().buffer().content().iter().map(|cell| cell.symbol()).collect();
    assert!(rendered.contains("10/17/2026*"), "pinned parent and child starts should be marked");
    assert!(rendered.contains("10/20/2026"), "dependency-derived child start should render");
    assert!(!rendered.contains("10/20/2026*"), "calculated start must not be marked");
    assert!(rendered.contains("3*"), "leaf duration pin should be marked");
    assert!(rendered.contains("1*"), "dependency-driven leaf duration pin should be marked");
    assert!(!rendered.contains("4*"), "parent duration is derived when not pinned");
}

#[test]
fn parent_fields_are_editable_constraints() {
    let mut app = app(vec![task(1, None, &[], 2), task(2, Some(1), &[], 3)]);
    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(0));

    app.selected_task_field = TaskField::EndDate;
    key(&mut app, KeyCode::Enter);
    assert!(app.date_picker.is_some());
    key(&mut app, KeyCode::Char('i'));
    app.input_buffer = "10/25/2026".into();
    key(&mut app, KeyCode::Enter);
    let parent = &app.get_current_project().tasks[0];
    assert_eq!(parent.end_date_constraint, Some(NaiveDate::from_ymd_opt(2026, 10, 25).unwrap()));
    assert_eq!(parent.end_date, Some(NaiveDate::from_ymd_opt(2026, 10, 25).unwrap()));
    assert_eq!(app.get_current_project().tasks[1].start_date, NaiveDate::from_ymd_opt(2026, 10, 23));

    app.selected_task_field = TaskField::Name;
    key(&mut app, KeyCode::Char('o'));
    assert!(app.task_modal_open);
    app.task_modal_field = TaskField::Duration;
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.input_mode, InputMode::Editing);
    assert_eq!(app.input_buffer, "");
    key(&mut app, KeyCode::Esc);
}

#[test]
fn parent_start_constraint_moves_flexible_children_and_rejects_conflicts() {
    let oct17 = date();
    let oct20 = NaiveDate::from_ymd_opt(2026, 10, 20).unwrap();
    let oct29 = NaiveDate::from_ymd_opt(2026, 10, 29).unwrap();
    let oct30 = NaiveDate::from_ymd_opt(2026, 10, 30).unwrap();
    let mut app = app(vec![
        task(1, None, &[], 1),
        task(2, Some(1), &[], 2),
        task(3, Some(1), &[], 1),
    ]);
    assert_eq!(app.get_current_project().tasks[0].start_date, Some(oct17));
    assert_eq!(app.get_current_project().tasks[0].end_date, Some(NaiveDate::from_ymd_opt(2026, 10, 18).unwrap()));

    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(0));
    app.selected_task_field = TaskField::StartDate;
    key(&mut app, KeyCode::Enter);
    let picker = app.date_picker.expect("parent start should open the date picker");
    assert_eq!(picker.highlighted, oct17);
    key(&mut app, KeyCode::Char('i'));
    assert_eq!(app.input_mode, InputMode::Editing);
    app.input_buffer = "10/29/2026".into();
    key(&mut app, KeyCode::Enter);
    assert!(app.date_picker.is_none());

    let tasks = &app.get_current_project().tasks;
    assert_eq!(tasks[0].start_date_constraint, Some(oct29));
    assert_eq!(tasks[0].start_date, Some(oct29));
    assert_eq!(tasks[0].end_date, Some(oct30));
    assert_eq!(tasks[1].start_date, Some(oct29));
    assert_eq!(tasks[2].start_date, Some(oct29));
    assert_eq!(app.history.len(), 1);
    assert!(app.is_dirty);

    key(&mut app, KeyCode::Char('u'));
    assert_eq!(app.get_current_project().tasks[0].start_date_constraint, None);
    assert_eq!(app.get_current_project().tasks[0].start_date, Some(oct17));

    app.get_current_project_mut().tasks[1].start_date_constraint = Some(oct20);
    app.recalculate_schedule();
    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(0));
    app.selected_task_field = TaskField::StartDate;
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Char('i'));
    app.input_buffer = "10/29/2026".into();
    key(&mut app, KeyCode::Enter);
    assert!(app.date_picker.is_some());
    assert!(error_message(&app).contains("Constraint rejected"));
    let parent = &app.get_current_project().tasks[0];
    assert_eq!(parent.start_date_constraint, None);
    assert_eq!(parent.start_date, Some(oct17));
    assert_eq!(app.history.len(), 0);
    assert_eq!(app.input_mode, InputMode::Editing);
    key(&mut app, KeyCode::Esc);
    assert!(app.error_modal.is_none());
    assert!(app.date_picker.is_some());
    assert_eq!(app.input_mode, InputMode::Editing);
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.input_mode, InputMode::Normal);
    assert!(app.date_picker.is_some());
    key(&mut app, KeyCode::Esc);
    assert!(app.date_picker.is_none());
}

#[test]
fn clearing_parent_start_constraint_removes_pin() {
    let moved = NaiveDate::from_ymd_opt(2026, 10, 22).unwrap();
    let mut app = app(vec![task(1, None, &[], 2), task(2, Some(1), &[], 3)]);
    app.get_current_project_mut().tasks[0].start_date_constraint = Some(moved);
    app.recalculate_schedule();
    assert_eq!(app.get_current_project().tasks[0].start_date, Some(moved));
    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(0));
    app.selected_task_field = TaskField::StartDate;
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Backspace);
    assert!(app.date_picker.is_none());
    assert_eq!(app.get_current_project().tasks[0].start_date_constraint, None);
    assert_eq!(app.get_current_project().tasks[0].start_date, Some(date()));
    assert_eq!(app.history.len(), 1);
    assert!(app.is_dirty);
}

#[test]
fn legacy_projects_migrate_to_constraints_and_drop_parent_derived_fields() {
    let file = TestData::new();
    let legacy = r#"{"projects":[{"project_name":"P","project_start_date":"2026-10-17","project_end_date":null,"day_offset":0,"tasks":[{"id":1,"name":"Parent","assigned_to":"T","duration":1,"progress":0,"dependencies":[],"manual_start_date":"2026-10-17","parent_id":null,"link":null,"comment":""},{"id":2,"name":"Child","assigned_to":"T","duration":3,"progress":0,"dependencies":[3],"manual_start_date":"2026-10-20","parent_id":1,"link":null,"comment":""},{"id":3,"name":"Root","assigned_to":"T","duration":2,"progress":0,"dependencies":[],"manual_start_date":null,"parent_id":null,"link":null,"comment":""}],"archived":false}],"active_project_index":0,"todo_list":[]}"#;
    fs::write(file.path(), legacy).unwrap();
    file.prepare_config();
    let mut loaded = file.from_path().unwrap();
    let tasks = &loaded.get_current_project().tasks;
    let parent = tasks.iter().find(|t| t.name == "Parent").unwrap();
    let child = tasks.iter().find(|t| t.name == "Child").unwrap();
    let root = tasks.iter().find(|t| t.name == "Root").unwrap();
    assert_eq!(parent.start_date_constraint, None, "legacy parent manual start is dropped");
    assert_eq!(parent.duration_constraint, None, "legacy parent duration is dropped");
    assert_eq!(parent.start_date, Some(NaiveDate::from_ymd_opt(2026, 10, 20).unwrap()));
    assert_eq!(child.child_of_constraint, Some(parent.id));
    assert_eq!(child.duration_constraint, Duration::try_days(3));
    assert_eq!(child.start_date_constraint, Some(NaiveDate::from_ymd_opt(2026, 10, 20).unwrap()));
    assert_eq!(child.depend_on_constraints, BTreeSet::from([root.id]));
    assert_eq!(root.duration_constraint, Duration::try_days(2));
    assert_eq!(child.start_date, NaiveDate::from_ymd_opt(2026, 10, 20));

    loaded.save_all_projects().unwrap();
    let saved_text = fs::read_to_string(file.path()).unwrap();
    assert!(saved_text.contains("start_date_constraint"));
    assert!(saved_text.contains("depend_on_constraints"));
    assert!(!saved_text.contains("manual_start_date"));
    let saved: AllProjectsData = serde_json::from_str(&saved_text).unwrap();
    let saved_parent = saved.projects[0].tasks.iter().find(|t| t.name == "Parent").unwrap();
    assert_eq!(saved_parent.start_date_constraint, None);
    assert_eq!(saved_parent.duration_constraint, None);
}

#[test]
fn date_picker_initial_highlight_matches_each_date_field() {
    let mut app = app(vec![task(1, None, &[], 3), task(2, None, &[], 2)]);
    let project_start = NaiveDate::from_ymd_opt(2026, 10, 17).unwrap();
    let project_end = NaiveDate::from_ymd_opt(2026, 11, 5).unwrap();
    let manual_start = NaiveDate::from_ymd_opt(2026, 10, 20).unwrap();
    {
        let project = app.get_current_project_mut();
        project.project_start_date = project_start;
        project.project_end_date = Some(project_end);
        project.tasks[0].start_date_constraint = Some(manual_start);
    }
    app.recalculate_schedule();
    app.table_state.select(Some(0));

    assert_eq!(initial_date_picker_date(&app, DatePickerTarget::Project(ProjectField::StartDate)), project_start);
    assert_eq!(initial_date_picker_date(&app, DatePickerTarget::Project(ProjectField::EndDate)), project_end);
    assert_eq!(initial_date_picker_date(&app, DatePickerTarget::Task(TaskField::StartDate)), manual_start);
    assert_eq!(
        initial_date_picker_date(&app, DatePickerTarget::Task(TaskField::EndDate)),
        app.get_current_project().tasks[0].end_date.unwrap()
    );

    app.get_current_project_mut().project_end_date = None;
    app.table_state.select(Some(1));
    assert_eq!(initial_date_picker_date(&app, DatePickerTarget::Project(ProjectField::EndDate)), project_start);
    assert_eq!(initial_date_picker_date(&app, DatePickerTarget::Task(TaskField::StartDate)), project_start);
    assert_eq!(
        initial_date_picker_date(&app, DatePickerTarget::Task(TaskField::EndDate)),
        app.get_current_project().tasks[1].end_date.unwrap()
    );
}

#[test]
fn date_picker_commit_cancel_unchanged_and_undo() {
    let mut app = app(vec![task(1, None, &[], 3)]);
    app.focus_area = FocusArea::Project(ProjectField::StartDate);
    let original = app.get_current_project().project_start_date;

    key(&mut app, KeyCode::Enter);
    assert!(app.date_picker.is_some());
    assert_eq!(app.input_mode, InputMode::Normal);
    key(&mut app, KeyCode::Char('l'));
    key(&mut app, KeyCode::Enter);
    assert!(app.date_picker.is_none());
    assert_eq!(app.input_mode, InputMode::Normal);
    let moved = add_days(original, 1).unwrap();
    assert_eq!(app.get_current_project().project_start_date, moved);
    assert_eq!(app.get_current_project().tasks[0].start_date, Some(moved));
    assert_eq!(app.history.len(), 1);
    assert!(app.is_dirty);

    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Enter);
    assert!(app.date_picker.is_none());
    assert_eq!(app.get_current_project().project_start_date, moved);
    assert_eq!(app.history.len(), 1);

    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Char('l'));
    key(&mut app, KeyCode::Esc);
    assert!(app.date_picker.is_none());
    assert_eq!(app.get_current_project().project_start_date, moved);
    assert_eq!(app.history.len(), 1);

    key(&mut app, KeyCode::Char('u'));
    assert_eq!(app.get_current_project().project_start_date, original);
    assert_eq!(app.get_current_project().tasks[0].start_date, Some(original));
}

#[test]
fn date_picker_validation_failures_stay_open_without_mutating() {
    {
        let mut app = app(vec![task(1, None, &[], 3)]);
        app.focus_area = FocusArea::Tasks;
        app.table_state.select(Some(0));
        app.selected_task_field = TaskField::EndDate;
        key(&mut app, KeyCode::Enter);
        assert!(app.date_picker.is_some());
        for _ in 0..5 {
            key(&mut app, KeyCode::Char('h'));
        }
        key(&mut app, KeyCode::Enter);
        assert!(app.date_picker.is_some());
        assert_eq!(app.input_mode, InputMode::Normal);
        assert_eq!(app.get_current_project().tasks[0].duration(), 3);
        assert_eq!(app.history.len(), 0);
        assert!(!app.is_dirty);
        assert_eq!(
            error_message(&app),
            "Constraint rejected: constraints are unsatisfiable (conflicting constraint: end date constraint (2026-10-14) on task 1 'Task1', before the project start date 2026-10-17)."
        );
        key(&mut app, KeyCode::Esc);
        assert!(app.error_modal.is_none());
        assert!(app.date_picker.is_some());
        key(&mut app, KeyCode::Esc);
        assert!(app.date_picker.is_none());
    }

    let mut blocked = app(vec![task(1, None, &[], 2), task(2, None, &[1], 1)]);
    blocked.focus_area = FocusArea::Tasks;
    blocked.table_state.select(Some(1));
    blocked.selected_task_field = TaskField::StartDate;
    key(&mut blocked, KeyCode::Enter);
    assert!(blocked.date_picker.is_some());
    key(&mut blocked, KeyCode::Char('i'));
    blocked.input_buffer = "10/17/2026".into();
    key(&mut blocked, KeyCode::Enter);
    assert!(blocked.date_picker.is_some());
    assert!(error_message(&blocked).contains("Constraint rejected"));
    assert_eq!(blocked.get_current_project().tasks[1].start_date_constraint, None);
    assert_eq!(blocked.history.len(), 0);
    assert_eq!(blocked.input_mode, InputMode::Editing);
    key(&mut blocked, KeyCode::Esc);
    assert!(blocked.error_modal.is_none());
    assert!(blocked.date_picker.is_some());
    assert_eq!(blocked.input_mode, InputMode::Editing);
    key(&mut blocked, KeyCode::Esc);
    assert_eq!(blocked.input_mode, InputMode::Normal);
    key(&mut blocked, KeyCode::Esc);
    assert!(blocked.date_picker.is_none());
}

#[test]
fn date_picker_clear_commits_only_where_empty_is_valid() {
    let mut app = app(vec![task(1, None, &[], 3)]);
    app.get_current_project_mut().tasks[0].start_date_constraint = Some(date());
    app.recalculate_schedule();
    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(0));
    app.selected_task_field = TaskField::StartDate;
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Backspace);
    assert!(app.date_picker.is_none());
    assert_eq!(app.get_current_project().tasks[0].start_date_constraint, None);
    assert_eq!(app.history.len(), 1);
    assert!(app.is_dirty);

    app.get_current_project_mut().project_end_date = Some(date());
    app.focus_area = FocusArea::Project(ProjectField::EndDate);
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Delete);
    assert!(app.date_picker.is_none());
    assert_eq!(app.get_current_project().project_end_date, None);
    assert_eq!(app.history.len(), 2);

    app.focus_area = FocusArea::Project(ProjectField::StartDate);
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Backspace);
    assert!(app.date_picker.is_some());
    assert!(error_message(&app).contains("Invalid date"));
    assert_eq!(app.get_current_project().project_start_date, date());
    assert_eq!(app.history.len(), 2);
    key(&mut app, KeyCode::Esc);
    assert!(app.error_modal.is_none());
    assert!(app.date_picker.is_some());
    key(&mut app, KeyCode::Esc);
    assert!(app.date_picker.is_none());

    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(0));
    app.selected_task_field = TaskField::EndDate;
    app.get_current_project_mut().tasks[0].end_date_constraint = Some(NaiveDate::from_ymd_opt(2026, 10, 20).unwrap());
    app.recalculate_schedule();
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Backspace);
    assert!(app.date_picker.is_none());
    assert_eq!(app.get_current_project().tasks[0].end_date_constraint, None);
    assert_eq!(app.get_current_project().tasks[0].duration(), 3);
    assert_eq!(app.history.len(), 3);
}

#[test]
fn date_picker_text_mode_backs_out_and_commits_through_validation() {
    let mut app = app(vec![task(1, None, &[], 3)]);
    app.focus_area = FocusArea::Project(ProjectField::StartDate);
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Char('i'));
    assert_eq!(app.input_mode, InputMode::Editing);
    assert_eq!(app.input_buffer, format_date_input(date(), DEFAULT_DATE_FORMAT));
    app.input_buffer = "12/31/2027".into();
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.input_mode, InputMode::Normal);
    assert!(app.date_picker.is_some());
    assert_eq!(app.get_current_project().project_start_date, date());
    assert!(app.input_buffer.is_empty());

    key(&mut app, KeyCode::Tab);
    assert_eq!(app.input_mode, InputMode::Editing);
    app.input_buffer = "bogus".into();
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.input_mode, InputMode::Editing);
    assert!(app.date_picker.is_some());
    assert!(error_message(&app).contains("Invalid date"));
    assert_eq!(app.get_current_project().project_start_date, date());
    key(&mut app, KeyCode::Esc);
    assert!(app.error_modal.is_none());
    assert_eq!(app.input_mode, InputMode::Editing);
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.input_mode, InputMode::Normal);
    key(&mut app, KeyCode::Char('i'));
    app.input_buffer = "TODAY".into();
    key(&mut app, KeyCode::Enter);
    assert!(app.date_picker.is_none());
    assert_eq!(app.input_mode, InputMode::Normal);
    assert_eq!(app.get_current_project().project_start_date, Local::now().date_naive());
    assert_eq!(app.history.len(), 1);

    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Char('i'));
    assert_eq!(app.input_mode, InputMode::Editing);
    key(&mut app, KeyCode::Char('i'));
    assert_eq!(app.input_mode, InputMode::Normal);
    assert!(app.date_picker.is_some());
    key(&mut app, KeyCode::Esc);
    assert!(app.date_picker.is_none());
}

#[test]
fn date_picker_inside_task_modal_returns_to_the_modal_field() {
    let mut app = app(vec![task(1, None, &[], 3)]);
    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(0));
    app.selected_task_field = TaskField::Name;
    key(&mut app, KeyCode::Char('o'));
    key(&mut app, KeyCode::Char('j'));
    key(&mut app, KeyCode::Char('j'));
    assert_eq!(app.task_modal_field, TaskField::StartDate);

    key(&mut app, KeyCode::Enter);
    assert!(app.date_picker.is_some());
    assert!(app.task_modal_open);
    key(&mut app, KeyCode::Char('l'));
    key(&mut app, KeyCode::Enter);
    assert!(app.date_picker.is_none());
    assert!(app.task_modal_open);
    assert_eq!(app.input_mode, InputMode::Normal);
    assert_eq!(app.task_modal_field, TaskField::StartDate);
    let picked = add_days(date(), 1).unwrap();
    assert_eq!(app.get_current_project().tasks[0].start_date_constraint, Some(picked));
    assert_eq!(app.history.len(), 1);

    key(&mut app, KeyCode::Enter);
    assert!(app.date_picker.is_some());
    key(&mut app, KeyCode::Char('l'));
    key(&mut app, KeyCode::Esc);
    assert!(app.date_picker.is_none());
    assert!(app.task_modal_open);
    assert_eq!(app.task_modal_field, TaskField::StartDate);
    assert_eq!(app.get_current_project().tasks[0].start_date_constraint, Some(picked));
    assert_eq!(app.history.len(), 1);
}

#[test]
fn date_picker_renders_grid_selection_and_text_mode_in_both_themes() {
    for theme in [Theme::Dark, Theme::Light] {
        let mut app = app(vec![task(1, None, &[], 3)]);
        app.config.theme = theme;
        app.focus_area = FocusArea::Project(ProjectField::StartDate);
        key(&mut app, KeyCode::Enter);
        assert!(app.date_picker.is_some());
        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(120, 30)).unwrap();
        terminal.draw(|frame| ui(frame, &mut app)).unwrap();
        let rendered: String = terminal.backend().buffer().content().iter().map(|cell| cell.symbol()).collect();
        assert!(rendered.contains("Date Picker"));
        assert!(rendered.contains("October 2026"));
        assert!(rendered.contains("Mo Tu We Th Fr Sa Su"));
        assert!(rendered.contains("Selected: 10/17/2026"));
        assert!(!rendered.contains("hjkl: day"));

        key(&mut app, KeyCode::Char('i'));
        app.input_buffer = "10/20/2026".into();
        terminal.draw(|frame| ui(frame, &mut app)).unwrap();
        let rendered: String = terminal.backend().buffer().content().iter().map(|cell| cell.symbol()).collect();
        assert!(rendered.contains("Value: 10/20/2026_"));
    }
}

#[test]
fn today_refreshes_from_local_time_on_event_dispatch() {
    let mut app = app(vec![]);
    app.today = date();
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.today, Local::now().date_naive());
}

#[test]
fn project_floor_edit_is_validated_atomically() {
    let mut app = app(vec![task(1, None, &[], 1)]);
    let original = app.get_current_project().project_start_date;
    app.get_current_project_mut().tasks[0].start_date_constraint = Some(date());
    app.recalculate_schedule();
    app.focus_area = FocusArea::Project(ProjectField::StartDate);
    app.input_buffer = "10/18/2026".into();
    assert_eq!(save_buffer_to_task(&mut app), FieldSaveResult::Invalid);
    assert_eq!(app.get_current_project().project_start_date, original);
    assert_eq!(app.get_current_project().tasks[0].start_date, Some(date()));
    assert!(error_message(&app).contains("Constraint rejected"));
    app.error_modal = None;

    app.get_current_project_mut().tasks[0].start_date_constraint = None;
    app.recalculate_schedule();
    app.input_buffer = "10/18/2026".into();
    assert_eq!(save_buffer_to_task(&mut app), FieldSaveResult::Changed);
    assert_eq!(app.get_current_project().project_start_date, NaiveDate::from_ymd_opt(2026, 10, 18).unwrap());
    assert_eq!(app.get_current_project().tasks[0].start_date, NaiveDate::from_ymd_opt(2026, 10, 18));
}

#[test]
fn dependency_edit_rejects_infeasible_pin_without_mutation() {
    let mut app = app(vec![task(1, None, &[], 2), task(2, None, &[], 1)]);
    app.get_current_project_mut().tasks[1].start_date_constraint = Some(date());
    app.recalculate_schedule();
    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(1));
    app.selected_task_field = TaskField::Dependencies;
    app.input_buffer = "1".into();
    assert_eq!(save_buffer_to_task(&mut app), FieldSaveResult::Invalid);
    let task = &app.get_current_project().tasks[1];
    assert!(task.depend_on_constraints.is_empty());
    assert_eq!(task.start_date_constraint, Some(date()));
    assert!(error_message(&app).contains("Constraint rejected"));
}

#[test]
fn error_modal_opens_for_hard_failures_not_prompts_or_noops() {
    let mut single = app(vec![]);
    let mut app = app(vec![task(1, None, &[], 3)]);
    app.status_message = "Status text".into();
    app.focus_area = FocusArea::Project(ProjectField::StartDate);
    app.input_mode = InputMode::Editing;
    app.input_buffer = "not-a-date".into();
    key(&mut app, KeyCode::Enter);
    assert!(error_message(&app).contains("Invalid date"));
    assert_eq!(app.status_message, "Status text");

    key(&mut app, KeyCode::Char('q'));
    assert!(app.error_modal.is_none());
    assert!(!app.should_quit);
    assert_eq!(app.input_mode, InputMode::Editing);
    assert_eq!(app.input_buffer, "not-a-date");
    app.input_mode = InputMode::Normal;

    app.status_message = "Status text".into();
    key(&mut app, KeyCode::Char('u'));
    assert!(app.error_modal.is_none());
    assert_eq!(app.status_message, "Nothing to undo.");

    ctrl(&mut app, 'f');
    assert!(app.error_modal.is_none());
    assert_eq!(app.status_message, "Todo list is empty!");

    app.status_message = "Status text".into();
    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(0));
    app.selected_task_field = TaskField::Dependencies;
    app.input_buffer = "bogus".into();
    save_buffer_to_task(&mut app);
    assert!(app.error_modal.is_none());
    assert!(app.status_message.contains("Unknown dependency ID(s) ignored: bogus"));

    ctrl(&mut single, 'd');
    assert_eq!(single.all_projects.projects.len(), 1);
    assert!(single.error_modal.is_none());
    assert!(single.status_message.contains("Delete project"));
    ctrl(&mut single, 'd');
    assert_eq!(single.all_projects.projects.len(), 1);
    assert_eq!(error_message(&single), "Cannot delete the only project.");
    assert!(single.status_message.contains("Delete project"));
}

#[test]
fn error_modal_key_handling_restores_underlying_state_and_help_overlay() {
    let mut app = app(vec![task(1, None, &[], 3)]);
    app.status_message = "Status text".into();
    app.show_error("Boom");
    assert_eq!(app.status_message, "Status text");

    for ignored in [KeyCode::Enter, KeyCode::Char('x'), KeyCode::Char('a')] {
        key(&mut app, ignored);
        assert!(app.error_modal.is_some());
        assert!(!app.should_quit);
    }

    key(&mut app, KeyCode::Char('?'));
    assert!(app.help_open);
    assert!(app.error_modal.is_some());
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(120, 30)).unwrap();
    terminal.draw(|frame| ui(frame, &mut app)).unwrap();
    let buffer = terminal.backend().buffer();
    assert!(find_text_in_buffer(buffer, "NAVIGATION").is_some());
    assert!(find_text_in_buffer(buffer, "Boom").is_none());

    key(&mut app, KeyCode::Esc);
    assert!(!app.help_open);
    assert!(app.error_modal.is_some());
    terminal.draw(|frame| ui(frame, &mut app)).unwrap();
    let rendered: String = terminal.backend().buffer().content().iter().map(|cell| cell.symbol()).collect();
    assert!(rendered.contains("Boom"));
    assert!(rendered.contains("Esc/q: Close"));

    key(&mut app, KeyCode::Char('q'));
    assert!(app.error_modal.is_none());
    assert!(!app.should_quit);

    app.input_mode = InputMode::Editing;
    app.input_buffer = "kept".into();
    app.show_error("Edit failed");
    key(&mut app, KeyCode::Char('?'));
    assert!(!app.help_open);
    assert!(app.error_modal.is_some());
    assert_eq!(app.input_buffer, "kept");
    key(&mut app, KeyCode::Enter);
    assert!(app.error_modal.is_some());
    assert_eq!(app.input_buffer, "kept");
    key(&mut app, KeyCode::Esc);
    assert!(app.error_modal.is_none());
    assert_eq!(app.input_mode, InputMode::Editing);
    assert_eq!(app.input_buffer, "kept");
}

#[test]
fn error_modal_scrolls_wrapped_messages_and_uses_theme_error_accent() {
    let message = (1..=40).map(|line| format!("line {line:02}")).collect::<Vec<_>>().join("\n");
    let mut app = app(vec![task(1, None, &[], 3)]);
    app.show_error(message);
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(100, 24)).unwrap();
    terminal.draw(|frame| ui(frame, &mut app)).unwrap();
    let buffer = terminal.backend().buffer();
    assert!(find_text_in_buffer(buffer, "Error").is_some());
    assert!(find_text_in_buffer(buffer, "line 01").is_some());
    assert!(find_text_in_buffer(buffer, "line 40").is_none());
    assert!(find_text_in_buffer(buffer, "PgUp/PgDn").is_some());
    assert!(find_text_in_buffer(buffer, "Esc/q: Close").is_some());

    key(&mut app, KeyCode::Char('j'));
    assert_eq!(app.error_modal.as_ref().unwrap().scroll, 1);
    key(&mut app, KeyCode::PageDown);
    assert_eq!(app.error_modal.as_ref().unwrap().scroll, 11);
    key(&mut app, KeyCode::PageUp);
    assert_eq!(app.error_modal.as_ref().unwrap().scroll, 1);
    key(&mut app, KeyCode::Char('k'));
    assert_eq!(app.error_modal.as_ref().unwrap().scroll, 0);
    key(&mut app, KeyCode::Char('G'));
    assert_eq!(app.error_modal.as_ref().unwrap().scroll, u16::MAX);
    terminal.draw(|frame| ui(frame, &mut app)).unwrap();
    let scroll = app.error_modal.as_ref().unwrap().scroll;
    assert!(scroll > 0 && scroll < u16::MAX);
    let buffer = terminal.backend().buffer();
    assert!(find_text_in_buffer(buffer, "line 40").is_some());
    assert!(find_text_in_buffer(buffer, "line 01").is_none());
    assert!(find_text_in_buffer(buffer, "Esc/q: Close").is_some());
    key(&mut app, KeyCode::Char('g'));
    assert_eq!(app.error_modal.as_ref().unwrap().scroll, 0);
    key(&mut app, KeyCode::End);
    terminal.draw(|frame| ui(frame, &mut app)).unwrap();
    assert_eq!(app.error_modal.as_ref().unwrap().scroll, scroll);
    key(&mut app, KeyCode::Home);
    terminal.draw(|frame| ui(frame, &mut app)).unwrap();
    assert_eq!(app.error_modal.as_ref().unwrap().scroll, 0);

    for theme in [Theme::Dark, Theme::Light] {
        app.error_modal = None;
        app.config.theme = theme;
        app.show_error("Network failed.");
        terminal.draw(|frame| ui(frame, &mut app)).unwrap();
        let buffer = terminal.backend().buffer();
        assert!(find_text_in_buffer(buffer, "Network failed.").is_some());
        assert!(find_text_in_buffer(buffer, "Esc/q: Close").is_some());
        let palette = Palette::for_theme(theme);
        assert_eq!(buffer.cell(ratatui::layout::Position::new(20, 10)).unwrap().fg, palette.error_accent);
        assert_eq!(buffer.cell(ratatui::layout::Position::new(20, 10)).unwrap().symbol(), "┌");
    }
}

#[test]
fn error_modal_shows_rejection_while_status_bar_keeps_dependency_warning() {
    let mut app = app(vec![task(1, None, &[], 2), task(2, None, &[], 1)]);
    app.get_current_project_mut().tasks[1].start_date_constraint = Some(date());
    app.recalculate_schedule();
    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(1));
    app.selected_task_field = TaskField::Dependencies;
    app.input_buffer = "bogus,1".into();
    assert_eq!(save_buffer_to_task(&mut app), FieldSaveResult::Invalid);
    assert!(app.status_message.contains("Unknown dependency ID(s) ignored: bogus"));
    assert!(error_message(&app).contains("Constraint rejected"));
}

#[test]
fn delete_key_clears_constraints_from_selected_task_cell() {
    let mut app = app(vec![task(1, None, &[], 3), task(2, None, &[1], 2)]);
    let tasks = &mut app.get_current_project_mut().tasks;
    tasks[0].start_date_constraint = Some(NaiveDate::from_ymd_opt(2026, 10, 20).unwrap());
    tasks[0].end_date_constraint = Some(NaiveDate::from_ymd_opt(2026, 10, 22).unwrap());
    app.recalculate_schedule();
    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(0));
    app.status_message = "Status text".into();

    app.selected_task_field = TaskField::StartDate;
    key(&mut app, KeyCode::Delete);
    let task = &app.get_current_project().tasks[0];
    assert_eq!(task.start_date_constraint, None);
    assert_eq!(task.end_date_constraint, Some(NaiveDate::from_ymd_opt(2026, 10, 22).unwrap()));
    assert_eq!(task.duration_constraint, Duration::try_days(3));
    assert_eq!(task.start_date, Some(NaiveDate::from_ymd_opt(2026, 10, 20).unwrap()));
    assert_eq!(app.history.len(), 1);
    assert!(app.is_dirty);
    assert_eq!(app.status_message, "Status text");
    assert!(app.error_modal.is_none());

    app.selected_task_field = TaskField::EndDate;
    key(&mut app, KeyCode::Delete);
    let task = &app.get_current_project().tasks[0];
    assert_eq!(task.end_date_constraint, None);
    assert_eq!(task.duration_constraint, Duration::try_days(3));
    assert_eq!(app.history.len(), 2);

    app.selected_task_field = TaskField::Duration;
    key(&mut app, KeyCode::Delete);
    let task = &app.get_current_project().tasks[0];
    assert_eq!(task.duration_constraint, None);
    assert_eq!(task.start_date, Some(date()));
    assert_eq!(task.end_date, Some(date()));
    assert_eq!(task.duration(), 1);
    assert_eq!(app.history.len(), 3);

    app.table_state.select(Some(1));
    app.selected_task_field = TaskField::Dependencies;
    key(&mut app, KeyCode::Delete);
    assert!(app.get_current_project().tasks[1].depend_on_constraints.is_empty());
    assert_eq!(app.history.len(), 4);

    key(&mut app, KeyCode::Char('u'));
    assert_eq!(app.get_current_project().tasks[1].depend_on_constraints, BTreeSet::from([1]));
    assert_eq!(app.history.len(), 3);
}

#[test]
fn delete_key_is_a_noop_without_constraint_and_outside_task_table() {
    let mut app = app(vec![task(1, None, &[], 2), task(2, Some(1), &[], 1)]);
    app.get_current_project_mut().tasks[1].start_date_constraint = Some(date());
    app.recalculate_schedule();
    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(1));
    app.status_message = "Status text".into();

    app.selected_task_field = TaskField::Name;
    key(&mut app, KeyCode::Delete);
    assert_eq!(app.status_message, "No constraint to clear.");
    assert_eq!(app.history.len(), 0);
    assert!(!app.is_dirty);
    assert!(app.error_modal.is_none());
    assert_eq!(app.get_current_project().tasks[1].child_of_constraint, Some(1));

    for field in [TaskField::AssignedTo, TaskField::Progress, TaskField::Comment] {
        app.selected_task_field = field;
        app.status_message = "Status text".into();
        key(&mut app, KeyCode::Delete);
        assert_eq!(app.status_message, "No constraint to clear.");
        assert_eq!(app.history.len(), 0);
    }

    app.selected_task_field = TaskField::StartDate;
    key(&mut app, KeyCode::Delete);
    assert_eq!(app.get_current_project().tasks[1].start_date_constraint, None);
    assert_eq!(app.history.len(), 1);
    key(&mut app, KeyCode::Delete);
    assert_eq!(app.status_message, "No constraint to clear.");
    assert_eq!(app.history.len(), 1);

    app.get_current_project_mut().tasks[0].start_date_constraint = Some(date());
    app.recalculate_schedule();
    app.table_state.select(Some(0));
    app.selected_task_field = TaskField::StartDate;
    app.status_message = "Status text".into();
    app.focus_area = FocusArea::Project(ProjectField::Name);
    key(&mut app, KeyCode::Delete);
    assert_eq!(app.status_message, "Status text");
    assert_eq!(app.get_current_project().tasks[0].start_date_constraint, Some(date()));
    assert_eq!(app.history.len(), 1);

    app.focus_area = FocusArea::Tasks;
    app.task_modal_open = true;
    key(&mut app, KeyCode::Delete);
    assert_eq!(app.get_current_project().tasks[0].start_date_constraint, Some(date()));
    assert_eq!(app.history.len(), 1);
    app.task_modal_open = false;

    app.input_mode = InputMode::Editing;
    app.input_buffer = "10/20/2026".into();
    key(&mut app, KeyCode::Delete);
    assert_eq!(app.input_buffer, "10/20/2026");
    assert_eq!(app.get_current_project().tasks[0].start_date_constraint, Some(date()));
    assert_eq!(app.history.len(), 1);
}

#[test]
fn delete_key_removes_pin_markers_from_task_table() {
    let mut app = app(vec![task(1, None, &[], 3), task(2, None, &[1], 2)]);
    let task = &mut app.get_current_project_mut().tasks[1];
    task.start_date_constraint = Some(NaiveDate::from_ymd_opt(2026, 10, 20).unwrap());
    task.end_date_constraint = Some(NaiveDate::from_ymd_opt(2026, 10, 21).unwrap());
    app.recalculate_schedule();
    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(1));
    let render = |app: &mut App| {
        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(160, 30)).unwrap();
        terminal.draw(|frame| ui(frame, app)).unwrap();
        terminal.backend().buffer().content().iter().map(|cell| cell.symbol()).collect::<String>()
    };

    let rendered = render(&mut app);
    assert!(rendered.contains("10/20/2026*"));
    assert!(rendered.contains("10/21/2026*"));
    assert!(rendered.contains("2*"));

    app.selected_task_field = TaskField::Duration;
    key(&mut app, KeyCode::Delete);
    let rendered = render(&mut app);
    assert!(rendered.contains("10/20/2026*"));
    assert!(rendered.contains("10/21/2026*"));
    assert!(!rendered.contains("2*"));

    app.selected_task_field = TaskField::EndDate;
    key(&mut app, KeyCode::Delete);
    let rendered = render(&mut app);
    assert!(rendered.contains("10/20/2026*"));
    assert!(!rendered.contains("10/21/2026*"));

    app.selected_task_field = TaskField::StartDate;
    key(&mut app, KeyCode::Delete);
    let rendered = render(&mut app);
    assert!(!rendered.contains("10/20/2026*"));
}

#[test]
fn split_widths_clamp_ratio_minimums_and_preserve_auto_fit() {
    assert_eq!(split_window_widths(100, 70, None), (70, 30));
    assert_eq!(split_window_widths(100, 90, None), (70, 30));
    assert_eq!(split_window_widths(100, 40, Some(50)), (50, 50));
    assert_eq!(split_window_widths(100, 40, Some(1)), (12, 88));
    assert_eq!(split_window_widths(100, 40, Some(99)), (88, 12));
    assert_eq!(split_window_widths(20, 40, Some(50)), (10, 10));
    assert_eq!(split_window_widths(20, 40, Some(95)), (19, 1));
    assert_eq!(split_window_widths(20, 40, Some(1)), (1, 19));
    assert_eq!(split_window_widths(0, 40, Some(50)), (0, 0));
}

#[test]
fn tasks_window_percent_config_validates_and_round_trips_preserving_comments() {
    assert_eq!(validate_tasks_window_percent(None), Ok(None));
    assert_eq!(validate_tasks_window_percent(Some(1)), Ok(Some(1)));
    assert_eq!(validate_tasks_window_percent(Some(99)), Ok(Some(99)));
    for bad in [0, 100, -1, 1000] {
        assert!(validate_tasks_window_percent(Some(bad)).is_err(), "{bad}");
    }
    let raw: AppConfigRaw = toml_edit::de::from_str(
        "projects_file = \"/tmp/projects.json\"\ntasks_window_percent = 45\n",
    ).unwrap();
    assert_eq!(validate_tasks_window_percent(raw.tasks_window_percent), Ok(Some(45)));
    assert!(toml_edit::de::from_str::<AppConfigRaw>(
        "projects_file = \"/tmp/projects.json\"\ntasks_window_percent = \"wide\"\n",
    ).is_err());

    let file = TestData::new();
    fs::write(
        file.config_path(),
        "# keep split comment\nprojects_file = \"/tmp/projects.json\"\ntasks_window_percent = 45\n",
    ).unwrap();
    let mut config = AppConfig::default_with_projects(PathBuf::from("/tmp/projects.json"));
    config.tasks_window_percent = Some(60);
    save_config_preserving_edits(&file.config_path(), &config).unwrap();
    let saved = fs::read_to_string(file.config_path()).unwrap();
    assert!(saved.contains("# keep split comment"));
    assert!(saved.contains("tasks_window_percent = 60"));

    config.tasks_window_percent = None;
    save_config_preserving_edits(&file.config_path(), &config).unwrap();
    let saved = fs::read_to_string(file.config_path()).unwrap();
    assert!(saved.contains("# keep split comment"));
    assert!(!saved.contains("tasks_window_percent"));
}

#[test]
fn resize_keys_step_percent_update_status_and_coalesce_undo() {
    let mut app = app(vec![task(1, None, &[], 3)]);
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(160, 40)).unwrap();
    terminal.draw(|frame| ui(frame, &mut app)).unwrap();
    assert_eq!(app.workspace_width, 160);
    assert_eq!(app.config.tasks_window_percent, None);

    let ideal_left: u16 = calculate_column_widths(&app).iter().sum();
    let (auto_left, _) = split_window_widths(160, ideal_left, None);
    let auto_percent = ((auto_left as u32 * 100 + 80) / 160) as u16;
    let expected = (auto_percent as i32 + 5).clamp(1, 99) as u16;

    key(&mut app, KeyCode::Char(']'));
    assert_eq!(app.config.tasks_window_percent, Some(expected));
    assert_eq!(app.history.len(), 1);
    assert!(app.is_dirty);
    assert!(app.status_message.contains("Tasks Window"));
    assert!(app.status_message.contains("Timeline Window"));

    key(&mut app, KeyCode::Char(']'));
    let second = app.config.tasks_window_percent.unwrap();
    assert!(second > expected);
    assert_eq!(app.history.len(), 1);

    key(&mut app, KeyCode::Char('?'));
    assert!(app.help_open);
    key(&mut app, KeyCode::Char('?'));
    assert!(!app.help_open);
    key(&mut app, KeyCode::Char('['));
    assert_eq!(app.history.len(), 2);

    key(&mut app, KeyCode::Char('u'));
    assert_eq!(app.config.tasks_window_percent, Some(second));
    key(&mut app, KeyCode::Char('u'));
    assert_eq!(app.config.tasks_window_percent, None);
}

#[test]
fn resize_at_minimum_is_noop_without_history_or_dirty() {
    let mut app = app(vec![task(1, None, &[], 3)]);
    app.config.tasks_window_percent = Some(1);
    app.is_dirty = false;
    app.history.clear();
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(160, 40)).unwrap();
    terminal.draw(|frame| ui(frame, &mut app)).unwrap();

    key(&mut app, KeyCode::Char('['));
    assert_eq!(app.config.tasks_window_percent, Some(1));
    assert!(app.history.is_empty());
    assert!(!app.is_dirty);
}

#[test]
fn maximize_toggles_switch_restore_and_are_not_undoable() {
    let mut app = app(vec![task(1, None, &[], 3)]);
    app.is_dirty = false;
    app.history.clear();

    key(&mut app, KeyCode::Char('{'));
    assert_eq!(app.maximized_window, Some(WorkspaceWindow::Tasks));
    assert!(app.status_message.contains("Tasks Window maximized"));
    assert!(app.history.is_empty());
    assert!(!app.is_dirty);

    key(&mut app, KeyCode::Char(']'));
    assert_eq!(app.config.tasks_window_percent, None);
    assert_eq!(app.maximized_window, Some(WorkspaceWindow::Tasks));
    assert!(app.history.is_empty());

    key(&mut app, KeyCode::Char('}'));
    assert_eq!(app.maximized_window, Some(WorkspaceWindow::Timeline));
    assert!(app.status_message.contains("Timeline Window maximized"));

    key(&mut app, KeyCode::Char('}'));
    assert_eq!(app.maximized_window, None);
    assert_eq!(app.status_message, "Restored split view.");

    key(&mut app, KeyCode::Char('{'));
    key(&mut app, KeyCode::Char('{'));
    assert_eq!(app.maximized_window, None);
}

#[test]
fn maximized_windows_render_full_workspace_and_keep_status_bar() {
    let mut app = app(vec![task(1, None, &[], 3)]);
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(120, 24)).unwrap();
    let render = |app: &mut App, terminal: &mut Terminal<ratatui::backend::TestBackend>| {
        terminal.draw(|frame| ui(frame, app)).unwrap();
        terminal.backend().buffer().content().iter().map(|cell| cell.symbol()).collect::<String>()
    };

    let split = render(&mut app, &mut terminal);
    assert!(split.contains("Project Details & Tasks"));
    assert!(split.contains("Gantt Chart Timeline"));

    key(&mut app, KeyCode::Char('{'));
    let tasks_max = render(&mut app, &mut terminal);
    assert!(tasks_max.contains("Project Details & Tasks"));
    assert!(!tasks_max.contains("Gantt Chart Timeline"));

    key(&mut app, KeyCode::Char('}'));
    let timeline_max = render(&mut app, &mut terminal);
    assert!(!timeline_max.contains("Project Details & Tasks"));
    assert!(timeline_max.contains("Gantt Chart Timeline"));

    key(&mut app, KeyCode::Char('='));
    let reset = render(&mut app, &mut terminal);
    assert!(reset.contains("Project Details & Tasks"));
    assert!(reset.contains("Gantt Chart Timeline"));
    assert!(reset.contains("(?) Help"));
}

#[test]
fn maximized_window_suppresses_hidden_window_shortcuts() {
    let mut app = app(vec![task(1, None, &[], 3)]);
    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(0));
    app.selected_task_field = TaskField::Name;
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(160, 40)).unwrap();
    terminal.draw(|frame| ui(frame, &mut app)).unwrap();

    key(&mut app, KeyCode::Char('}'));
    assert_eq!(app.maximized_window, Some(WorkspaceWindow::Timeline));
    let task_count = app.get_current_project().tasks.len();
    for code in [
        KeyCode::Char('a'), KeyCode::Char('A'), KeyCode::Char('s'), KeyCode::Enter,
        KeyCode::Char('o'), KeyCode::Char('\\'), KeyCode::Char('l'), KeyCode::Tab,
        KeyCode::Char('g'), KeyCode::Char('G'),
    ] {
        key(&mut app, code);
        assert_eq!(app.input_mode, InputMode::Normal, "{code:?}");
        assert_eq!(app.focus_area, FocusArea::Tasks, "{code:?}");
        assert_eq!(app.selected_task_field, TaskField::Name, "{code:?}");
        assert_eq!(app.get_current_project().tasks.len(), task_count, "{code:?}");
        assert!(!app.task_modal_open, "{code:?}");
        assert!(!app.column_config_open, "{code:?}");
    }
    key(&mut app, KeyCode::Char('T'));
    assert!(app.todo_list_open);
    key(&mut app, KeyCode::Char('T'));
    assert!(!app.todo_list_open);
    let day = app.get_current_project().day_offset;
    key(&mut app, KeyCode::Char('L'));
    assert_eq!(app.get_current_project().day_offset, day + 1);

    key(&mut app, KeyCode::Char('{'));
    assert_eq!(app.maximized_window, Some(WorkspaceWindow::Tasks));
    let day = app.get_current_project().day_offset;
    for code in [KeyCode::Char('H'), KeyCode::Char('L'), KeyCode::Char('t'), KeyCode::Char('O'), KeyCode::Char('Z')] {
        key(&mut app, code);
        assert_eq!(app.get_current_project().day_offset, day, "{code:?}");
        assert_eq!(app.maximized_window, Some(WorkspaceWindow::Tasks), "{code:?}");
    }
    key(&mut app, KeyCode::Char('l'));
    assert_eq!(app.selected_task_field, TaskField::AssignedTo);
}

#[test]
fn reset_split_unmaximizes_clears_ratio_and_is_undoable() {
    let mut app = app(vec![task(1, None, &[], 3)]);
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(160, 40)).unwrap();
    terminal.draw(|frame| ui(frame, &mut app)).unwrap();
    key(&mut app, KeyCode::Char(']'));
    let ratio = app.config.tasks_window_percent.unwrap();
    assert_eq!(app.history.len(), 1);

    key(&mut app, KeyCode::Char('{'));
    assert_eq!(app.maximized_window, Some(WorkspaceWindow::Tasks));
    key(&mut app, KeyCode::Char('='));
    assert_eq!(app.maximized_window, None);
    assert_eq!(app.config.tasks_window_percent, None);
    assert_eq!(app.status_message, "Split reset to auto-fit.");
    assert_eq!(app.history.len(), 2);

    key(&mut app, KeyCode::Char('u'));
    assert_eq!(app.config.tasks_window_percent, Some(ratio));
    assert_eq!(app.maximized_window, None);

    app.config.tasks_window_percent = None;
    app.maximized_window = Some(WorkspaceWindow::Timeline);
    app.history.clear();
    app.is_dirty = false;
    key(&mut app, KeyCode::Char('='));
    assert_eq!(app.maximized_window, None);
    assert!(app.history.is_empty());
    assert!(!app.is_dirty);
}

#[test]
fn narrow_tasks_window_skips_clipped_columns_and_moves_selection_rightmost() {
    let mut app = app(vec![task(1, None, &[], 3)]);
    app.config.tasks_window_percent = Some(29);
    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(0));
    app.selected_task_field = TaskField::StartDate;
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(100, 24)).unwrap();
    terminal.draw(|frame| ui(frame, &mut app)).unwrap();
    assert_eq!(app.tasks_table_width, 27);
    assert_eq!(app.selected_task_field, TaskField::AssignedTo);

    key(&mut app, KeyCode::Char('l'));
    assert_eq!(app.selected_task_field, TaskField::Name);
    key(&mut app, KeyCode::Char('l'));
    assert_eq!(app.selected_task_field, TaskField::AssignedTo);
    key(&mut app, KeyCode::Char('l'));
    assert_eq!(app.selected_task_field, TaskField::Name);
}

#[test]
fn cursor_is_hidden_when_editing_overflows_narrow_tasks_window() {
    let mut app = app(vec![task(1, None, &[], 3)]);
    app.config.tasks_window_percent = Some(29);
    app.focus_area = FocusArea::Tasks;
    app.table_state.select(Some(0));
    app.selected_task_field = TaskField::Name;
    app.input_mode = InputMode::Editing;
    app.input_buffer = "Task1".into();
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(100, 24)).unwrap();
    terminal.draw(|frame| ui(frame, &mut app)).unwrap();
    let visible_cursor = terminal.get_cursor_position().unwrap();
    assert!(visible_cursor.x < 29);

    app.input_buffer = "A".repeat(40);
    terminal.draw(|frame| ui(frame, &mut app)).unwrap();
    assert_eq!(terminal.get_cursor_position().unwrap(), visible_cursor);
}
