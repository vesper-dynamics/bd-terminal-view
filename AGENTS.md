# Working on bd-terminal-view

The reusable GPUI terminal, on libghostty-vt and bd-pty.

Follow the [shared rules](../baby-dragon/AGENTS.md). [HANDOFF.md](HANDOFF.md) says what is true now.

**Start in** [src/lib.rs](src/lib.rs), [src/session.rs](src/session.rs) and [tests/vt.rs](tests/vt.rs).

**Rules here**

- Never depend on bd-ember; any GPUI app can embed this.
- Keep FFI in `ghostty-vt-ffi`.
- Refuse OSC 52 clipboard writes silently, and keep scrollback bounded.
