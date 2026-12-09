use std::path::PathBuf;

use zgx::compose::prelude::*;
use zgx::text::TextValue;

use super::doc::Source;
use crate::app::{App, Document, Page};
use crate::format::Format;
use crate::theme;

pub fn show(app: &App, source: Source, path: PathBuf) {
    let notice = source.read_only.then(|| "This file isn't valid UTF-8, so Offlet opened it read-only".to_string());
    app.install(path, Document::Markdown(source));
    app.notice.set(notice);
    app.page.set(Page::Viewer(Format::Markdown));
}

pub fn viewer(app: &App) -> View {
    let content = app.markdown().map(|source| source.text.clone()).unwrap_or_default();
    let notice = {
        let notice = app.notice.clone();
        move || notice.get()
    };
    let source = component(move |cx| {
        let value = cx.state(TextValue::from(content));
        text_area_value("Markdown source", value)
            .read_only(true)
            .w_full()
            .h_full()
            .p(24.)
            .font_family("Consolas")
            .text_size(14.)
            .text_color(theme::ink())
            .bg(theme::paper())
    });
    column().w_full().h_full().child(div().grow().min_h(0.).w_full().child(source)).child_when(notice, |message, _| {
        row()
            .w_full()
            .h(36.)
            .bg(theme::chrome())
            .items_center()
            .child(text(message).text_size(12.).text_color(theme::danger()).truncate().px(16.))
    })
}
