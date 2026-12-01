//! Spike: render a mock task-graph view headlessly and write it to a PNG.

use std::sync::Arc;

use gpui::{
    AppContext as _, Context, HeadlessAppContext, IntoElement, ParentElement as _, Render,
    Styled as _, Window, div, px, rgb, size,
};

struct Task {
    id: &'static str,
    state: &'static str,
}

struct Lane {
    plan: &'static str,
    tasks: Vec<Task>,
}

struct Board {
    lanes: Vec<Lane>,
}

fn state_colour(state: &str) -> u32 {
    match state {
        "done" => 0x002f_7d4f,
        "claimed" => 0x00b7_791f,
        "ready" => 0x002b_6cb0,
        _ => 0x004a_5568,
    }
}

impl Render for Board {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let lanes = self.lanes.iter().map(|lane| {
            let cards = lane.tasks.iter().map(|task| {
                div()
                    .flex()
                    .flex_col()
                    .p_2()
                    .rounded_md()
                    .bg(rgb(0x001f_2430))
                    .border_l_4()
                    .border_color(rgb(state_colour(task.state)))
                    .child(div().text_sm().text_color(rgb(0x00e2_e8f0)).child(task.id))
                    .child(div().text_xs().text_color(rgb(0x00a0_aec0)).child(task.state))
            });
            div()
                .flex()
                .flex_col()
                .gap_2()
                .w(px(260.0))
                .p_3()
                .rounded_lg()
                .bg(rgb(0x0016_1a22))
                .child(div().text_color(rgb(0x00f7_fafc)).child(lane.plan))
                .children(cards)
        });
        div().flex().flex_row().gap_4().p_4().size_full().bg(rgb(0x000d_1017)).children(lanes)
    }
}

fn board() -> Board {
    let task = |id, state| Task { id, state };
    Board {
        lanes: vec![
            Lane {
                plan: "strict-rust",
                tasks: vec![
                    task("rustfmt-nightly", "claimed"),
                    task("lints-shadowing-visibility", "claimed"),
                    task("lints-paths-docs", "blocked"),
                ],
            },
            Lane {
                plan: "guardrails",
                tasks: vec![task("float-eq-in-eq-fn", "done"), task("usize-alias", "blocked")],
            },
            Lane { plan: "m0-advection", tasks: vec![task("m0-scaffold", "blocked")] },
        ],
    }
}

fn main() -> anyhow::Result<()> {
    let output = std::env::args().nth(1).unwrap_or_else(|| "taskui.png".to_owned());
    // Linux's headless platform has no real text system: it lays out text but draws no glyphs.
    #[cfg(target_os = "linux")]
    let text_system: Arc<dyn gpui::PlatformTextSystem> =
        Arc::new(gpui_wgpu::CosmicTextSystem::new("DejaVu Sans"));
    #[cfg(not(target_os = "linux"))]
    let text_system = gpui_platform::current_platform(true).text_system();
    let mut cx = HeadlessAppContext::with_platform(text_system, Arc::new(()), || {
        gpui_platform::current_headless_renderer()
    });
    let window = cx.open_window(size(px(900.0), px(320.0)), |_, cx| cx.new(|_| board()))?;
    cx.run_until_parked();
    let image = cx.capture_screenshot(window.into())?;
    image.save(&output)?;
    println!("wrote {output} ({}x{})", image.width(), image.height());
    Ok(())
}
