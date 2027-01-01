//! Minimal standalone example demonstrating how another GPUI application
//! (such as Synweft) can embed `bd-terminal-view` without importing `bd-ember`.

use bd_gui::{
    prelude::*,
    ui::{
        App, AppContext, Bounds, Context, Entity, Focusable, IntoElement, Render, Window,
        WindowBounds, WindowOptions, div, px, size,
    },
};
use bd_terminal_view::{TerminalConfig, TerminalView};

struct EmbeddedHost {
    terminal: Entity<TerminalView>,
}

impl Render for EmbeddedHost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.terminal.clone())
    }
}

fn main() {
    bd_gui::application().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(900.0), px(560.0)), cx);
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |window, cx| {
                let terminal = match TerminalView::spawn_entity(TerminalConfig::default(), cx) {
                    Ok(entity) => entity,
                    Err(err) => {
                        eprintln!("failed to spawn terminal view: {err}");
                        std::process::exit(1);
                    }
                };
                let focus = terminal.read(cx).focus_handle(cx);
                focus.focus(window, cx);
                cx.new(|_| EmbeddedHost { terminal })
            },
        );
        cx.spawn(async move |cx| {
            let _ = opened.await;
            cx.update(|cx| cx.activate(true));
        })
        .detach();
    });
}
