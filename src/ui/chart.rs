use std::time::Duration;

use gpui::{prelude::*, *};
use gpui_component::{
    ActiveTheme,
    plot::label::{PlotLabel, TEXT_SIZE, Text},
};

use super::scale::dp_px;
use crate::state::{History, Metric, Scale, WINDOW};

// Pixels at 100%.
/// Room for the numbers left of the plot and the times below it.
const LEFT: f32 = 36.;
const BOTTOM: f32 = 16.;
const TOP: f32 = 6.;

/// Draws a history by time, with nothing where readings are missing.
pub fn chart(
    metric: Metric,
    spoken: String,
    history: Option<&History>,
    now: Duration,
    cx: &App,
) -> impl IntoElement {
    let window = WINDOW.as_secs_f64();
    let runs = history.map(|h| h.runs(now)).unwrap_or_default();
    let shown = runs.iter().flatten().filter(|(age, _)| *age <= window).map(|&(_, v)| v);
    let scale = Scale::fit(shown, metric.step());
    let theme = cx.theme();
    let (line, grid, text) = (theme.chart_2, theme.chart_grid, theme.muted_foreground);

    let draw = canvas(
        |_, _, _| (),
        move |bounds, _, window_, cx| {
            let one = dp_px(1., window_);
            let px = |size: f32| one * size;
            let plot = Bounds::from_corners(
                bounds.origin + point(px(LEFT), px(TOP)),
                bounds.bottom_right() - point(px(1.), px(BOTTOM)),
            );
            let x = |age: f64| plot.right() - plot.size.width * (age / window) as f32;
            let y = |value: f64| plot.bottom() - plot.size.height * scale.place(value) as f32;

            let mut labels = vec![];
            for tick in scale.labels((plot.size.height / one).into()) {
                let at = point(plot.left(), y(tick));
                window_.paint_quad(fill(Bounds::new(at, size(plot.size.width, px(1.))), grid));
                let origin = at - bounds.origin - point(px(6.), px(TEXT_SIZE * 0.7));
                labels.push(
                    Text::new(tick.to_string(), origin, text)
                        .font_size(px(TEXT_SIZE))
                        .align(TextAlign::Right),
                );
            }
            let below = plot.bottom() - bounds.origin.y + px(4.);
            let mid = WINDOW.as_secs() / 2;
            for (age, label, align) in [
                (window, format!("{} s ago", mid * 2), TextAlign::Left),
                (window / 2., format!("{mid} s ago"), TextAlign::Center),
                (0., "now".into(), TextAlign::Right),
            ] {
                let origin = point(x(age) - bounds.origin.x, below);
                labels.push(Text::new(label, origin, text).font_size(px(TEXT_SIZE)).align(align));
            }
            PlotLabel::new(labels).paint(&bounds, window_, cx);

            // The top and bottom keep room for the width of the line.
            let mask = Bounds::from_corners(
                plot.origin - point(px(0.), px(2.)),
                plot.bottom_right() + point(px(1.), px(2.)),
            );
            window_.with_content_mask(Some(ContentMask { bounds: mask }), |window_| {
                for run in &runs {
                    let points: Vec<_> = run.iter().map(|&(age, v)| point(x(age), y(v))).collect();
                    paint_run(&points, line, window_);
                }
            });
        },
    );
    div()
        .id(metric.label())
        .role(Role::Image)
        .aria_label(spoken)
        .size_full()
        .child(draw.size_full())
}

fn paint_run(points: &[Point<Pixels>], color: Hsla, window: &mut Window) {
    if let [point] = points {
        // A line needs two points.
        let side = dp_px(3., window);
        let dot = Bounds::centered_at(*point, size(side, side));
        window.paint_quad(fill(dot, color).corner_radii(side / 2.));
        return;
    }
    let mut line = PathBuilder::stroke(dp_px(1.5, window));
    line.add_polygon(points, false);
    if let Ok(path) = line.build() {
        window.paint_path(path, color);
    }
}
