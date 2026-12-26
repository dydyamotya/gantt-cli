# gantt-cli — User Interactions & Keyboard Shortcuts

A guide to everything you can *do* in gantt-cli and the key(s) that trigger it. This
reflects the actual key-dispatch code in `src/main.rs`, not just the README, so it's
current even where the README has drifted.

> **Removed:** The Scheduled Events / Reminders feature (`S` key) has been deleted
> from the app — it's no longer available.

---

## 1. Navigation & Focus

The UI has two focus areas you cycle through: **Project fields → Task table**. The Todo
Modal sits outside this cycle and is opened with `T`.

| Key | Interaction |
|---|---|
| `j` / `↓` | Move selection down |
| `k` / `↑` | Move selection up |
| `h` / `←` | Move to previous field (task table columns), or collapse out of a todo subtask in the Todo Modal |
| `l` / `→` | Move to next field, or drill into a todo item's subtasks in the Todo Modal |
| `g` | Jump to first task |
| `G` | Jump to last task |
| `Tab` | Move focus to the next area |
| `Shift+Tab` | Move focus to the previous area |

Moving up past the first task returns focus to the project fields; moving up from the
project name field does nothing further (it's the top).

### Workspace Window Layout

The workspace has two Workspace Windows side by side: the **Tasks Window** (left:
project details and task table) and the **Timeline Window** (right: Gantt chart).
By default the Tasks Window auto-fits its table columns and the Timeline Window takes
the rest. Once resized, the split ratio is stored as `tasks_window_percent` in
`config.toml`; each window has a minimum of 12 columns. When the Tasks Window is too
narrow for its table, overflowing columns are clipped and field navigation skips
columns whose left edge is off-pane.

| Key | Interaction |
|---|---|
| `[` | Shrink the Tasks Window by 5 percentage points |
| `]` | Grow the Tasks Window by 5 percentage points |
| `{` | Maximize/restore the Tasks Window (fills the workspace above the Status Bar, hiding Timeline) |
| `}` | Maximize/restore the Timeline Window (fills the workspace above the Status Bar, hiding Tasks) |
| `=` | Reset to the split view at auto-fit (also un-maximizes) |

While a window is maximized, shortcuts belonging to the hidden window are ignored;
workspace/global shortcuts (Help, save, undo/redo, quit, Todo modal, project
management/switching) stay active, as do timeline shortcuts (`H/L`, `t`, `O`, `Z`) when
Timeline is visible. Resize keys are ignored while maximized. Consecutive resize steps
coalesce into one undo entry; reset is separately undoable, while maximize is transient
and not saved.

## 2. Editing Input

Text fields edit directly while editing; pressing `Enter` on a date field opens the
Date Picker (see below).

While editing a field (in the project/task view, the Todo Modal, or the Task Modal), the
keyboard edits the text buffer:

| Key | Interaction |
|---|---|
| `Enter` | Save the edited value and leave editing mode (opens the Date Picker on date fields) |
| `Esc` | Cancel editing and discard the change |
| `Backspace` | Delete the previous character |
| `Ctrl+w` | Delete the previous word |

### Date Picker

Pressing `Enter` on any editable date field (Project Start/End, Task Start/End in the
table or Task Modal) opens a Date Picker modal with a month grid, while open it captures
all keyboard input. The grid starts on the current date value when present (otherwise
the computed or project date, or today), shows today in its own palette color and the
highlighted day as selected, and follows the month when the highlight crosses a month
boundary. `week_start` in `config.toml` chooses the first weekday (`monday` default,
`sunday`, or `saturday`).

| Key | Interaction |
|---|---|
| `h`/`l`, `←`/`→` | Previous / next day |
| `k`/`j`, `↑`/`↓` | Previous / next week |
| `H`/`L` | Previous / next month (wraps across years) |
| `K`/`J` | Previous / next year (same month/day, clamped) |
| `t` | Jump highlight to today (local timezone) |
| `Enter` | Pick highlighted date and commit through normal validation |
| `?` | Open the Help Modal over the picker; closing Help returns to the picker |
| `Esc` / `q` | Cancel without changes |
| `i` / `Tab` | Switch to raw text editing of the field (`date_format`, `today`, empty) |
| `Backspace` / `Delete` | Commit the empty value where empty is meaningful (Task Start → `(auto)`, Project End → none) |

In raw text mode `Enter` commits (success closes the picker; invalid input opens the
Error Modal and, after closing it, returns to text mode with the invalid text intact),
`Esc`/`Tab`/`i` return to the grid without applying, and a second `Esc` from the grid
cancels. Invalid selections (for example an End Date before the start) keep the picker
open beneath the Error Modal; closing the Error Modal returns to the picker. An unchanged
commit closes without adding an undo entry. Inside the Task Modal the picker overlays the
modal and returns to the same field when committed or cancelled.

## 3. Task Management

| Key | Interaction |
|---|---|
| `a` | Add a new sibling task right after the selected one (inherits its parent) and immediately opens it for naming |
| `A` | Add a new top-level task at the end of the list and open it for naming |
| `s` | Add a subtask under the selected task, defaulting its start date to the parent's |
| `D` | Delete the selected task |
| `Delete` | Clear the constraint in the selected task-table cell (Start Date pin, End Date pin, Duration pin, or all Dependencies); displays `No constraint to clear.` if the cell has no constraint |
| `Enter` | Edit the selected field of the selected task |
| `0`–`9`, `` ` `` | When the Progress cell is focused in normal mode, immediately set progress: `0`→100%, `1`–`9`→10%–90%, `` ` ``→0% |
| `o` | Open the Task Modal for the selected task (only when the task table is focused) |
| `>` | Indent the task by one level — makes it a child of its previous sibling |
| `<` | Unindent the task by one level — promotes it to its parent's level |
| `Shift+K` | Move the task (and its whole subtree) up, skipping over its parent's boundary |
| `Shift+J` | Move the task (and its whole subtree) down |

While editing a field:
- **Name / Assigned To**: free text.
- **Duration**: a number of days, or a number with a `w`/`m`/`y` suffix (weeks/months/years), e.g. `2w` → 14 days. This pins the task's duration constraint; empty clears the pin.
- **Progress**: 0–100 (values above 100 are clamped). When the Progress cell is focused in normal mode, pressing `` ` `` sets 0%, `1`–`9` set 10%–90%, and `0` sets 100%; unchanged values are ignored.
- **Dependencies**: comma-separated task IDs (the short outline IDs shown in the table, e.g. `1a`, `2`). Dependency constraints are cumulative and do not clear a start-date pin; empty clears all dependencies. Invalid IDs are dropped with a status-bar warning.
- **Start Date**: pressing `Enter` opens the Date Picker; `i`/`Tab` in the picker switches to the configured `date_format` (default `%m/%d/%Y`, i.e. `mm/dd/yyyy`) or the literal word `today` (case-insensitive). Sets an exact start-date constraint on any task (including parents); empty clears the pin.
- **End Date**: the Date Picker, or its raw text mode with the configured `date_format` or `today`. Sets an exact end-date constraint on any task; empty clears the pin.
- **Duration**: pins an exact inclusive calendar-day length on any task (including parents); empty clears the pin.
- **Link** (Task Modal only): free-form URI text, trimmed of surrounding whitespace; empty or whitespace-only clears it. No URI scheme validation is performed, and the app does not open links.
- **Comment** (Task Modal only): free-form multi-line text stored verbatim; empty or whitespace-only clears it. `Alt+Enter` or `Ctrl+J` inserts a newline, while plain `Enter` commits and `Esc` cancels.

All page edits are atomic constraint edits validated by the `gantt-scheduling` solver.
Start, end, and duration pins are exact and cumulative: a task may carry several at
once, plus dependencies and a parent, and the solver checks the whole project. If an
edit would make the constraints unsatisfiable or create a dependency/parent cycle, it
is rejected with a `Constraint rejected: ...` message and the previous state is kept.
Clearing a constraint is always accepted.

Task dates are otherwise derived by the solver: `project_start_date` is a hard floor,
tasks without pins are placed by the earliest-feasible (ASAP) projection, a task with
dependencies starts at least the day after its last dependency finishes, and a parent's
span is the earliest child start through the latest child end. Unpinned dates may shift
when another constraint is added. Setting a parent pin constrains that span and moves
flexible children; conflicting pins on children reject the edit.

In the task table, pinned values carry a `*` suffix: a Start Date pin, End Date pin, or
Duration pin. Unmarked Start/End/Duration values are solver-projected, and parent dates
without pins are derived from their children. In normal mode, pressing `Delete` on Start
Date, End Date, Duration, or Dependencies clears that cell's constraint (all
dependencies for the Dependencies cell); Name, Assigned, and Progress cells are not
constraints, and the parent link is removed with `<` instead.

### Task Modal

`o` opens a centered modal for editing all fields of the selected task in one place.
While open it captures all keyboard input: background navigation, global shortcuts
(`Ctrl+s`, undo/redo, `\`, `Tab`, etc.), and `+` are suppressed. Pressing `?` in normal
mode opens the Help Modal over the Task Modal; closing Help returns to the same field.
It shows every
field regardless of column visibility, in this order: Outline ID (read-only), Name,
Assigned To, Start Date, Scheduled Start (read-only), End Date, Scheduled End
(read-only), Duration, Progress, Dependencies, Link, Parent (read-only), and Comment.
All editable fields (including Start/End/Duration on parent tasks) follow the same
constraint semantics as the task table. A blank Start/End/Duration pin displays as
`(auto)`. Comment is always the last field and occupies all remaining modal space as a wrapped
multi-line area; an empty Comment shows just its label. Long Link and Comment text is
word-wrapped to the modal width, preserving explicit line breaks.

| Key | Interaction |
|---|---|
| `o` | Open the Task Modal when the task table is focused and a task is selected |
| `j`/`k`, `↓`/`↑` | Move between editable fields (stops at the first/last; read-only rows are skipped) |
| `Enter` | Open the Date Picker on date fields, or edit the selected text field, then `Enter` again to commit |
| `Alt+Enter` / `Ctrl+J` | Insert a newline while editing Comment (ignored in other fields) |
| `PgUp` / `PgDn` | Scroll the Comment area when Comment is selected in normal mode |
| `?` | Open the Help Modal over the Task Modal |
| `Esc` | Cancel the current field edit; otherwise close the modal |
| `q` | Close the modal (does not quit the app) |
| `Ctrl+w` | Delete the previous word while editing |

Editing uses the same field semantics and validation messages as the task table, with
end-of-buffer editing (typing appends; `Backspace` deletes the previous character,
including a newline in Comment; no cursor movement). While editing Comment, the
Comment viewport auto-follows the end of the text. Invalid input keeps the field in
editing mode so it can be corrected; an unchanged commit does nothing. Each changed
field commits immediately, recalculates the schedule, marks the app dirty, and gets its
own undo snapshot. Closing the modal returns to the task table with the same task
selected and syncs the modal's selected field back to the table when that column is
visible (Link and Comment have no table column, so closing from either selects Name).

## 4. Gantt / Timeline View

| Key | Interaction |
|---|---|
| `t` | Jump the visible Timeline Window to today |
| `H` | Scroll the timeline one day earlier |
| `L` | Scroll the timeline one day later |
| `O` | Toggle highlight mode between **Today** (highlights tasks active today) and **Urgent** (colors tasks yellow→orange the further behind schedule they are) |
| `Z` | Toggle compact timeline: 1 character per day vs. the normal 3 characters per day |

Visual cues you'll see without pressing anything: completed tasks (100%) are dimmed
gray; overdue, incomplete tasks are red; today's column and any project deadline day
are marked in the header.

## 5. Todo Modal

`T` opens the Todo Modal, which overlays the task view. While it is open it captures
all keyboard input: the project/task view cannot be navigated or edited, and global
shortcuts (`Ctrl+s`, undo/redo, `\`, `Tab`/`Shift+Tab`, project/task/timeline keys, and
`+`) are ignored. Pressing `?` in normal mode opens the Help Modal over the Todo Modal;
closing Help returns to the Todo Modal. Only the bindings below plus `Ctrl+f` are
active; `q` closes the modal rather than quitting the app.

| Key | Interaction |
|---|---|
| `T` | Open/close the Todo Modal |
| `q` | Close the Todo Modal (does not quit the app) |
| `j`/`k`, `↓`/`↑` | Move between todo items (or between subtasks, once drilled in) |
| `l` / `→` | Drill into a todo item's subtasks |
| `h` / `←` | Back out of subtasks to the item level |
| `a` | Add a new top-level todo item — **or**, if you're positioned inside a todo's subtasks, insert a new subtask right after the current one |
| `i` | Append a new subtask to the end of the selected todo item's subtask list |
| `Enter` | Edit the selected item's or subtask's text |
| `Space` | Toggle complete. Completing a linked task closes the modal and jumps to that task's Progress field for a quick update; a matching task elsewhere is also located via `sync_project_with_todo_selection`-style lookup |
| `-` | Remove the selected item (or subtask, if drilled in) |
| `Shift+C` | Clear all completed items |
| `?` | Open the Help Modal over the Todo Modal |
| `Esc` | Cancel the current edit (removing a newly-created empty item); otherwise close the Todo Modal |
| `Ctrl+f` | Push the todo list to your phone |

Closing the modal restores the focus area you were in before opening it, except when
completing a linked todo hands off directly to that task's Progress field.

The first 3 undone items are shown bold ("priority"); once all three are done, the
rest un-dim. Any todo item whose text matches a task name gets a highlighted row in
the task table.

**Push to phone**: `Ctrl+f` sends the whole todo list (grouped into Priority / Future /
Done sections with emoji markers) as a push notification to `ntfy.sh`, using a
per-install topic name configured in `config.toml` via `ntfy_topic` (auto-generated
when missing).

## 6. Project Management

gantt-cli manages multiple independent projects, each with its own tasks and dates.

| Key | Interaction |
|---|---|
| `N` | Switch to the next project (skips archived ones unless "show archived" is on) |
| `P` | Switch to the previous project |
| `C` | Create a new empty project and focus its name field (Tasks focus only — inside the todo list, `C` instead clears completed todos) |
| `X` | Archive the current project, or unarchive it if already archived. Archiving auto-advances you to the next non-archived project (unless that would leave none, in which case archived projects are revealed) |
| `Ctrl+b` | Toggle whether archived projects are shown at all |
| `Ctrl+n` | Move the current project forward in the project order |
| `Ctrl+p` | Move the current project backward in the project order |
| `Ctrl+d` | Delete the current project — **press twice** to confirm (any other key cancels); blocked if it's your only project |
| `Ctrl+u` | Restore the most recently deleted project |

## 7. Column Customization

`\` opens a small popup to show/hide task-table columns (Assigned To, Start Date, End
Date, Duration, Progress, Dependencies — Name is always shown).

| Key | Interaction |
|---|---|
| `\` | Open/close the column-visibility popup |
| `j`/`k`, `↓`/`↑` | Move between columns |
| `Space` / `Enter` | Toggle the selected column's visibility |
| `?` | Open the Help Modal over the Column Visibility popup |
| `Esc` / `\` | Close |

## 8. Data, Undo & Session

| Key | Interaction |
|---|---|
| `Ctrl+s` | Save projects and config to disk. If another instance modified the projects file since your last save/load, you're warned and must press `Ctrl+s` again to overwrite |
| `u` | Undo the last change |
| `Ctrl+r` | Redo |
| `q` | Quit — if you have unsaved changes, the first press warns you and a second press discards them (or `Ctrl+s` to save first) |

Undo/redo covers task edits, todo edits, project structure changes, archive/order changes,
and UI settings — it snapshots the entire data set plus deleted-project and config state.

## 9. Help

The Help Modal can be opened from the workspace or over any modal with `?` in normal
mode. While open it takes priority over all other modals and captures all input;
closing it returns to the workspace or underlying modal with its state intact. While
editing text, `?` is inserted as a literal character instead of opening Help.

| Key | Interaction |
|---|---|
| `?` | Open the in-app Help Modal at the top (a condensed version of this guide) |
| `j` / `Down`, `k` / `Up` | Scroll one line down/up |
| `PgDn`, `PgUp` | Scroll one page down/up |
| `g` / `Home`, `G` / `End` | Jump to top/bottom |
| `?` / `Esc` / `q` | Close it (does not quit the app), returning to the underlying modal if any |

## 10. Error Modal

Hard failures inside the running app (rejected constraint edits, invalid field input,
failed saves/switches, failed pushes, scheduling failures) open the Error Modal
immediately over the current view. Warnings, no-op messages, confirmations, and success
messages stay in the Status Bar and do not open it. The Error Modal is the sole channel
for those errors; it leaves the Status Bar message untouched and takes exclusive input
while open.

| Key | Interaction |
|---|---|
| `Esc` / `q` | Close the Error Modal (does not quit the app), returning to the underlying view, field edit, Date Picker, or modal with its state intact |
| `j` / `Down`, `k` / `Up` | Scroll the wrapped message one line down/up when it overflows |
| `PgDn`, `PgUp` | Scroll one page down/up |
| `g` / `Home`, `G` / `End` | Jump to top/bottom |
| `?` | Open the Help Modal over the Error Modal in normal mode; ignored while editing text |
