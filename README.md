# bd-terminal-view

Reusable, GPU-rendered GPUI terminal component backed by `libghostty-vt` 1.1.0
and `bd-pty`.

`bd-terminal-view` is designed to be embedded directly inside **Ember**
(`bd-ember`), **Synweft**, or any other GPUI application without importing
`bd-ember`.

## Embedding Without Ember

```rust
use bd_terminal_view::{TerminalConfig, TerminalView};
use bd_gui::ui::Focusable;

// Inside a GPUI window callback:
let terminal = TerminalView::spawn(TerminalConfig::default(), cx)?;
terminal.read(cx).focus_handle(cx).focus(window, cx);
```

`TerminalView` emits `TerminalEvent` for title, directory, bell, exit, link and
search changes. Dropping it ends the shell's process group. `apply_config`
updates appearance, bell and scrollback settings on a running view.
`TerminalSession` is the same terminal without a window.

See [examples/embed.rs](examples/embed.rs) for a complete standalone host.

## Architecture

- **`ghostty-vt-ffi/`**: narrow audited C ABI wrapper around public
  `libghostty-vt` 1.1.0 (`/usr/include/ghostty/vt/*.h`). Verifies runtime
  version `1.1+`, owns all C handles via RAII `Drop` in reverse dependency
  order, and intentionally omits `CLIPBOARD_READ`/`CLIPBOARD_WRITE` callbacks
  so OSC 52 / OSC 5522 escape sequences cannot silently access the host clipboard.
- **`bd-terminal-view`** (`#![forbid(unsafe_code)]`):
  - `src/session.rs`: background `bd-pty` reader thread with coalesced redraws.
  - `src/render.rs`: batched GPUI canvas renderer (merged background quads,
    retained per-row `ShapedLine` cache keyed by dirty row generation, cursor,
    selection/search highlights, scrollback thumb, visual bell flash).
  - `src/view.rs`: GPUI `TerminalView` entity (keyboard encoding via
    `ghostty_key_encoder`, SGR mouse reporting + local single/double/triple
    click selection, Shift+PageUp/PageDown/Home/End scrollback, explicit
    `Ctrl+Shift+C`/`V` clipboard, explicit `Ctrl+Click` link emission).

## Measured Performance (`cargo run --release --example bench --locked`)

Measured on a 120×40 grid (4,800 cells) against `libghostty-vt 1.1.0`:

| Workload | Measured Result |
| --- | --- |
| Dense ANSI truecolor VT parse (3.96 MiB) | **384.8 MiB/s** (10.29 ms) |
| Unicode / CJK / combining / emoji VT parse | **316.8 MiB/s** |
| Full-screen 120×40 `RenderSnapshot` update | **95.3 µs/frame** |
| Single-row dirty `RenderSnapshot` update | **2.3 µs/frame** |

## Verification

```bash
./scripts/check
cargo run --release --example bench --locked
```
