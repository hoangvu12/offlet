use zgx::compose::prelude::*;
use zgx::reactive::Signal;

use crate::icons::{Icon, icon};
use crate::theme;

pub fn button() -> View {
    zgx::compose::button().cursor(Cursor::Pointer)
}

pub fn menu_item(label: impl Into<String>) -> View {
    zgx::compose::menu_item(label).cursor(Cursor::Pointer)
}

pub fn field(label: &str, value: Signal<String>) -> View {
    text_input(label, value)
        .placeholder(label)
        .grow()
        .min_w(0.)
        .h(28.)
        .px(8.)
        .rounded(4.)
        .bg(theme::paper())
        .text_size(13.)
        .text_color(theme::ink())
        .border(1.)
        .border_color(theme::hairline())
}

pub fn step_button(label: &str, glyph: Icon, act: impl Fn() + 'static) -> View {
    button()
        .child(row().items_center().justify_center().w_full().h_full().text_color(theme::ink()).child(icon(glyph, 16.)))
        .w(28.)
        .h(28.)
        .p(0.)
        .rounded(4.)
        .bg(rgba(0))
        .border(0.)
        .hover(|s| s.bg(theme::hover()))
        .active(|s| s.bg(theme::press()))
        .on_click(act)
        .tooltip(label)
}

pub fn text_button(label: &str, act: impl Fn() + 'static) -> View {
    button()
        .child(text(label).text_size(13.).text_color(theme::ink()))
        .h(28.)
        .px(10.)
        .rounded(4.)
        .bg(theme::paper())
        .border(1.)
        .border_color(theme::hairline())
        .hover(|s| s.bg(theme::hover()))
        .active(|s| s.bg(theme::press()))
        .on_click(act)
}
