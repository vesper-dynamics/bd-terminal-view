//! Integration tests for `bd-terminal-view` and `ghostty-vt-ffi`.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use bd_pty::ShellProfile;
use bd_terminal_view::{TerminalConfig, TerminalSession, TerminalSize};
use ghostty_vt_ffi::{
    DirtyKind, KeyCode, KeyInput, Modifiers, RenderSnapshot, Rgb, ViewportScroll, VtTerminal,
    runtime_version,
};

#[test]
fn runtime_version_is_1_1_or_newer() {
    let ver = runtime_version().expect("libghostty-vt version");
    assert_eq!(ver.major, 1);
    assert!(ver.minor >= 1, "expected >= 1.1, got {ver:?}");
}

#[test]
fn colors_styles_and_batched_runs() {
    let mut vt = VtTerminal::new(80, 24, 1000).expect("new vt");
    let mut snap = RenderSnapshot::default();
    vt.write_vt(
        b"\x1b[1;3;4;38;2;250;120;60;48;2;20;30;40mEmber\x1b[0m \x1b[7mInv\x1b[0m \x1b[9mStrike\x1b[0m",
    );
    let dirty = vt.update_render_snapshot(&mut snap).expect("snapshot");
    assert_ne!(dirty, DirtyKind::None);
    let row0 = &snap.lines[0];
    assert!(row0.plain_text.starts_with("Ember Inv Strike"));
    assert!(
        row0.bg_runs
            .iter()
            .any(|r| r.start_col == 0 && r.cols == 5 && r.color == Rgb::new(20, 30, 40)),
        "expected truecolor background run, got {:?}",
        row0.bg_runs
    );
    let ember_span = row0
        .text_spans
        .iter()
        .find(|s| s.text == "Ember")
        .expect("Ember span");
    assert_eq!(ember_span.fg, Rgb::new(250, 120, 60));
    assert!(ember_span.flags.bold);
    assert!(ember_span.flags.italic);
    assert_ne!(ember_span.flags.underline, 0);

    let strike_span = row0
        .text_spans
        .iter()
        .find(|s| s.text == "Strike")
        .expect("Strike span");
    assert!(strike_span.flags.strikethrough);
}

#[test]
fn unicode_wide_combining_and_emoji() {
    let mut vt = VtTerminal::new(80, 24, 1000).expect("new vt");
    let mut snap = RenderSnapshot::default();
    vt.write_vt("Hello 世界 e\u{0301} 🔥\r\n".as_bytes());
    vt.update_render_snapshot(&mut snap).expect("snapshot");
    let text = &snap.lines[0].plain_text;
    assert!(text.contains("世界"), "missing CJK: {text:?}");
    assert!(
        text.contains("e\u{0301}"),
        "missing combining mark: {text:?}"
    );
    assert!(text.contains('🔥'), "missing emoji: {text:?}");
}

#[test]
fn resize_reflows_primary_screen_and_preserves_alt_screen() {
    let mut vt = VtTerminal::new(20, 5, 1000).expect("new vt");
    vt.write_vt(b"0123456789abcdefghijKLMNO");
    vt.resize(10, 5, 8, 16).expect("resize narrower");
    let text = vt.plain_text();
    assert!(text.contains("0123456789"));
    assert!(text.contains("KLMNO"));

    // Alternate screen switch and restore.
    assert!(!vt.is_alternate_screen());
    vt.write_vt(b"\x1b[?1049hALT_CONTENT");
    assert!(vt.is_alternate_screen());
    assert!(vt.plain_text().contains("ALT_CONTENT"));
    vt.write_vt(b"\x1b[?1049l");
    assert!(!vt.is_alternate_screen());
    assert!(!vt.plain_text().contains("ALT_CONTENT"));
    assert!(vt.plain_text().contains("0123456789"));
}

#[test]
fn selection_and_scrollback_search() {
    let mut vt = VtTerminal::new(40, 5, 1000).expect("new vt");
    for i in 0..30 {
        let line = format!("line-{i:02} needle-token value\r\n");
        vt.write_vt(line.as_bytes());
    }
    let state = vt.set_search_query("needle-token");
    assert_eq!(state.total_matches, 30);
    assert_eq!(state.selected_index, Some(0));

    let next = vt.search_next();
    assert_eq!(next.selected_index, Some(1));
    let prev = vt.search_prev();
    assert_eq!(prev.selected_index, Some(0));

    // Word selection on visible line.
    vt.scroll_viewport(ViewportScroll::Bottom);
    assert!(vt.select_word_at(0, 0));
    let selected = vt.selected_text().unwrap_or_default();
    assert!(!selected.is_empty());

    assert!(vt.select_all());
    let all = vt.selected_text().unwrap_or_default();
    assert!(all.contains("line-00"));
    assert!(all.contains("line-29"));
}

