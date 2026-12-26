//! Constraint-based task scheduling.
//!
//! Tasks form one prerequisite DAG derived from dependencies and parent links.
//! Users pin exact start dates, end dates, durations, dependencies, and
//! parents; [`solve`] validates that the constraints are satisfiable and
//! returns the earliest feasible schedule at or after a project start floor.
//!
//! Dates and durations use inclusive calendar days:
//! `duration = end_date - start_date + 1 day`.
//!
//! # Example
//!
//! ```
//! use gantt_scheduling::{solve, NaiveDate, Task, TaskId, TimeDelta};
//!
//! let start = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
//! let mut design = Task::new(TaskId(1));
//! design.start_date_constraint = Some(start);
//! design.duration_constraint = Some(TimeDelta::days(3));
//!
//! let mut build = Task::new(TaskId(2));
//! build.depend_on_constraints.insert(TaskId(1));
//!
//! let schedule = solve(&[design, build], start).unwrap();
//! assert_eq!(schedule.get(TaskId(1)).unwrap().end_date, NaiveDate::from_ymd_opt(2026, 1, 3).unwrap());
//! assert_eq!(schedule.get(TaskId(2)).unwrap().start_date, NaiveDate::from_ymd_opt(2026, 1, 4).unwrap());
//! ```

#![forbid(unsafe_code)]

mod error;
mod model;
#[cfg(test)]
mod reference;
mod solver;

pub use chrono::{NaiveDate, TimeDelta};
pub use error::ScheduleError;
pub use model::{Schedule, ScheduledTask, Task, TaskId};
pub use solver::solve;
