# AGENTS.md

## Build & run

- Single-binary Rust TUI; all gantt-cli production code lives in `src/main.rs`, with unit/regression tests in `src/tests.rs`.
- Reusable constraint-scheduling library lives in `crates/gantt-scheduling`; run its tests with `cargo test -p gantt-scheduling` or everything with `cargo test --workspace`. See `docs/scheduling-spec.md`. This crate is WIP: its public API may change freely; update callers and tests as needed.
- `cargo check` / `cargo build` / `cargo build --release`
- `cargo test` runs the regression suite; verify UI changes with `cargo check` plus a manual TUI run.
- **Run against a throwaway data dir** so you don't touch the real database:
  `HOME=$(mktemp -d) cargo run`
- Config file: `~/.config/gantt-cli/config.toml` (`%APPDATA%\gantt-cli\config.toml` on Windows), hand-edited TOML holding `projects_file` (required, absolute), `ntfy_topic` (optional), `compact_timeline`, `show_archived`, `theme`, `date_format` (validated strftime pattern with a year), `week_start` (`monday`/`sunday`/`saturday`, case-insensitive; controls only the Date Picker grid first day), `tasks_window_percent` (optional integer 1–99; absent means auto-fit split, invalid values rejected), and `[column_visibility]`. Missing config is created with defaults; invalid config prints to stderr and exits non-zero before entering the TUI. Saves update only mutable keys via `toml_edit` to preserve comments/formatting.
- Projects file: path from `config.toml`, default `~/.config/gantt-cli/projects.json` (`%APPDATA%\gantt-cli\projects.json` on Windows), plain JSON holding only `projects`, `active_project_index`, and `todo_list`, written atomically in full on save. A missing file creates a default demo project; an existing but invalid/corrupt file is rejected and left untouched; legacy pref keys in old files are ignored on load and stripped on next save (no pref migration).
- `package.json` / `package-lock.json` are stray Node files with no scripts; ignore them. `todo.txt` is scratch notes.

## Architecture & invariants

- `App` holds `AllProjectsData` (projects, active index, todos), `AppConfig` (projects file path, ntfy topic, column visibility, UI prefs), plus ephemeral UI state. `current_project_index` is mirrored into `all_projects.active_project_index` whenever saving or snapshotting history.
- `Task` stores constraints (`start_date_constraint`, `end_date_constraint`, `duration_constraint`, `child_of_constraint`, `depend_on_constraints`); `Task.start_date` / `end_date` are `#[serde(skip)]` solver-derived fields. `recalculate_schedule()` converts tasks to `gantt_scheduling::Task`, calls the `gantt-scheduling` crate, assigns derived dates, updates `next_task_id`, and normalizes selection. Editing paths validate atomically (mutate a task, run the solver, roll back and report `Constraint rejected: ...` on failure). Legacy `manual_start_date`/`duration`/`dependencies`/`parent_id` fields are migrated on load by the custom `Task` deserializer; legacy parent pins/durations are dropped.
- `Task.id` is per-project; `depend_on_constraints` and `child_of_constraint` reference `Task.id`, **not** the outline strings (`1a`, `2`) shown in the UI (`generate_task_display_ids`). Constraints are cumulative exact pins (no mutual exclusion between a start pin and dependencies). A task has at most one parent; childless tasks are ordinary leaves.
- Scheduling semantics live in `crates/gantt-scheduling`: inclusive calendar-day durations, next-day dependency finish-to-start, parent span min/max child dates, combined prerequisite DAG cycle rejection (`DependOn` edge prereq→dependent, `ChildOf` edge child→parent), `project_start_date` as a hard floor, and deterministic earliest-feasible projection (STN Bellman-Ford + backtracking over parent min/max witness children). `project_end_date` is display-only. See `docs/scheduling-spec.md`.
- Undo/redo snapshots the entire `AllProjectsData` (not just the active project), `deleted_projects`, and `AppConfig`. Call `save_state_for_undo()` before mutations; it also sets `is_dirty`. Saves/loads clear history.
- Moving tasks up/down (`move_task_up/down`) renumbers IDs and calls `remap_ids_and_dependencies` to remap every `child_of_constraint`/`depend_on_constraints`; indent/unindent validate the candidate tree before committing and reorder the tree to keep parents before children. Preserve remapping and ordering whenever the hierarchy changes.
- Todo state is independent of projects; todo/task linkage is by exact name matching (`sync_project_with_todo_selection`, add-to-todo), not by ID. `TodoItem` has a custom deserializer for legacy `description`.
- Render colors come from `Palette::for_theme(app.config.theme)`. Keep hardcoded `Color::*` out of render functions; add new colors to both theme palettes. Built-in themes are config-only (`dark`/`light`, no runtime toggle) and assume the terminal background matches.
- Key handling is a single match in `handle_normal_mode` and `handle_editing_mode`; field edits go through `load_buffer_for_editing` / `save_buffer_to_task`. Rendering is split across `ui()` and `render_*()`.
- `ui()` lays out two Workspace Windows: Tasks Window (project details + task table) and Timeline Window (Gantt chart). Split widths come from `split_window_widths` (auto-fit to natural table columns when `tasks_window_percent` is absent; ratio clamped to 12-column minimums when set). `maximized_window` is transient session state that hides one window and suppresses its shortcuts; `tasks_table_width` tracks the Tasks table area so clipped columns are skipped in field navigation and the cursor is hidden off-pane. Resize keys coalesce consecutive steps into one undo snapshot; maximize is not undoable/dirty.
- Input loop (`handle_events`) blocks on the first event, then drains all queued events before drawing to avoid key-repeat lag. Keep this model if editing the loop.
- Terminal setup installs a panic hook that restores the terminal; preserve it when changing setup/restore.

## Docs & release

- `FUNCTIONS_AND_SHORTCUTS.md` is intended to mirror key-dispatch code; `README.md` is stale (e.g. still documents removed `M` details view). Treat `src/main.rs` as the source of truth and update docs when changing bindings.
- Only CI is `.github/workflows/release.yml`: on `v*` tags it cross-builds four targets and uploads release assets. There is no lint/typecheck/test CI; `install.sh` references an older repo/asset name, so don't trust it as a build reference.
