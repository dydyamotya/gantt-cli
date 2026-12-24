# AGENTS.md

## Build & run

- Single-binary Rust TUI; all production code lives in `src/main.rs`, with unit/regression tests in `src/tests.rs`.
- `cargo check` / `cargo build` / `cargo build --release`
- `cargo test` runs the regression suite; verify UI changes with `cargo check` plus a manual TUI run.
- **Run against a throwaway data dir** so you don't touch the real database:
  `HOME=$(mktemp -d) cargo run`
- Config file: `~/.config/gantt-cli/config.toml` (`%APPDATA%\gantt-cli\config.toml` on Windows), hand-edited TOML holding `projects_file` (required, absolute), `ntfy_topic` (optional), `compact_timeline`, `show_archived`, `theme`, `date_format` (validated strftime pattern with a year), `week_start` (`monday`/`sunday`/`saturday`, case-insensitive; controls only the Date Picker grid first day), and `[column_visibility]`. Missing config is created with defaults; invalid config prints to stderr and exits non-zero before entering the TUI. Saves update only mutable keys via `toml_edit` to preserve comments/formatting.
- Projects file: path from `config.toml`, default `~/.config/gantt-cli/projects.json` (`%APPDATA%\gantt-cli\projects.json` on Windows), plain JSON holding only `projects`, `active_project_index`, and `todo_list`, written atomically in full on save. A missing file creates a default demo project; an existing but invalid/corrupt file is rejected and left untouched; legacy pref keys in old files are ignored on load and stripped on next save (no pref migration).
- `package.json` / `package-lock.json` are stray Node files with no scripts; ignore them. `todo.txt` is scratch notes.

## Architecture & invariants

- `App` holds `AllProjectsData` (projects, active index, todos), `AppConfig` (projects file path, ntfy topic, column visibility, UI prefs), plus ephemeral UI state. `current_project_index` is mirrored into `all_projects.active_project_index` whenever saving or snapshotting history.
- `Task.start_date` / `end_date` are `#[serde(skip)]` computed fields. After mutating tasks, dates, dependencies, hierarchy, or loading, call `recalculate_schedule()` (wraps `compute_dates_for_project` and `normalize_selection`). It updates parent durations/spans and warns on cycles; cyclic tasks keep `None` dates.
- `Task.id` is per-project; `dependencies` and `parent_id` reference `Task.id`, **not** the outline strings (`1a`, `2`) shown in the UI (`generate_task_display_ids`). Setting dependencies clears `manual_start_date`; setting a manual start date clears dependencies.
- Date calculation is topological: tasks wait for dependencies and children, parents span their children, and dependants start after final parent dates. It handles cycles without a fixed iteration limit and leaves cyclic tasks with `None` dates; `recalculate_schedule` also updates `next_task_id`.
- Undo/redo snapshots the entire `AllProjectsData` (not just the active project), `deleted_projects`, and `AppConfig`. Call `save_state_for_undo()` before mutations; it also sets `is_dirty`. Saves/loads clear history.
- Moving tasks up/down (`move_task_up/down`) renumbers IDs and calls `remap_ids_and_dependencies` to remap every `parent_id`/`dependencies`; indent/unindent reorder the tree to keep parents before children. Preserve remapping and ordering whenever the hierarchy changes.
- Todo state is independent of projects; todo/task linkage is by exact name matching (`sync_project_with_todo_selection`, add-to-todo), not by ID. `TodoItem` has a custom deserializer for legacy `description`.
- Render colors come from `Palette::for_theme(app.config.theme)`. Keep hardcoded `Color::*` out of render functions; add new colors to both theme palettes. Built-in themes are config-only (`dark`/`light`, no runtime toggle) and assume the terminal background matches.
- Key handling is a single match in `handle_normal_mode` and `handle_editing_mode`; field edits go through `load_buffer_for_editing` / `save_buffer_to_task`. Rendering is split across `ui()` and `render_*()`.
- Input loop (`handle_events`) blocks on the first event, then drains all queued events before drawing to avoid key-repeat lag. Keep this model if editing the loop.
- Terminal setup installs a panic hook that restores the terminal; preserve it when changing setup/restore.

## Docs & release

- `FUNCTIONS_AND_SHORTCUTS.md` is intended to mirror key-dispatch code; `README.md` is stale (e.g. still documents removed `M` details view). Treat `src/main.rs` as the source of truth and update docs when changing bindings.
- Only CI is `.github/workflows/release.yml`: on `v*` tags it cross-builds four targets and uploads release assets. There is no lint/typecheck/test CI; `install.sh` references an older repo/asset name, so don't trust it as a build reference.
