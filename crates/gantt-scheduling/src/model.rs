use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use chrono::{NaiveDate, TimeDelta};

/// Stable per-project task identifier.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct TaskId(pub usize);

impl fmt::Display for TaskId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// User-authored constraints on one task.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Task {
    pub id: TaskId,
    pub start_date_constraint: Option<NaiveDate>,
    pub end_date_constraint: Option<NaiveDate>,
    pub duration_constraint: Option<TimeDelta>,
    pub child_of_constraint: Option<TaskId>,
    pub depend_on_constraints: BTreeSet<TaskId>,
}

impl Task {
    /// A task with no constraints.
    pub fn new(id: TaskId) -> Self {
        Self {
            id,
            start_date_constraint: None,
            end_date_constraint: None,
            duration_constraint: None,
            child_of_constraint: None,
            depend_on_constraints: BTreeSet::new(),
        }
    }
}

/// Solver-derived dates for one task.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScheduledTask {
    pub id: TaskId,
    pub start_date: NaiveDate,
    pub end_date: NaiveDate,
}

impl ScheduledTask {
    /// Inclusive calendar-day duration: `end_date - start_date + 1 day`.
    pub fn duration(&self) -> TimeDelta {
        self.end_date.signed_duration_since(self.start_date) + TimeDelta::days(1)
    }
}

/// Solver output: derived start and end dates for every task.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Schedule {
    tasks: BTreeMap<TaskId, ScheduledTask>,
}

impl Schedule {
    pub(crate) fn from_iter(tasks: impl IntoIterator<Item = ScheduledTask>) -> Self {
        Self {
            tasks: tasks.into_iter().map(|task| (task.id, task)).collect(),
        }
    }

    pub fn get(&self, id: TaskId) -> Option<&ScheduledTask> {
        self.tasks.get(&id)
    }

    /// Scheduled tasks ordered by [`TaskId`].
    pub fn iter(&self) -> impl Iterator<Item = &ScheduledTask> {
        self.tasks.values()
    }

    pub fn len(&self) -> usize {
        self.tasks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tasks.is_empty()
    }
}
