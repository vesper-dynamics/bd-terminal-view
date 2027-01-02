# Changes

## 0.3.0 · Unreleased

Requires bd-theme 0.6 and bd-gui 0.8, whose types appear in this API. Nothing else changed.

## 0.2.0 · Unreleased

One import path, one way to open a terminal and errors that keep their cause. Rendering and input are unchanged. There are no compatibility aliases.

| 0.1 | 0.2 |
| --- | --- |
| Modules `config`, `links`, `palette`, `render`, `session`, `view` | The crate root |
| `TerminalView::new`, `TerminalView::spawn_entity` | `TerminalView::spawn` |
| `apply_settings`, `reset_terminal`, `send_bytes` | `apply_config`, `reset`, `write_bytes` |
| `cwd() -> Option<&PathBuf>` | `working_directory() -> Option<&Path>` |
| `TerminalEvent::CwdChanged` | `TerminalEvent::WorkingDirectoryChanged` |
| `TerminalCore`, `SessionMeta`, `poll_meta` | `TerminalSession`, `SessionState`, `poll_state` |
| `SessionMeta::cwd` | `SessionState::working_directory` |
| `spawn(config, cols, rows, width, height, wakeup)`, `resize(cols, rows, width, height)` | `spawn(config, TerminalSize, wakeup)`, `resize(TerminalSize)` |
| `SessionError::Pty(io::Error)` | `Pty(bd_pty::Error)` or `Reader(io::Error)`, with `source()` |
| `VtTerminal`, key, mouse and scroll types | `ghostty-vt-ffi`, or internal |
| `DetectedLink`, `detect_link_at_col`, `detect_links_in_row` | internal |
