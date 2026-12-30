# bd-terminal-view Handoff

## Verified

- `libghostty-vt 1.1.0` FFI round-trips: 16/256/truecolor, bold/italic/underline/
  strikethrough/inverse, CJK wide characters, combining marks, emoji, resize
  reflow, alternate screen preservation, word/line/all selection, scrollback
  search, bracketed paste (mode 2004), focus reporting (mode 1004), key
  encoding (normal + DECCKM), OSC 0/2/7/8, malformed sequence resilience,
  OSC 52 silent clipboard refusal, bounded scrollback, and real `/bin/sh` PTY I/O.
- Release benchmark (`examples/bench.rs`): 384.8 MiB/s ANSI VT parse,
  316.8 MiB/s Unicode/CJK/emoji parse, 95.3 µs full snapshot, 2.3 µs single-row
  dirty update.

## Unverified / Current Scope Limits

- Kitty graphics protocol image placements are not rendered yet (text/styles/
  hyperlinks/selection/search are implemented).
- Live hardware GPU Vulkan frame-pacing was not measured here; nested Wayland
  visual verification ran on lavapipe software Vulkan (`lvp_icd.json`).
