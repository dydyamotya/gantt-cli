use chrono::{NaiveDate, TimeDelta};
use gantt_scheduling::{solve, ScheduleError, Task, TaskId};

fn day(offset: i64) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 1, 1).unwrap() + TimeDelta::days(offset)
}

fn tid(id: usize) -> TaskId {
    TaskId(id)
}

fn task(id: usize) -> Task {
    Task::new(tid(id))
}

fn days(n: i64) -> TimeDelta {
    TimeDelta::days(n)
}

fn start_at(mut t: Task, day_offset: i64) -> Task {
    t.start_date_constraint = Some(day(day_offset));
    t
}

fn end_at(mut t: Task, day_offset: i64) -> Task {
    t.end_date_constraint = Some(day(day_offset));
    t
}

fn duration(mut t: Task, length: i64) -> Task {
    t.duration_constraint = Some(days(length));
    t
}

fn depends_on(mut t: Task, dependency: usize) -> Task {
    t.depend_on_constraints.insert(tid(dependency));
    t
}

fn child_of(mut t: Task, parent: usize) -> Task {
    t.child_of_constraint = Some(tid(parent));
    t
}

#[test]
fn empty_project_solves() {
    let schedule = solve(&[], day(0)).unwrap();
    assert!(schedule.is_empty());
    assert_eq!(schedule.len(), 0);
}

#[test]
fn unconstrained_task_starts_on_project_floor() {
    let schedule = solve(&[task(1)], day(0)).unwrap();
    let t = schedule.get(tid(1)).unwrap();
    assert_eq!(t.start_date, day(0));
    assert_eq!(t.end_date, day(0));
    assert_eq!(t.duration(), days(1));
}

#[test]
fn start_and_duration_pins_determine_end() {
    let tasks = [start_at(duration(task(1), 3), 5)];
    let t = solve(&tasks, day(0)).unwrap().get(tid(1)).unwrap().clone();
    assert_eq!(t.start_date, day(5));
    assert_eq!(t.end_date, day(7));
    assert_eq!(t.duration(), days(3));
}

#[test]
fn end_and_duration_pins_determine_start() {
    let tasks = [duration(end_at(task(1), 10), 4)];
    let t = solve(&tasks, day(0)).unwrap().get(tid(1)).unwrap().clone();
    assert_eq!(t.start_date, day(7));
    assert_eq!(t.end_date, day(10));
    assert_eq!(t.duration(), days(4));
}

#[test]
fn start_and_end_pins_determine_duration() {
    let tasks = [end_at(start_at(task(1), 0), 9)];
    let t = solve(&tasks, day(0)).unwrap().get(tid(1)).unwrap().clone();
    assert_eq!(t.start_date, day(0));
    assert_eq!(t.end_date, day(9));
    assert_eq!(t.duration(), days(10));
}

#[test]
fn consistent_three_pins_feasible() {
    let tasks = [duration(end_at(start_at(task(1), 0), 4), 5)];
    let t = solve(&tasks, day(0)).unwrap().get(tid(1)).unwrap().clone();
    assert_eq!(t.start_date, day(0));
    assert_eq!(t.end_date, day(4));
}

#[test]
fn inconsistent_pins_are_rejected() {
    let tasks = [duration(end_at(start_at(task(1), 0), 4), 4)];
    assert_eq!(solve(&tasks, day(0)), Err(ScheduleError::Unsatisfiable));
}

#[test]
fn pin_before_project_floor_is_rejected() {
    let tasks = [start_at(task(1), -1)];
    assert_eq!(solve(&tasks, day(0)), Err(ScheduleError::Unsatisfiable));
}

#[test]
fn dependency_starts_day_after_prerequisite_end() {
    let tasks = [
        duration(start_at(task(1), 0), 3),
        duration(depends_on(task(2), 1), 1),
    ];
    let schedule = solve(&tasks, day(0)).unwrap();
    let a = schedule.get(tid(1)).unwrap();
    let b = schedule.get(tid(2)).unwrap();
    assert_eq!(a.end_date, day(2));
    assert_eq!(b.start_date, day(3));
}

#[test]
fn dependency_chain_earliest_projection() {
    let tasks = [
        duration(start_at(task(1), 0), 3),
        depends_on(task(2), 1),
        depends_on(task(3), 2),
    ];
    let schedule = solve(&tasks, day(0)).unwrap();
    assert_eq!(schedule.get(tid(2)).unwrap().start_date, day(3));
    assert_eq!(schedule.get(tid(2)).unwrap().end_date, day(3));
    assert_eq!(schedule.get(tid(3)).unwrap().start_date, day(4));
}

