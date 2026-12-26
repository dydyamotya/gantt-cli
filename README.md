# gantt-cli

A terminal user interface (TUI) application for visualizing and managing Gantt charts directly from your command line. Built with Rust using ratatui, this tool provides a lightweight yet powerful way to keep track of project timelines and task dependencies without leaving your terminal.

![gantt_cli](https://github.com/user-attachments/assets/8da888dc-7225-4ffb-a8e2-e09bd414bb67)

## Features

- **Interactive Gantt Chart Display**: View tasks and their durations in a clear, interactive timeline
- **Hierarchical Tasks**: Create parent tasks with subtasks for better organization
- **Dependency Tracking**: Define task dependencies with automatic schedule calculation using topological sort
- **Multiple Projects**: Manage multiple projects with easy switching between them
- **Todo List**: Built-in personal todo list with completion tracking
- **Undo/Redo**: Full state history with undo (u) and redo (Ctrl+r) support
- **Details View**: Expand tasks to view and edit detailed descriptions
- **Urgent Task Highlighting**: Toggle urgent view mode with color intensity based on task urgency
- **Push Notifications**: Send todo items to your phone via [ntfy.sh](https://ntfy.sh)
- **Keyboard-driven Interface**: Efficient vim-style navigation and interaction

## Installation

Download the binary for your platform from the [Releases](https://github.com/nickschu/gantt-cli/releases) page, make it executable, and run it.

```bash
chmod +x gantt-cli
./gantt-cli
```

## Keybindings

Press `?` in the application to see the full help screen.

### Navigation
| Key | Action |
|-----|--------|
| `j/k` or `Up/Down` | Move up/down |
| `h/l` or `Left/Right` | Move left/right (fields) |
| `Tab/Shift+Tab` | Switch focus areas |
| `g/G` | Go to top/bottom |

### Editing
| Key | Action |
|-----|--------|
| `Enter` | Save edited value |
| `Esc` | Cancel editing |
| `Backspace` | Delete previous character |
| `Ctrl+w` | Delete previous word |

### Task Operations
| Key | Action |
|-----|--------|
| `a` | Add sibling task |
| `A` | Add top-level task |
| `s` | Add subtask |
| `D` | Delete task |
| `Enter` | Edit selected field |
| `o` | Open Task Modal to edit all task fields |
| `> / <` | Indent/unindent task |
| `K/J` | Move task up/down |

### Todo List
| Key | Action |
|-----|--------|
| `T` | Open/close the Todo Modal (captures all input while open) |
| `+` | Add selected task to todo (outside the modal) |
| `-` | Remove todo item or subtask (inside the modal) |
| `Space` | Toggle todo complete |
| `Shift+C` | Clear completed todos |
| `Esc` | Cancel editing, or close the Todo Modal |
| `q` | Close the Todo Modal (does not quit the app) |
| `Ctrl+f` | Push todo list to phone (ntfy) |

### Timeline
| Key | Action |
|-----|--------|
| `H/L` | Move timeline left/right |
| `t` | Jump to today |
| `O` | Toggle highlight mode (today/urgent) |
| `Z` | Toggle compact timeline (1 char/day) |

### Window Layout
| Key | Action |
|-----|--------|
| `[ / ]` | Shrink/grow Tasks Window by 5% |
| `{ / }` | Maximize/restore Tasks/Timeline Window |
| `=` | Reset split to auto-fit |

### Project Management
| Key | Action |
|-----|--------|
| `N/P` | Next/previous project |
| `C` | Create new project |
| `Ctrl+d` | Delete project (press twice to confirm) |
| `Ctrl+u` | Restore deleted project |
| `Ctrl+n/Ctrl+p` | Move project order |

### General
| Key | Action |
|-----|--------|
| `Ctrl+s` | Save all projects |
| `u / Ctrl+r` | Undo / Redo |
| `Ctrl+f` | Push todo to phone (ntfy) |
| `?` | Toggle help screen |
| `q` | Quit |

## Data Storage

Application settings live in `~/.config/gantt-cli/config.toml` (`%APPDATA%\gantt-cli\config.toml` on Windows). It contains the absolute path to the projects file, plus optional settings:

```toml
projects_file = "/home/you/.config/gantt-cli/projects.json"
ntfy_topic = "gantt-cli-123456"
compact_timeline = false
show_archived = false
theme = "dark"
date_format = "%m/%d/%Y"
week_start = "monday"
# tasks_window_percent = 45

[column_visibility]
assigned_to = true
start_date = true
end_date = true
duration = true
progress = true
dependencies = true
```

Only `projects_file` is required; the other keys are optional and default to the values shown. `tasks_window_percent` is an optional integer from 1 to 99 for the Tasks Window's share of the workspace; omit it (or press `=` to reset) to auto-fit the task table. `theme` accepts `"dark"` or `"light"` and assumes your terminal background matches the chosen theme. `date_format` is a `chrono` strftime pattern that must include a year specifier (`%Y` or `%y`) and describe a complete date; it controls both how dates are displayed and how they are entered in date fields. `week_start` chooses the first weekday in the Date Picker grid: `"monday"` (default), `"sunday"`, or `"saturday"` (case-insensitive). Pressing `Enter` on a date field opens the Date Picker (`hjkl` day/week, `H/L` month, `K/J` year, `t` today, `Enter` pick, `i`/`Tab` text mode, `Esc`/`q` cancel). The config file is hand-edited (missing config is created with defaults). Project and todo data live in the file pointed to by `projects_file`, defaulting to `~/.config/gantt-cli/projects.json`.

## Roadmap
- [ ] Enable cloud backup and sync
- [ ] Enable collaboration

## Contributing

Contributions are welcome! Feel free to open issues or submit pull requests.

## License

This project is licensed under the [MIT License](https://opensource.org/licenses/MIT).
