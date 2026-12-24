use std::collections::{BTreeMap, BTreeSet, VecDeque};

use chrono::{NaiveDate, TimeDelta};

use crate::{Schedule, ScheduleError, ScheduledTask, Task, TaskId};

/// A difference constraint `x_to - x_from <= weight`.
///
/// Node `0` is the fixed reference variable (offset 0 from the project start
/// floor). Task starts use nodes `1..=n` and ends use nodes `n+1..=2n`.
#[derive(Clone, Copy, Debug)]
struct Edge {
    from: usize,
    to: usize,
    weight: i128,
}

/// Validate constraints and compute the earliest feasible schedule at or
/// after `project_start_date`.
///
/// `project_start_date` is a hard floor: no task may start before it. Tasks
/// with no constraints start on the floor. The returned dates are a derived
/// projection; they are not constraints.
///
/// When several child-witness choices satisfy the disjunctive parent min/max
/// rules, the lexicographically smallest schedule is returned, comparing task
/// starts and then task ends in [`TaskId`] order.
pub fn solve(tasks: &[Task], project_start_date: NaiveDate) -> Result<Schedule, ScheduleError> {
    let ordered = validate_and_order(tasks)?;
    let n = ordered.len();
    let num_vars = 1 + 2 * n;

    let index: BTreeMap<TaskId, usize> = ordered
        .iter()
        .enumerate()
        .map(|(i, task)| (task.id, i))
        .collect();

    let mut base_edges = Vec::new();

    for (i, task) in ordered.iter().enumerate() {
        let start = start_node(i);
        let end = end_node(i, n);

        // Project start floor: start >= 0.
        base_edges.push(Edge { from: start, to: 0, weight: 0 });

        if let Some(date) = task.start_date_constraint {
            let x = offset_days(project_start_date, date);
            // start <= x and start >= x.
            base_edges.push(Edge { from: 0, to: start, weight: x });
            base_edges.push(Edge { from: start, to: 0, weight: -x });
        }

        if let Some(date) = task.end_date_constraint {
            let x = offset_days(project_start_date, date);
            // end <= x and end >= x.
            base_edges.push(Edge { from: 0, to: end, weight: x });
            base_edges.push(Edge { from: end, to: 0, weight: -x });
        }

        if let Some(duration) = task.duration_constraint {
            let span = whole_days(duration).ok_or(ScheduleError::InvalidDuration {
                task: task.id,
            })? - 1;
            let span = i128::from(span);
            // end - start = span.
            base_edges.push(Edge { from: start, to: end, weight: span });
            base_edges.push(Edge { from: end, to: start, weight: -span });
        } else {
            // end >= start.
            base_edges.push(Edge { from: end, to: start, weight: 0 });
        }

        for &dependency in &task.depend_on_constraints {
            let dependency_index = index[&dependency];
            // start >= dependency.end + 1
            // <=> dependency.end - start <= -1.
            base_edges.push(Edge {
                from: start,
                to: end_node(dependency_index, n),
                weight: -1,
            });
        }
    }

    // Parent -> children, because task order is sorted by TaskId this is
    // deterministic.
    let mut children_by_parent: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (i, task) in ordered.iter().enumerate() {
        if let Some(parent) = task.child_of_constraint {
            let parent_index = index[&parent];
            children_by_parent.entry(parent_index).or_default().push(i);
        }
    }

    let parents: Vec<(usize, Vec<usize>)> = children_by_parent.into_iter().collect();

    for (parent_index, children) in &parents {
        let parent_start = start_node(*parent_index);
        let parent_end = end_node(*parent_index, n);
        for &child_index in children {
            let child_start = start_node(child_index);
            let child_end = end_node(child_index, n);
            // parent.start <= child.start.
            base_edges.push(Edge { from: child_start, to: parent_start, weight: 0 });
            // child.end <= parent.end.
            base_edges.push(Edge { from: parent_end, to: child_end, weight: 0 });
        }
    }

    if !feasible(num_vars, &base_edges) {
        return Err(ScheduleError::Unsatisfiable);
    }

    let mut search = Search {
        n,
        num_vars,
        parents: &parents,
        best: None,
    };
    search.search(0, &mut base_edges);

    let best = search.best.ok_or(ScheduleError::Unsatisfiable)?;
    let mut scheduled = Vec::with_capacity(n);
    for (i, task) in ordered.iter().enumerate() {
        let start_offset = best[i];
        let end_offset = best[n + i];
        let start_date = offset_to_date(project_start_date, start_offset)?;
        let end_date = offset_to_date(project_start_date, end_offset)?;
        scheduled.push(ScheduledTask {
            id: task.id,
            start_date,
            end_date,
        });
    }

    Ok(Schedule::from_iter(scheduled))
}

fn validate_and_order(tasks: &[Task]) -> Result<Vec<&Task>, ScheduleError> {
    let mut by_id: BTreeMap<TaskId, &Task> = BTreeMap::new();
    for task in tasks {
        if task.duration_constraint.is_some_and(|d| whole_days(d).is_none()) {
            return Err(ScheduleError::InvalidDuration { task: task.id });
        }
        if by_id.insert(task.id, task).is_some() {
            return Err(ScheduleError::DuplicateTaskId(task.id));
        }
    }

    for task in tasks {
        if let Some(parent) = task.child_of_constraint {
            if !by_id.contains_key(&parent) {
                return Err(ScheduleError::UnknownTask {
                    from: task.id,
                    referenced: parent,
                });
            }
        }
        for &dependency in &task.depend_on_constraints {
            if !by_id.contains_key(&dependency) {
                return Err(ScheduleError::UnknownTask {
                    from: task.id,
                    referenced: dependency,
                });
            }
        }
    }

    check_acyclic(&by_id)?;
    Ok(by_id.into_values().collect())
}