#[test]
fn dependency_between_unconstrained_tasks() {
    let tasks = [task(1), depends_on(task(2), 1)];
    let schedule = solve(&tasks, day(0)).unwrap();
    assert_eq!(schedule.get(tid(1)).unwrap().end_date, day(0));
    assert_eq!(schedule.get(tid(2)).unwrap().start_date, day(1));
}

#[test]
fn dependency_cycle_is_rejected() {
    let tasks = [depends_on(task(1), 2), depends_on(task(2), 1)];
    assert_eq!(solve(&tasks, day(0)), Err(ScheduleError::Cycle));
}

#[test]
fn self_dependency_is_cycle() {
    let tasks = [depends_on(task(1), 1)];
    assert_eq!(solve(&tasks, day(0)), Err(ScheduleError::Cycle));
}

#[test]
fn parent_cycle_is_rejected() {
    let tasks = [child_of(task(1), 2), child_of(task(2), 1)];
    assert_eq!(solve(&tasks, day(0)), Err(ScheduleError::Cycle));
}

#[test]
fn unknown_references_are_rejected() {
    let dependency = [depends_on(task(1), 9)];
    assert_eq!(
        solve(&dependency, day(0)),
        Err(ScheduleError::UnknownTask {
            from: tid(1),
            referenced: tid(9),
        })
    );

    let parent = [child_of(task(1), 9)];
    assert_eq!(
        solve(&parent, day(0)),
        Err(ScheduleError::UnknownTask {
            from: tid(1),
            referenced: tid(9),
        })
    );
}

#[test]
fn duplicate_task_ids_are_rejected() {
    let tasks = [task(1), task(1)];
    assert_eq!(
        solve(&tasks, day(0)),
        Err(ScheduleError::DuplicateTaskId(tid(1)))
    );
}

#[test]
fn invalid_durations_are_rejected() {
    for invalid in [
        days(0),
        days(-1),
        TimeDelta::days(1) + TimeDelta::hours(1),
    ] {
        let mut t = task(1);
        t.duration_constraint = Some(invalid);
        assert_eq!(
            solve(&[t], day(0)),
            Err(ScheduleError::InvalidDuration { task: tid(1) })
        );
    }
}

#[test]
fn parent_span_is_min_child_start_and_max_child_end() {
    let tasks = [
        child_of(duration(start_at(task(1), 0), 2), 3),
        child_of(duration(start_at(task(2), 4), 2), 3),
        task(3),
    ];
    let schedule = solve(&tasks, day(0)).unwrap();
    let p = schedule.get(tid(3)).unwrap();
    assert_eq!(p.start_date, day(0));
    assert_eq!(p.end_date, day(5));
    assert_eq!(p.duration(), days(6));
}

#[test]
fn parent_start_pin_pulls_flexible_children_into_span() {
    let tasks = [
        child_of(task(1), 3),
        child_of(task(2), 3),
        start_at(task(3), 10),
    ];
    let schedule = solve(&tasks, day(0)).unwrap();
    let p = schedule.get(tid(3)).unwrap();
    let a = schedule.get(tid(1)).unwrap();
    let b = schedule.get(tid(2)).unwrap();
    assert_eq!(p.start_date, day(10));
    assert!(a.start_date >= day(10));
    assert!(b.start_date >= day(10));
    assert!(a.start_date == day(10) || b.start_date == day(10));
    assert_eq!(p.end_date, a.end_date.max(b.end_date));
}

#[test]
fn parent_end_pin_constrains_children() {
    let tasks = [
        child_of(duration(task(1), 2), 3),
        child_of(duration(task(2), 1), 3),
        end_at(task(3), 10),
    ];
    let schedule = solve(&tasks, day(0)).unwrap();
    let p = schedule.get(tid(3)).unwrap();
    let a = schedule.get(tid(1)).unwrap();
    let b = schedule.get(tid(2)).unwrap();
    assert_eq!(p.end_date, day(10));
    assert!(a.end_date <= day(10));
    assert!(b.end_date <= day(10));
    assert_eq!(p.end_date, a.end_date.max(b.end_date));
}

#[test]
fn parent_start_pin_conflicting_with_child_pin_is_rejected() {
    let tasks = [
        child_of(start_at(task(1), 5), 2),
        start_at(task(2), 0),
    ];
    assert_eq!(solve(&tasks, day(0)), Err(ScheduleError::Unsatisfiable));
}

#[test]
fn parent_end_pin_conflicting_with_child_pin_is_rejected() {
    let tasks = [
        child_of(end_at(task(1), 10), 2),
        end_at(task(2), 5),
    ];
    assert_eq!(solve(&tasks, day(0)), Err(ScheduleError::Unsatisfiable));
}

