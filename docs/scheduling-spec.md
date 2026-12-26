# Scheduling Model Spec

Status: **settled — solver crate implemented in `crates/gantt-scheduling` and wired into the gantt-cli TUI (persistence migration, atomic constraint edits, parent pins).**

## Goal

Replace ad-hoc ASAP date calculation with a constraint-based model: each
project's tasks form a DAG, user-authored constraints define temporal
relationships, and a separate solver module validates and projects dates.

## Data model

```rust
struct Task {
    id: TaskId,
    // ... name, assigned_to, progress, link, comment ...
    start_date_constraint: Option<NaiveDate>,
    end_date_constraint: Option<NaiveDate>,
    duration_constraint: Option<TimeDelta>, // positive whole calendar days
    child_of_constraint: Option<TaskId>,
    depend_on_constraints: Set<TaskId>,
    start_date: NaiveDate, // solver-derived, not persisted
    end_date: NaiveDate,   // solver-derived, not persisted
}
```

A task has at most one constraint of each pin kind (`start_date_constraint`,
`end_date_constraint`, `duration_constraint`, `child_of_constraint`).
`depend_on_constraints` is a set of prerequisite `TaskId`s. There is no
`Vec<Constraint>`; single optional fields are canonical storage. Three
constraint states (fully / partially / unconstrained) are explicitly out of
scope.

## Semantics

### Dates and duration

- Inclusive calendar days: `duration = end_date - start_date + 1 day`.
  A one-day task starts and ends on the same date.
- `duration_constraint` is restricted to a positive whole number of calendar
  days (`>= 1 day`), matching the existing duration validation.
- `DependOn`: `A DependOn B` means
  `A.start_date >= B.end_date + 1 day` (prerequisite finishes before the
  dependent starts).
- `ChildOf`: `A ChildOf C` means A is a child of parent C, and
  `C.start_date = min(child.start_date)` and
  `C.end_date = max(child.end_date)`. A task has at most one parent.
- A childless task is an ordinary leaf node; its own pins constrain itself
  directly. A `child_of_constraint` may reference a task that currently has
  no children, with no special-case invalidity.
- Pins are exact values, not bounds. Start pin, end pin, duration pin,
  dependencies, and parent are cumulative ANDs. There is no mutual exclusion
  between start pin and dependencies.
- Parent tasks may carry any constraint: pinning a parent's start/end/duration
  constrains the min/max span of its children.

### Graph and validation

- `depend_on_constraints` and `child_of_constraint` form one prerequisite
  graph: `DependOn(A, B)` contributes edge `B -> A`; `ChildOf(A, C)`
  contributes edge `A -> C`. The project is valid iff this combined graph is
  acyclic.
- Any insertion/update that creates a cycle in the combined graph is rejected
  with a message; the previous state is preserved.
- Every edit — field edits and structural mutations (creating, deleting,
  moving, indenting, or unindenting tasks) — is atomic: the candidate
  project (including start/end/duration pins, dependencies, parent links,
  and renumbered task IDs) is validated against the whole project before
  commit. If the resulting system is infeasible, the previous state, dates,
  history, selection, and dirty flag remain and the user gets a message.
  Clearing a constraint is always accepted for that edit and changes only
  the projection.
- Feasibility is global: a new constraint is accepted iff the system has a
  solution, even if unpinned dates/durations of other tasks must move.
- Constraint references use `TaskId`; any operation that renumbers task IDs
  (moving tasks, save/load normalization) must remap `depend_on_constraints`
  and `child_of_constraint`.
- Existing supported date-range limits remain; solver overflow or an
  out-of-range projected date rejects the triggering constraint with a
  message instead of panicking.

### Projection

- `project_start_date` is a hard floor: no task may start before it.
- The solver returns the earliest feasible schedule (ASAP projection) from
  that floor. Unpinned/underconstrained dates are derived output, are not
  persisted as constraints, and may move when another constraint is added.
- No hidden root node is used. Project start and end are derived from the
  task schedule; `project_end_date` stays display-only (not a hard deadline).

### Solver

- Separate module, no new dependency: implemented as the reusable
  `crates/gantt-scheduling` workspace library crate (`gantt-scheduling`), with
  public API `solve(&[Task], project_start_date) -> Result<Schedule, ScheduleError>`.
  The gantt-cli TUI converts its tasks to this crate on every recalculation and
  validates constraint edits atomically against it.
- `ChildOf` min/max equalities are disjunctive and handled exactly as STN
  difference-constraint propagation (queue-based Bellman-Ford/SPFA shortest
  paths on the reversed graph, giving both feasibility and the earliest
  projection) plus backtracking search over which child witnesses each
  parent's min and max. Search branches are pruned when infeasible or when
  the monotonically nondecreasing partial solution cannot beat the current
  lexical best. Worst case is exponential in the number of parent min/max
  witnesses; project sizes are expected to be small. Revisit only if size
  limits become a practical problem.
- `cargo bench -p gantt-scheduling --bench solver` runs Criterion benchmarks
  for a typical project, a flat dependency chain, and a parent-heavy project.
  Solver optimizations must preserve exact schedules and errors (guarded by
  randomized differential tests against a test-only reference implementation).

### Persistence, migration, and task defaults

- Old `projects.json` migration:
  - leaf `manual_start_date` -> `start_date_constraint`
  - leaf `duration` -> `duration_constraint` (days)
  - `dependencies` -> `depend_on_constraints`
  - `parent_id` -> `child_of_constraint`
  - parent tasks keep hierarchy/dependencies but drop their derived
    `duration` and start with no pins of their own.
- New canonical constraint field names are written on next save.
- Old files that become infeasible under the stricter semantics (for example
  a parent whose stored dependency was not reflected in its children's dates)
  are rejected on load, consistent with current invalid-file handling.
- Newly created tasks leave `duration_constraint` and start date unpinned:
  their dates and duration are derived, and becoming a parent never adds a
  pin to the task. Existing pins on a task are retained when it becomes a
  parent. A new sole child of a parent with a pinned duration/end stretches
  to fill that span instead of contradicting the parent pin.

## Deferred

- More constraint kinds or bounds/lags (only exact pins and start-to-finish
  dependencies are in scope).
- Full solver-level minimal conflict proofs beyond naming individual
  conflicting constraints (the UI isolates single-constraint conflicts by
  re-solving without each candidate constraint).
