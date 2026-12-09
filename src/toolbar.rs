use zgx::compose::prelude::*;
use zgx::reactive::Signal;
use zgx::scene::Color;
use zgx::theme::Themed;

use crate::controls::button;
use crate::icons::{Icon, icon};
use crate::theme;
use crate::xlsx::paint::hex;

pub const FONTS: [&str; 12] = [
    "Aptos", "Arial", "Calibri", "Cambria", "Consolas", "Courier New", "Georgia", "Segoe UI", "Tahoma", "Times New Roman",
    "Trebuchet MS", "Verdana",
];
pub const SIZES: [f64; 16] = [8., 9., 10., 11., 12., 14., 16., 18., 20., 22., 24., 28., 36., 48., 60., 72.];
pub const SWATCHES: &[&[&str]] = &[
    &["#000000", "#434343", "#666666", "#999999", "#b7b7b7", "#cccccc", "#d9d9d9", "#efefef", "#f3f3f3", "#ffffff"],
    &["#980000", "#ff0000", "#ff9900", "#ffff00", "#00ff00", "#00ffff", "#4a86e8", "#0000ff", "#9900ff", "#ff00ff"],
    &["#f4cccc", "#fce5cd", "#fff2cc", "#d9ead3", "#d0e0e3", "#c9daf8", "#cfe2f3", "#d9d2e9", "#ead1dc", "#e6b8af"],
    &["#ea9999", "#f9cb9c", "#ffe599", "#b6d7a8", "#a2c4c9", "#a4c2f4", "#9fc5e8", "#b4a7d6", "#d5a6bd", "#dd7e6b"],
    &["#cc0000", "#e69138", "#f1c232", "#6aa84f", "#45818e", "#3c78d8", "#3d85c6", "#674ea7", "#a64d79", "#a61c00"],
];

pub fn divider() -> View {
    div().w(1.).h(20.).mx(4.).bg(theme::hairline())
}

pub fn tool(label: &str, glyph: Icon, on: impl Fn() -> bool + 'static, act: impl Fn() + 'static) -> View {
    let lit = std::rc::Rc::new(on);
    let (fill, ink) = (lit.clone(), lit);
    button()
        .child(row().items_center().justify_center().w_full().h_full().child(icon(glyph, 16.)).reactive_style(move || {
            Styles::new().text_color(if ink() { theme::accent() } else { theme::ink() })
        }))
        .w(28.)
        .h(28.)
        .p(0.)
        .rounded(4.)
        .border(0.)
        .reactive_style(move || {
            let bg: Themed<Color> = if fill() { theme::accent_soft().into() } else { rgba(0).into() };
            Styles::new().bg(bg)
        })
        .hover(|s| s.bg(theme::hover()))
        .active(|s| s.bg(theme::press()))
        .on_click(act)
        .tooltip(label)
}

pub fn select_trigger(width: f32, value: impl FnMut() -> String + 'static) -> View {
    button()
        .child(
            row()
                .w_full()
                .items_center()
                .gap(4.)
                .child(text_signal(value).text_size(13.).text_color(theme::ink()).grow().min_w(0.).truncate())
                .child(div().text_color(theme::muted()).child(icon(Icon::ChevronDown, 14.))),
        )
        .w(width)
        .h(28.)
        .px(8.)
        .rounded(4.)
        .bg(theme::paper())
        .border(1.)
        .border_color(theme::hairline())
        .hover(|s| s.bg(theme::hover()))
}

pub fn picker(label: &'static str, trigger: View, items: Vec<View>) -> View {
    component(move |cx| menu(label, cx.state(false), trigger.tooltip(label)).children(items))
}

fn swatch(color: &'static str, picked: impl Fn() -> bool + 'static, choose: impl Fn() + 'static) -> View {
    button()
        .w(18.)
        .h(18.)
        .p(0.)
        .rounded(3.)
        .bg(hex(color).unwrap_or(rgb(0)))
        .border(1.)
        .reactive_style(move || {
            if picked() { Styles::new().border(2.).border_color(theme::accent()) } else { Styles::new().border(1.).border_color(theme::hairline()) }
        })
        .on_click(choose)
        .tooltip(color.to_uppercase())
}

pub fn color_picker(
    label: &'static str,
    glyph: Icon,
    reset: &'static str,
    palette: &'static [&'static [&'static str]],
    current: impl Fn() -> Option<String> + Clone + 'static,
    apply: impl Fn(Option<&str>) + Clone + 'static,
) -> View {
    component(move |cx| color_panel(label, glyph, reset, palette, current, apply, cx.state(false)))
}

fn color_panel(
    label: &'static str,
    glyph: Icon,
    reset: &'static str,
    palette: &'static [&'static [&'static str]],
    current: impl Fn() -> Option<String> + Clone + 'static,
    apply: impl Fn(Option<&str>) + Clone + 'static,
    open: Signal<bool>,
) -> View {
    let bar = {
        let current = current.clone();
        div().w(16.).h(3.).rounded(1.).border(1.).border_color(theme::hairline()).reactive_style(move || {
            let color = current().and_then(|c| hex(&c));
            Styles::new().bg(color.unwrap_or(rgba(0)))
        })
    };
    let trigger = {
        let open = open.clone();
        button()
            .child(
                row()
                    .items_center()
                    .gap(2.)
                    .h_full()
                    .child(column().items_center().gap(1.).text_color(theme::ink()).child(icon(glyph, 14.)).child(bar))
                    .child(div().text_color(theme::muted()).child(icon(Icon::ChevronDown, 12.))),
            )
            .h(28.)
            .px(6.)
            .rounded(4.)
            .bg(rgba(0))
            .border(0.)
            .hover(|s| s.bg(theme::hover()))
            .active(|s| s.bg(theme::press()))
            .on_click(move || {
                open.set(!open.get());
            })
            .tooltip(label)
    };
    let grid = column().gap(4.).children(palette.iter().map(|line| {
        row().gap(4.).children(line.iter().map(|&color| {
            let (current, apply, open) = (current.clone(), apply.clone(), open.clone());
            swatch(color, move || current().as_deref() == Some(color), move || {
                open.set(false);
                apply(Some(color));
            })
        }))
    }));
    let reset = {
        let (apply, open) = (apply.clone(), open.clone());
        button()
            .child(text(reset).text_size(13.).text_color(theme::ink()))
            .w_full()
            .px(8.)
            .py(6.)
            .rounded(4.)
            .bg(rgba(0))
            .border(0.)
            .hover(|s| s.bg(theme::hover()))
            .active(|s| s.bg(theme::press()))
            .on_click(move || {
                open.set(false);
                apply(None);
            })
    };
    popover(label, open, trigger)
        .p(8.)
        .gap(6.)
        .rounded(6.)
        .bg(theme::paper())
        .border(1.)
        .border_color(theme::hairline())
        .child(reset)
        .child(grid)
}
