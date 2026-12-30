//! Real benchmark for `bd-terminal-view` VT parsing throughput and
//! incremental `RenderSnapshot` update latency.

use std::time::Instant;

use bd_terminal_view::{RenderSnapshot, VtTerminal};

fn main() {
    let Ok(mut vt) = VtTerminal::new(120, 40, 10_000) else {
        eprintln!("failed to initialize libghostty-vt");
        std::process::exit(1);
    };
    let mut snap = RenderSnapshot::default();

    // Workload 1: Dense ANSI truecolor + styled output (4 MiB).
    let mut ansi_chunk = Vec::new();
    for i in 0..1000 {
        let line = format!(
            "\x1b[1;38;2;{};{};{}m{:06}\x1b[0m \x1b[38;5;{}mstatus=ok\x1b[0m payload=alpha-beta-gamma-0123456789\r\n",
            (i * 37) % 256,
            (i * 73) % 256,
            (i * 113) % 256,
            i,
            (i % 216) + 16
        );
        ansi_chunk.extend_from_slice(line.as_bytes());
    }
    let repeats = (4 * 1024 * 1024) / ansi_chunk.len().max(1);
    let total_bytes = ansi_chunk.len() * repeats;

    let t0 = Instant::now();
    for _ in 0..repeats {
        vt.write_vt(&ansi_chunk);
    }
    let parse_elapsed = t0.elapsed();
    let mib = total_bytes as f64 / (1024.0 * 1024.0);
    let mib_per_sec = mib / parse_elapsed.as_secs_f64();

    // Workload 2: Full viewport snapshot extraction (120x40 = 4,800 cells).
    let frames_full = 200u32;
    let t1 = Instant::now();
    for i in 0..frames_full {
        let msg = format!("\x1b[H\x1b[2JFrame {i} \x1b[32mfull redraw\x1b[0m\r\n");
        vt.write_vt(msg.as_bytes());
        vt.write_vt(&ansi_chunk[..ansi_chunk.len().min(3200)]);
        let _ = vt.update_render_snapshot(&mut snap);
    }
    let full_us = t1.elapsed().as_micros() as f64 / f64::from(frames_full);

    // Workload 3: Partial dirty-row update (single status line updated per frame).
    let _ = vt.update_render_snapshot(&mut snap);
    let frames_partial = 1000u32;
    let t2 = Instant::now();
    for i in 0..frames_partial {
        let msg = format!("\x1b[1;1H\x1b[2K\x1b[36mstatus tick {i:06}\x1b[0m");
        vt.write_vt(msg.as_bytes());
        let _ = vt.update_render_snapshot(&mut snap);
    }
    let partial_us = t2.elapsed().as_micros() as f64 / f64::from(frames_partial);

    // Workload 4: Unicode / CJK / Emoji throughput (1 MiB).
    let uni_line = "Ember 终端テスト e\u{0301} 🚀 status=ok 0123456789\r\n".as_bytes();
    let uni_iters = (1024 * 1024) / uni_line.len();
    let t3 = Instant::now();
    for _ in 0..uni_iters {
        vt.write_vt(uni_line);
    }
    let _ = vt.update_render_snapshot(&mut snap);
    let uni_elapsed = t3.elapsed();
    let uni_mib_s =
        (uni_line.len() * uni_iters) as f64 / (1024.0 * 1024.0) / uni_elapsed.as_secs_f64();

    println!("bd-terminal-view benchmark (120x40 grid, release build recommended):");
    println!(
        "  ANSI truecolor VT parse:  {mib_per_sec:7.1} MiB/s ({mib:.2} MiB in {parse_elapsed:.2?})"
    );
    println!("  Unicode/CJK/Emoji parse:  {uni_mib_s:7.1} MiB/s");
    println!("  Full-screen snapshot:     {full_us:7.1} us/frame ({frames_full} frames)");
    println!("  Single-row dirty update:  {partial_us:7.1} us/frame ({frames_partial} frames)");
}
