use std::fmt;

use crate::TaskId;

/// Why a set of task constraints could not be scheduled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScheduleError {
    /// Two tasks share the same id.
    DuplicateTaskId(TaskId),
    /// A dependency or parent reference points at a task that is not present.
    UnknownTask { from: TaskId, referenced: TaskId },
    /// A duration constraint is not a positive whole number of calendar days.
    InvalidDuration { task: TaskId },
    /// Dependency and parent links together contain a cycle.
    Cycle,
    /// No assignment of dates satisfies all constraints.
    Unsatisfiable,
    /// A derived date falls outside the supported calendar range.
    DateOutOfRange,
}

impl fmt::Display for ScheduleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateTaskId(id) => write!(f, "duplicate task id {id}"),
            Self::UnknownTask { from, referenced } => {
                write!(f, "task {from} references missing task {referenced}")
            }
            Self::InvalidDuration { task } => write!(
                f,
                "task {task} has an invalid duration: must be a positive whole number of days"
            ),
            Self::Cycle => write!(f, "dependency and parent constraints contain a cycle"),
            Self::Unsatisfiable => write!(f, "constraints are unsatisfiable"),
            Self::DateOutOfRange => write!(f, "projected dates are out of supported range"),
        }
    }
}

impl std::error::Error for ScheduleError {}