fn check_acyclic(tasks: &BTreeMap<TaskId, &Task>) -> Result<(), ScheduleError> {
    let mut adjacency: BTreeMap<TaskId, BTreeSet<TaskId>> =
        tasks.keys().map(|&id| (id, BTreeSet::new())).collect();
    let mut indegree: BTreeMap<TaskId, usize> = tasks.keys().map(|&id| (id, 0)).collect();

    let mut add_edge = |from: TaskId, to: TaskId| {
        if adjacency.get_mut(&from).unwrap().insert(to) {
            *indegree.get_mut(&to).unwrap() += 1;
        }
    };

    for (&id, task) in tasks {
        // Dependency prerequisite: dependency -> dependent.
        for &dependency in &task.depend_on_constraints {
            add_edge(dependency, id);
        }
        // Hierarchy prerequisite: child -> parent.
        if let Some(parent) = task.child_of_constraint {
            add_edge(id, parent);
        }
    }

    let mut queue: VecDeque<TaskId> = tasks
        .keys()
        .copied()
        .filter(|id| indegree[id] == 0)
        .collect();
    let mut visited = 0usize;
    while let Some(id) = queue.pop_front() {
        visited += 1;
        if let Some(next) = adjacency.get(&id) {
            for &target in next {
                let degree = indegree.get_mut(&target).unwrap();
                *degree -= 1;
                if *degree == 0 {
                    queue.push_back(target);
                }
            }
        }
    }

    if visited == tasks.len() {
        Ok(())
    } else {
        Err(ScheduleError::Cycle)
    }
}

struct Search<'a> {
    n: usize,
    num_vars: usize,
    parents: &'a [(usize, Vec<usize>)],
    best: Option<Vec<i128>>,
}

impl Search<'_> {
    fn search(&mut self, parent_pos: usize, edges: &mut Vec<Edge>) {
        if parent_pos == self.parents.len() {
            let candidate = self.minimal_solution(edges);
            if self.best.as_ref().is_none_or(|best| candidate < *best) {
                self.best = Some(candidate);
            }
            return;
        }

        let (parent_index, children) = &self.parents[parent_pos];
        let parent_start = start_node(*parent_index);
        let parent_end = end_node(*parent_index, self.n);

        for &min_child in children {
            for &max_child in children {
                let mark = edges.len();
                // child.start <= parent.start (base has parent.start <= child.start).
                edges.push(Edge {
                    from: parent_start,
                    to: start_node(min_child),
                    weight: 0,
                });
                // parent.end <= child.end (base has child.end <= parent.end).
                edges.push(Edge {
                    from: end_node(max_child, self.n),
                    to: parent_end,
                    weight: 0,
                });

                if feasible(self.num_vars, edges) {
                    self.search(parent_pos + 1, edges);
                }
                edges.truncate(mark);
            }
        }
    }

    /// Componentwise minimal solution for the current fixed constraint system.
    ///
    /// The value of variable `i` is `-shortest_path(i -> reference)`, computed
    /// by Bellman-Ford from the reference on the reversed graph. Returned as
    /// starts for all tasks (sorted by TaskId) followed by all ends.
    fn minimal_solution(&self, edges: &[Edge]) -> Vec<i128> {
        let mut dist = vec![i128::MAX / 4; self.num_vars];
        dist[0] = 0;

        for _ in 0..self.num_vars.saturating_sub(1) {
            let mut changed = false;
            for edge in edges {
                // Reversed edge: edge.to -> edge.from.
                if dist[edge.to] == i128::MAX / 4 {
                    continue;
                }
                let candidate = dist[edge.to] + edge.weight;
                if candidate < dist[edge.from] {
                    dist[edge.from] = candidate;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }

        let mut values = Vec::with_capacity(2 * self.n);
        for i in 0..self.n {
            values.push(-dist[start_node(i)]);
        }
        for i in 0..self.n {
            values.push(-dist[end_node(i, self.n)]);
        }
        values
    }
}

/// Difference-constraint feasibility via negative-cycle detection.
fn feasible(num_vars: usize, edges: &[Edge]) -> bool {
    let mut dist = vec![0i128; num_vars];

    for iteration in 0..num_vars {
        let mut changed = false;
        for edge in edges {
            let candidate = dist[edge.from] + edge.weight;
            if candidate < dist[edge.to] {
                dist[edge.to] = candidate;
                changed = true;
                if iteration == num_vars - 1 {
                    return false;
                }
            }
        }
        if !changed {
            return true;
        }
    }
    true
}

fn start_node(index: usize) -> usize {
    1 + index
}

fn end_node(index: usize, n: usize) -> usize {
    1 + n + index
}

fn offset_days(base: NaiveDate, date: NaiveDate) -> i128 {
    i128::from(date.signed_duration_since(base).num_days())
}

fn offset_to_date(base: NaiveDate, offset: i128) -> Result<NaiveDate, ScheduleError> {
    let days = i64::try_from(offset).map_err(|_| ScheduleError::DateOutOfRange)?;
    let delta = TimeDelta::try_days(days).ok_or(ScheduleError::DateOutOfRange)?;
    base.checked_add_signed(delta).ok_or(ScheduleError::DateOutOfRange)
}

/// Whole positive calendar days in a duration, if valid.
fn whole_days(duration: TimeDelta) -> Option<i64> {
    let days = duration.num_days();
    if days >= 1 && TimeDelta::try_days(days) == Some(duration) {
        Some(days)
    } else {
        None
    }
}
