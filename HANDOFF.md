# bd-terminal-view · handoff

Updated 2026-12-31.

## True now

- Colors, styles, wide text, links, selection, search, resize reflow, alternate
  screen, bracketed paste and focus reports.
- Redraws only changed rows; `examples/bench.rs` measures it.

## Broken or untested

- Kitty graphics are not drawn.
- Frame pacing on a real graphics card is unmeasured.

## Next

- Measure frame pacing in Ember on the real desktop.