#[test]
fn bracketed_paste_focus_and_key_encoding() {
    let mut vt = VtTerminal::new(80, 24, 1000).expect("new vt");

    // Normal paste replaces newline with CR and strips ESC.
    let plain = vt.encode_paste("echo hi\n\x1b[31m");
    assert!(!plain.starts_with(b"\x1b[200~"));
    assert!(plain.contains(&b'\r'));
    assert!(!plain.contains(&0x1b));

    // Enable bracketed paste (DEC mode 2004).
    vt.write_vt(b"\x1b[?2004h");
    let bracketed = vt.encode_paste("echo hi\n");
    assert!(bracketed.starts_with(b"\x1b[200~"));
    assert!(bracketed.ends_with(b"\x1b[201~"));

    // Focus reporting (DEC mode 1004).
    assert!(vt.encode_focus(true).is_empty());
    vt.write_vt(b"\x1b[?1004h");
    assert_eq!(vt.encode_focus(true), b"\x1b[I");
    assert_eq!(vt.encode_focus(false), b"\x1b[O");

    // Key encoding: Ctrl+C -> ETX (0x03); Up arrow normal vs DECCKM application mode.
    let ctrl_c = vt.encode_key(KeyInput {
        key: KeyCode::Letter('c'),
        mods: Modifiers {
            ctrl: true,
            ..Default::default()
        },
        text: None,
        unshifted: Some('c'),
        repeat: false,
    });
    assert_eq!(ctrl_c, b"\x03");

    let up_normal = vt.encode_key(KeyInput {
        key: KeyCode::Up,
        mods: Modifiers::default(),
        text: None,
        unshifted: None,
        repeat: false,
    });
    assert_eq!(up_normal, b"\x1b[A");

    vt.write_vt(b"\x1b[?1h");
    let up_app = vt.encode_key(KeyInput {
        key: KeyCode::Up,
        mods: Modifiers::default(),
        text: None,
        unshifted: None,
        repeat: false,
    });
    assert_eq!(up_app, b"\x1bOA");
}

#[test]
fn osc_metadata_hyperlinks_malformed_sequences_and_osc52_refusal() {
    let mut vt = VtTerminal::new(80, 24, 500).expect("new vt");
    let eff = vt.write_vt(
        b"\x1b]2;Ember Test\x07\x1b]7;file://localhost/tmp/ember%20dir\x07\x1b]8;;https://vesper.example/docs\x1b\\docs\x1b]8;;\x1b\\",
    );
    assert_eq!(eff.title.as_deref(), Some("Ember Test"));
    assert_eq!(eff.pwd.as_deref(), Some("/tmp/ember dir"));
    assert_eq!(
        vt.hyperlink_at(1, 0).as_deref(),
        Some("https://vesper.example/docs")
    );

    // Malformed / hostile escape sequences and OSC 52 clipboard read/write attempts.
    let hostile =
        b"\x1b]52;c;?\x07\x1b]52;c;c2VjcmV0\x07\x1b[999999999;999999999H\x1bP$q\x1b\\\xff\xfe\x00OK";
    let eff2 = vt.write_vt(hostile);
    // OSC 52 must never trigger a clipboard reply back to the PTY.
    assert!(
        !eff2.pty_replies.windows(3).any(|w| w == b"52;"),
        "OSC 52 must not reply with clipboard data: {:?}",
        eff2.pty_replies
    );
    assert!(vt.plain_text().contains("OK"));

    // Bounded scrollback under rapid output.
    let line = b"rapid-scrollback-output-line-0123456789\r\n";
    for _ in 0..5_000 {
        vt.write_vt(line);
    }
    let sb = vt.scrollbar();
    assert!(
        sb.total <= 600,
        "scrollback should stay bounded near limit 500, got {}",
        sb.total
    );
}

#[test]
fn real_pty_session_round_trip() {
    let cfg = TerminalConfig {
        shell: ShellProfile::Command {
            program: "/bin/sh".into(),
            args: vec![
                "-c".into(),
                "printf 'PTY_READY\\n'; read line; printf 'ECHO:%s\\n' \"$line\"".into(),
            ],
        },
        ..Default::default()
    };
    let woke = Arc::new(AtomicBool::new(false));
    let woke_cb = Arc::clone(&woke);
    let mut session = TerminalSession::spawn(
        &cfg,
        TerminalSize {
            cols: 80,
            rows: 24,
            cell_width: 8,
            cell_height: 16,
        },
        Arc::new(move || {
            woke_cb.store(true, Ordering::Release);
        }),
    )
    .expect("spawn session");

    let mut snap = RenderSnapshot::default();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut ready = false;
    while Instant::now() < deadline {
        session.sync_snapshot(&mut snap);
        if snap
            .lines
            .iter()
            .any(|l| l.plain_text.contains("PTY_READY"))
        {
            ready = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(ready, "timed out waiting for PTY_READY");

    session.write_bytes(b"hello_ember\n");
    let mut echoed = false;
    let deadline2 = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline2 {
        session.sync_snapshot(&mut snap);
        if snap
            .lines
            .iter()
            .any(|l| l.plain_text.contains("ECHO:hello_ember"))
        {
            echoed = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(echoed, "timed out waiting for ECHO:hello_ember");

    let deadline3 = Instant::now() + Duration::from_secs(5);
    let mut exited = false;
    while Instant::now() < deadline3 {
        if let Some(st) = session.poll_state().exit_status {
            assert_eq!(st.code, Some(0));
            exited = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(exited, "child process did not exit cleanly");
}
