# Gantt CLI

A terminal workspace for planning project timelines and tracking personal todos. Tasks have dates, hierarchy, dependencies, and progress; todos are separate checklist items that can be linked to tasks by name.

## Language

### Projects and Tasks

**Project**:
A named collection of tasks with its own timeline, optionally archived or deleted. The active project is the one currently displayed.
_Avoid_: Board, workspace

**Task**:
A schedulable unit of work within a project, with a name, assigned person, progress, derived duration, optional scheduling constraints, and optionally a parent task, a link, and a comment.
_Avoid_: Item, issue, ticket, event

**Constraint**:
A user-authored requirement on a task's dates or graph position: a pinned start date, end date, or duration, a dependency, or a parent link. All constraints in a project are cumulative and validated together.
_Avoid_: Rule, condition

**Link**:
An optional external URI attached to a Task for reference, stored as free-form text and distinct from a Dependency. The app stores and displays it but does not open it.
_Avoid_: Dependency, attachment, URL field

**Comment**:
An optional free-form, multi-line note attached to a Task. It is stored verbatim, shown only in the Task Modal, and not in the task table.
_Avoid_: Description, note, details

**Parent Task**:
A task whose start date and end date span its child tasks, from the earliest child start to the latest child end. It may still carry constraints that constrain that span.
_Avoid_: Group, summary task, epic

**Child Task**:
A task nested under a parent task. Creating one from a task is often called a subtask.
_Avoid_: Nested item

**Sibling Task**:
A task sharing the same parent task as another task, including top-level tasks sharing no parent.

**Dependency**:
A prerequisite relationship where one task must finish at least one day before the dependent task starts. It may coexist with pinned dates on the same task; all constraints are checked together.
_Avoid_: Predecessor, blocker (unless naming the other endpoint explicitly), link

**Outline ID**:
The short hierarchical label (for example `1a`) shown in the task table and used when entering dependencies. It is a display reference, not a task's stored identity.
_Avoid_: Task ID, key

**Duration**:
The length of a task in inclusive calendar days: end date minus start date plus one day. A parent task's duration spans its children and may be pinned by a duration constraint.
_Avoid_: Length, effort

**Start Date Constraint**:
An exact start date pinned on a task. It may coexist with other constraints; an edit that leaves the system infeasible is rejected.
_Avoid_: Manual start date, fixed date, override date

**End Date Constraint**:
An exact end date pinned on a task. It is validated together with all other constraints.

**Duration Constraint**:
An exact length in calendar days pinned on a task. It must be a positive whole number of days.

**Derived Field**:
A task field calculated by the solver rather than stored as user-authored input: every task's start date and end date, and the duration derived from them.
_Avoid_: Calculated field, computed field

**Schedule**:
The solver-derived start and end dates of every task: the earliest feasible schedule at or after the project start date. Unpinned dates are a projection that may move when constraints change; edits that admit no solution are rejected.
_Avoid_: Plan, calendar

**Progress**:
The completed percentage of a task, from 0 to 100. A task at 100 is complete.
_Avoid_: Completion, status

**Task Modal**:
The modal view of a single Task's fields for editing that Task in one place, ending with a multi-line Comment area that fills the remaining space. It takes exclusive input while open and closing it returns to the previously selected Task and field in the task table.
_Avoid_: Task panel, task popup, details view

### Todos

**Todo Item**:
A personal checklist entry in the global todo list, with completion state and optional todo subtasks. Todos belong to the workspace, not to a project.
_Avoid_: Task, note

**Todo Subtask**:
A smaller checklist entry nested under a todo item. Todo subtasks are not Project Tasks and have no dates, progress, or dependencies.
_Avoid_: Task, child task

**Todo Modal**:
The modal view of the global todo list that takes exclusive input while open. Closing it returns to the previously focused area of the workspace.
_Avoid_: Todo panel, todo popup

**Linked Task**:
A Task whose name exactly matches a Todo Item, causing the two to be visually associated and navigated together. Linkage is by name, not by identity.
_Avoid_: Assigned task, matched task

**Push Topic**:
The destination topic on ntfy.sh used to send the todo list as a phone notification.
_Avoid_: Channel, topic name

### Timeline and Views

**Workspace Window**:
One of the two side-by-side regions of the workspace: the Tasks Window and the Timeline Window.
_Avoid_: Pane, panel, split

**Tasks Window**:
The left Workspace Window, showing the active project's details and its Task table.
_Avoid_: Task list, task panel, left pane

**Timeline Window**:
The right Workspace Window, showing the Gantt timeline for the active project.
_Avoid_: Gantt pane, chart panel, calendar view

**Timeline Span**:
The visible range of dates in the Timeline Window, positioned by a day offset and adjustable by scrolling.
_Avoid_: Viewport, range, calendar

**Split View**:
The normal workspace layout with both Workspace Windows visible side by side, using either an automatic fit to the Tasks Window content or a stored split ratio.
_Avoid_: Side-by-side mode, normal mode

**Maximized Window**:
A Workspace Window temporarily expanded to fill the workspace above the Status Bar while the other Workspace Window is hidden; leaving maximized restores the previous Split View.
_Avoid_: Fullscreen, zoomed window

**Date Picker**:
A modal grid for choosing a date for a date field. It opens over the current view, takes exclusive input while open, and returns to the field it was opened from on commit or cancel.
_Avoid_: Calendar, date popup, date chooser

**Highlight Mode**:
The rule used to color timeline cells and tasks: Today highlights tasks active on the current date, while Urgent emphasizes tasks that are behind schedule.
_Avoid_: Display mode, urgency mode

**Archived Project**:
A project hidden from normal project cycling unless archived projects are shown. Archiving is reversible.
_Avoid_: Closed project, inactive project

**Deleted Project**:
A project removed from the workspace, with the most recent deletion restorable.
_Avoid_: Trash, removed project

### Appearance

**Theme**:
A named built-in color palette for the interface, selected in the Application Config as `dark` or `light` and intended to match the terminal's own background.
_Avoid_: Skin, color scheme

**Date Format**:
The strftime-style pattern in the Application Config used both to display dates and to accept date input, defaulting to `%m/%d/%Y`.
_Avoid_: Date mask, locale format

**Help Modal**:
The modal view of the keyboard shortcut reference that can be opened over the workspace or over any other modal in normal mode. It takes exclusive input while open, scrolls when its content is taller than the terminal, and closes without quitting the app, returning to the underlying view or modal with its state intact. Opening it always resets the scroll position to the top.
_Avoid_: Help screen, help popup, keymap

**Column Visibility Modal**:
The modal list of optional Task table columns (Assigned To, Start Date, End Date, Duration, Progress, Dependencies) whose visibility can be toggled; Name is always shown. It takes exclusive input while open.
_Avoid_: Column config popup, columns dialog

**Error Modal**:
The modal view shown immediately when a mutation or I/O operation inside the running app is rejected, displaying the error message over the current view. It takes exclusive input while open, closes on `Esc` or `q`, and returns to the underlying view or modal with its state intact. Warnings, no-ops, confirmations, and successes do not open it.
_Avoid_: Error window, error dialog, error popup, toast

**Status Bar**:
The single-line strip at the bottom of the workspace that shows the latest non-error status message, with access to Help in normal mode.
_Avoid_: Footer, status line

### Storage

**Application Config**:
The user-edited settings file that identifies the Projects File and stores workspace preferences and the push topic.
_Avoid_: Settings file, preferences file

**Projects File**:
The data file that stores the projects, the active project index, and the todo list.
_Avoid_: Database, data file
