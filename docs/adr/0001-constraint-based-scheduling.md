# Constraint-based task scheduling

Projects are scheduled by solving a system of cumulative task constraints
rather than the previous deterministic ASAP rules: each task may pin its
start, end, duration, dependencies, and parent, and edits are rejected when the
system becomes infeasible. Tasks plus dependency and parent edges form one
prerequisite DAG whose cycles are rejected structurally; dates are an
earliest-feasible projection from the project start floor, not stored state.
We chose this because users need to pin parent spans and combine pins with
dependencies, which the old mutually exclusive fields could not express; the
cost is a separate solver module handling disjunctive parent min/max
constraints via difference-constraint propagation plus backtracking over
witness children.

## Consequences

- Existing `projects.json` files are migrated to the new constraint fields;
  files that become infeasible under the stricter semantics are rejected on
  load.
- Task IDs are referenced by constraints, so every ID-renumbering operation
  must remap dependency and parent references.
- Unpinned dates may shift whenever a constraint is added; only constraints
  are authoritative.
