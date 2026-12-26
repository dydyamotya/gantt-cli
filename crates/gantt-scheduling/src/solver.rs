use std::cmp::Ordering;
use std::collections::{HashMap, VecDeque};

use chrono::{NaiveDate, TimeDelta};

use crate::{Schedule, ScheduleError, ScheduledTask, Task, TaskId};

const INF: i128 = i128::MAX / 4;

type ReversedAdjacency = Vec<Vec<(usize, i128)>>;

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

    let index: HashMap<TaskId, usize> = ordered
        .iter()
        .enumerate()
        .map(|(i, task)| (task.id, i))
        .collect();

    // Constraints are difference constraints `x_to - x_from <= weight`.
    // Shortest paths on the reversed graph from node 0 give the componentwise
    // minimal solution (`value = -distance`), so only reversed adjacency is
    // needed. Node 0 is the fixed reference variable (offset 0 from the
    // project start floor); task starts use nodes `1..=n` and ends use nodes
    // `n+1..=2n`.
    let mut adjacency: ReversedAdjacency = vec![Vec::new(); num_vars];
    let mut add_edge = |from: usize, to: usize, weight: i128| {
        adjacency[to].push((from, weight));
    };

    for (i, task) in ordered.iter().enumerate() {
        let start = start_node(i);
        let end = end_node(i, n);

        // Project start floor: start >= 0.
        add_edge(start, 0, 0);

        if let Some(date) = task.start_date_constraint {
            let x = offset_days(project_start_date, date);
            // start <= x and start >= x.
            add_edge(0, start, x);
            add_edge(start, 0, -x);
        }

        if let Some(date) = task.end_date_constraint {
            let x = offset_days(project_start_date, date);
            // end <= x and end >= x.
            add_edge(0, end, x);
            add_edge(end, 0, -x);
        }

        if let Some(duration) = task.duration_constraint {
            let span = whole_days(duration).ok_or(ScheduleError::InvalidDuration {
                task: task.id,
            })? - 1;
            let span = i128::from(span);
            // end - start = span.
            add_edge(start, end, span);
            add_edge(end, start, -span);
        } else {
            // end >= start.
            add_edge(end, start, 0);
        }

        for &dependency in &task.depend_on_constraints {
            let dependency_index = index[&dependency];
            // start >= dependency.end + 1
            // <=> dependency.end - start <= -1.
            add_edge(start, end_node(dependency_index, n), -1);
        }
    }

    // Parent -> children, because task order is sorted by TaskId this is
    // deterministic.
    let mut children_by_parent: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (i, task) in ordered.iter().enumerate() {
        if let Some(parent) = task.child_of_constraint {
            let parent_index = index[&parent];
            children_by_parent[parent_index].push(i);
        }
    }
    let parents: Vec<(usize, Vec<usize>)> = children_by_parent
        .into_iter()
        .enumerate()
        .filter(|(_, children)| !children.is_empty())
        .collect();

    for (parent_index, children) in &parents {
        let parent_start = start_node(*parent_index);
        let parent_end = end_node(*parent_index, n);
        for &child_index in children {
            let child_start = start_node(child_index);
            let child_end = end_node(child_index, n);
            // parent.start <= child.start.
            add_edge(child_start, parent_start, 0);
            // child.end <= parent.end.
            add_edge(parent_end, child_end, 0);
        }
    }

    let mut search = Search {
        n,
        num_vars,
        parents,
        best: None,
        dist: vec![INF; num_vars],
        in_queue: vec![false; num_vars],
        path_len: vec![0; num_vars],
        queue: VecDeque::with_capacity(num_vars),
        edge_buckets: Vec::new(),
        adjacency,
    };

    if !search.shortest_paths() {
        return Err(ScheduleError::Unsatisfiable);
    }
    search.search(0);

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
    let mut by_id: HashMap<TaskId, usize> = HashMap::with_capacity(tasks.len());
    for (i, task) in tasks.iter().enumerate() {
        if task
            .duration_constraint
            .is_some_and(|d| whole_days(d).is_none())
        {
            return Err(ScheduleError::InvalidDuration { task: task.id });
        }
        if by_id.insert(task.id, i).is_some() {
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

    let n = tasks.len();
    let mut adjacency: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (i, task) in tasks.iter().enumerate() {
        // Dependency prerequisite: dependency -> dependent.
        for &dependency in &task.depend_on_constraints {
            adjacency[by_id[&dependency]].push(i);
        }
        // Hierarchy prerequisite: child -> parent.
        if let Some(parent) = task.child_of_constraint {
            adjacency[i].push(by_id[&parent]);
        }
    }
    let mut indegree = vec![0usize; n];
    for targets in &mut adjacency {
        targets.sort_unstable();
        targets.dedup();
        for &target in targets.iter() {
            indegree[target] += 1;
        }
    }

    let mut queue: VecDeque<usize> = VecDeque::with_capacity(n);
    for (i, &degree) in indegree.iter().enumerate() {
        if degree == 0 {
            queue.push_back(i);
        }
    }
    let mut visited = 0usize;
    while let Some(i) = queue.pop_front() {
        visited += 1;
        for &target in &adjacency[i] {
            indegree[target] -= 1;
            if indegree[target] == 0 {
                queue.push_back(target);
            }
        }
    }

    if visited != n {
        return Err(ScheduleError::Cycle);
    }

    let mut ordered: Vec<&Task> = tasks.iter().collect();
    ordered.sort_unstable_by_key(|task| task.id);
    Ok(ordered)
}

struct Search {
    n: usize,
    num_vars: usize,
    parents: Vec<(usize, Vec<usize>)>,
    best: Option<Vec<i128>>,
    dist: Vec<i128>,
    in_queue: Vec<bool>,
    path_len: Vec<usize>,
    queue: VecDeque<usize>,
    edge_buckets: Vec<usize>,
    adjacency: ReversedAdjacency,
}

impl Search {
    fn search(&mut self, parent_pos: usize) {
        if parent_pos == self.parents.len() {
            match self.compare_current_to_best() {
                None | Some(Ordering::Less) => self.store_current_best(),
                Some(Ordering::Equal | Ordering::Greater) => {}
            }
            return;
        }

        let parent_index = self.parents[parent_pos].0;
        let children_len = self.parents[parent_pos].1.len();
        for min_pos in 0..children_len {
            let min_child = self.parents[parent_pos].1[min_pos];
            for max_pos in 0..children_len {
                let max_child = self.parents[parent_pos].1[max_pos];
                self.push_witness(parent_index, min_child, max_child);

                if self.shortest_paths() {
                    // Deeper constraints can only increase the componentwise
                    // minimal solution, so a partial solution at or above the
                    // best complete solution cannot improve it.
                    let can_improve = match self.compare_current_to_best() {
                        None | Some(Ordering::Less) => true,
                        Some(Ordering::Equal | Ordering::Greater) => false,
                    };
                    if can_improve {
                        self.search(parent_pos + 1);
                    }
                }

                self.pop_witness();
            }
        }
    }

    fn push_witness(&mut self, parent_index: usize, min_child: usize, max_child: usize) {
        let parent_start = start_node(parent_index);
        let parent_end = end_node(parent_index, self.n);
        let min_child_start = start_node(min_child);
        let max_child_end = end_node(max_child, self.n);

        // child.start <= parent.start (base has parent.start <= child.start).
        self.add_edge(parent_start, min_child_start, 0);
        // parent.end <= child.end (base has child.end <= parent.end).
        self.add_edge(max_child_end, parent_end, 0);
    }

    fn pop_witness(&mut self) {
        for _ in 0..2 {
            if let Some(bucket) = self.edge_buckets.pop() {
                self.adjacency[bucket].pop();
            }
        }
    }

    fn add_edge(&mut self, from: usize, to: usize, weight: i128) {
        self.adjacency[to].push((from, weight));
        self.edge_buckets.push(to);
    }

    /// Shortest paths from node 0 on the reversed graph, or `false` when a
    /// negative cycle is reachable (all nodes are reachable from 0 via floors).
    fn shortest_paths(&mut self) -> bool {
        let n = self.num_vars;
        self.dist.fill(INF);
        self.in_queue.fill(false);
        self.path_len.fill(0);
        self.queue.clear();

        self.dist[0] = 0;
        self.queue.push_back(0);
        self.in_queue[0] = true;

        while let Some(u) = self.queue.pop_front() {
            self.in_queue[u] = false;
            let distance_u = self.dist[u];
            let path_len_u = self.path_len[u];

            for &(v, weight) in &self.adjacency[u] {
                let candidate = distance_u + weight;
                if candidate < self.dist[v] {
                    self.dist[v] = candidate;
                    let path_len_v = path_len_u + 1;
                    self.path_len[v] = path_len_v;
                    if path_len_v >= n {
                        return false;
                    }
                    if !self.in_queue[v] {
                        self.in_queue[v] = true;
                        match self.queue.front() {
                            Some(&front) if candidate < self.dist[front] => {
                                self.queue.push_front(v);
                            }
                            _ => self.queue.push_back(v),
                        }
                    }
                }
            }
        }
        true
    }

    fn compare_current_to_best(&self) -> Option<Ordering> {
        let best = self.best.as_ref()?;
        for i in 0..self.n {
            let value = -self.dist[start_node(i)];
            match value.cmp(&best[i]) {
                Ordering::Equal => {}
                ordering => return Some(ordering),
            }
        }
        for i in 0..self.n {
            let value = -self.dist[end_node(i, self.n)];
            match value.cmp(&best[self.n + i]) {
                Ordering::Equal => {}
                ordering => return Some(ordering),
            }
        }
        Some(Ordering::Equal)
    }

    fn store_current_best(&mut self) {
        let mut values = Vec::with_capacity(2 * self.n);
        for i in 0..self.n {
            values.push(-self.dist[start_node(i)]);
        }
        for i in 0..self.n {
            values.push(-self.dist[end_node(i, self.n)]);
        }
        self.best = Some(values);
    }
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

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use chrono::{NaiveDate, TimeDelta};

    use crate::{reference, solve, Task, TaskId};

    fn day(offset: i64) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 1, 1).unwrap() + TimeDelta::days(offset)
    }

    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            self.0
        }

        fn range(&mut self, upper: u64) -> u64 {
            self.next() % upper
        }
    }

    #[test]
    fn matches_reference_on_random_projects() {
        let mut rng = Rng(0x5eed_cafe_f00d_beef);
        for _ in 0..10_000 {
            let n = rng.range(8) as usize;
            let ids: Vec<TaskId> = (0..n)
                .map(|_| TaskId(rng.range(12) as usize))
                .collect();
            let mut tasks: Vec<Task> = Vec::with_capacity(n);
            let mut used_ids = Vec::new();
            for &id in &ids {
                // Sometimes generate duplicate IDs.
                if used_ids.contains(&id) && rng.range(4) != 0 {
                    continue;
                }
                used_ids.push(id);
                let mut task = Task::new(id);
                let day_range = |rng: &mut Rng| day(rng.range(16) as i64 - 3);
                if rng.range(4) == 0 {
                    task.start_date_constraint = Some(day_range(&mut rng));
                }
                if rng.range(4) == 0 {
                    task.end_date_constraint = Some(day_range(&mut rng));
                }
                if rng.range(2) == 0 {
                    let days = match rng.range(20) {
                        0 => 0,
                        1 => -1,
                        2 => 3,
                        _ => rng.range(6) as i64 + 1,
                    };
                    task.duration_constraint = Some(TimeDelta::days(days));
                }
                if rng.range(5) == 0 {
                    let target = if !tasks.is_empty() && rng.range(3) != 0 {
                        let t = &tasks[rng.range(tasks.len() as u64) as usize];
                        t.id
                    } else {
                        id
                    };
                    task.child_of_constraint = Some(target);
                }
                if !tasks.is_empty() && rng.range(2) == 0 {
                    for _ in 0..rng.range(3) {
                        let t = &tasks[rng.range(tasks.len() as u64) as usize];
                        task.depend_on_constraints.insert(t.id);
                    }
                }
                if rng.range(30) == 0 {
                    task.depend_on_constraints = BTreeSet::from([TaskId(50)]);
                }
                tasks.push(task);
            }
            let start = day(0);
            let expected = reference::solve(&tasks, start);
            let actual = solve(&tasks, start);
            assert_eq!(actual, expected, "tasks: {tasks:?}");
        }
    }

    #[test]
    fn matches_reference_with_multiple_parent_witnesses() {
        let mut tasks: Vec<Task> = (1..=12)
            .map(|id| {
                let mut task = Task::new(TaskId(id));
                if id <= 9 {
                    task.duration_constraint = Some(TimeDelta::days((id % 3) as i64 + 1));
                }
                if id == 10 {
                    task.start_date_constraint = Some(day(4));
                }
                if id == 11 {
                    task.end_date_constraint = Some(day(15));
                }
                if id == 12 {
                    task.duration_constraint = Some(TimeDelta::days(20));
                }
                task
            })
            .collect();
        for group in 0..3 {
            let parent = 10 + group;
            for child in group * 3 + 1..=group * 3 + 3 {
                tasks[child - 1].child_of_constraint = Some(TaskId(parent));
            }
        }
        for id in [2usize, 3, 5, 6, 8, 9] {
            tasks[id - 1].depend_on_constraints.insert(TaskId(id - 1));
        }
        tasks[11].depend_on_constraints.insert(TaskId(9));

        let start = day(0);
        assert_eq!(solve(&tasks, start), reference::solve(&tasks, start));
    }
}
