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
    let text = app.markdown().map(|source| source.text.clone()).unwrap_or_default();
    component(move |cx| {
        let value = cx.state(TextValue::from(text));
        text_area_value("Markdown source", value)
            .read_only(true)
            .w_full()
            .h_full()
            .p(24.)
            .font_family("Consolas")
            .text_size(14.)
            .text_color(theme::ink())
            .bg(theme::paper())
    })
}