#[test]
fn pinned_child_start_stretches_to_pinned_parent_duration() {
    let tasks = [
        child_of(start_at(task(1), 10), 2),
        duration(task(2), 14),
    ];
    let schedule = solve(&tasks, day(0)).unwrap();
    let p = schedule.get(tid(2)).unwrap();
    let c = schedule.get(tid(1)).unwrap();
    assert_eq!(p.start_date, day(10));
    assert_eq!(p.end_date, day(23));
    assert_eq!(c.start_date, day(10));
    assert_eq!(c.end_date, day(23));
}

#[test]
fn single_child_inherits_parent_duration_pin() {
    let tasks = [child_of(task(1), 2), duration(task(2), 5)];
    let schedule = solve(&tasks, day(0)).unwrap();
    let p = schedule.get(tid(2)).unwrap();
    let c = schedule.get(tid(1)).unwrap();
    assert_eq!(p.start_date, day(0));
    assert_eq!(p.end_date, day(4));
    assert_eq!(c.start_date, day(0));
    assert_eq!(c.end_date, day(4));
}

#[test]
fn dependants_wait_for_expanded_parent_span() {
    let tasks = [
        child_of(duration(start_at(task(1), 0), 5), 3),
        child_of(duration(start_at(task(2), 2), 2), 3),
        task(3),
        depends_on(task(4), 3),
    ];
    let schedule = solve(&tasks, day(0)).unwrap();
    let p = schedule.get(tid(3)).unwrap();
    assert_eq!(p.start_date, day(0));
    assert_eq!(p.end_date, day(4));
    assert_eq!(schedule.get(tid(4)).unwrap().start_date, day(5));
}

#[test]
fn parent_dependency_constrains_all_children() {
    let tasks = [
        child_of(task(1), 3),
        duration(start_at(task(2), 0), 2),
        depends_on(task(3), 2),
    ];
    let schedule = solve(&tasks, day(0)).unwrap();
    let p = schedule.get(tid(3)).unwrap();
    let c = schedule.get(tid(1)).unwrap();
    assert_eq!(p.start_date, day(2));
    assert_eq!(c.start_date, day(2));
}

#[test]
fn parent_depending_on_own_child_is_unsatisfiable_not_cycle() {
    let tasks = [
        child_of(task(1), 2),
        depends_on(task(2), 1),
    ];
    assert_eq!(solve(&tasks, day(0)), Err(ScheduleError::Unsatisfiable));
}

#[test]
fn child_depending_on_own_parent_is_cycle() {
    let tasks = [
        depends_on(child_of(task(1), 2), 2),
        task(2),
    ];
    assert_eq!(solve(&tasks, day(0)), Err(ScheduleError::Cycle));
}

#[test]
fn multi_level_hierarchy_spans_descendants() {
    let tasks = [
        child_of(duration(start_at(task(1), 0), 3), 2),
        child_of(task(2), 3),
        task(3),
    ];
    let schedule = solve(&tasks, day(0)).unwrap();
    let mid = schedule.get(tid(2)).unwrap();
    let root = schedule.get(tid(3)).unwrap();
    assert_eq!(mid.start_date, day(0));
    assert_eq!(mid.end_date, day(2));
    assert_eq!(root.start_date, day(0));
    assert_eq!(root.end_date, day(2));
}

#[test]
fn childless_parent_is_an_ordinary_leaf() {
    let tasks = [duration(start_at(task(1), 5), 2)];
    let t = solve(&tasks, day(0)).unwrap().get(tid(1)).unwrap().clone();
    assert_eq!(t.start_date, day(5));
    assert_eq!(t.end_date, day(6));
}

#[test]
fn pinned_start_and_dependency_are_checked_together() {
    let feasible = [
        duration(task(1), 2),
        start_at(depends_on(task(2), 1), 10),
    ];
    let schedule = solve(&feasible, day(0)).unwrap();
    assert_eq!(schedule.get(tid(2)).unwrap().start_date, day(10));

    let infeasible = [
        duration(task(1), 5),
        start_at(depends_on(task(2), 1), 1),
    ];
    assert_eq!(solve(&infeasible, day(0)), Err(ScheduleError::Unsatisfiable));
}

#[test]
fn solver_output_is_independent_of_input_order() {
    let tasks = [
        depends_on(duration(task(2), 2), 1),
        duration(task(1), 3),
    ];
    let schedule = solve(&tasks, day(0)).unwrap();
    assert_eq!(schedule.get(tid(1)).unwrap().start_date, day(0));
    assert_eq!(schedule.get(tid(1)).unwrap().end_date, day(2));
    assert_eq!(schedule.get(tid(2)).unwrap().start_date, day(3));
}
