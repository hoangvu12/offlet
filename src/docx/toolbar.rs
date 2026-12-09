use std::cell::RefCell;
use std::rc::Rc;

use zgx::compose::NodeHandle;
use zgx::compose::prelude::*;
use zgx::reactive::Signal;

use super::engine::formatting::{Command, Formatting, List};
use super::pages::{Pages, bump, refocus};
use crate::app::App;
use crate::controls::menu_item;
use crate::icons::Icon;
use crate::theme;
use crate::toolbar::{FONTS, SIZES, SWATCHES, color_picker, divider, picker, select_trigger, tool};

const HIGHLIGHTS: [(&str, &str); 15] = [
    ("yellow", "#ffff00"),
    ("green", "#00ff00"),
    ("cyan", "#00ffff"),
    ("magenta", "#ff00ff"),
    ("blue", "#0000ff"),
    ("red", "#ff0000"),
    ("darkBlue", "#000080"),
    ("darkCyan", "#008080"),
    ("darkGreen", "#008000"),
    ("darkMagenta", "#800080"),
    ("darkRed", "#800000"),
    ("darkYellow", "#808000"),
    ("darkGray", "#808080"),
    ("lightGray", "#c0c0c0"),
    ("black", "#000000"),
];
const HIGHLIGHT_SWATCHES: &[&[&str]] = &[
    &["#ffff00", "#00ff00", "#00ffff", "#ff00ff", "#0000ff", "#ff0000", "#000080", "#008080"],
    &["#008000", "#800080", "#800000", "#808000", "#808080", "#c0c0c0", "#000000"],
];

type Proxy = Rc<RefCell<Option<NodeHandle>>>;

#[derive(Clone)]
struct Tools {
    pages: Rc<RefCell<Pages>>,
    moved: Signal<u64>,
    proxy: Proxy,
    fmt: Signal<Formatting>,
}

impl Tools {
    fn act(&self, command: Command) -> impl Fn() + 'static {
        let tools = self.clone();
        move || {
            tools.pages.borrow_mut().format(command.clone());
            bump(&tools.moved);
            refocus(&tools.proxy);
        }
    }

    fn lit(&self, read: impl Fn(&Formatting) -> bool + 'static) -> impl Fn() -> bool + 'static {
        let fmt = self.fmt.clone();
        move || fmt.with(&read)
    }

    fn style_picker(&self) -> View {
        let styles = self.pages.borrow().styles();
        let shown = {
            let (fmt, styles) = (self.fmt.clone(), styles.clone());
            move || {
                fmt.with(|f| {
                    let id = f.look.style.as_deref().unwrap_or("Normal");
                    styles.iter().find(|style| style.id == id).map_or_else(|| id.to_owned(), |style| style.name.clone())
                })
            }
        };
        let items = styles
            .iter()
            .map(|style| {
                let (fmt, id) = (self.fmt.clone(), style.id.clone());
                menu_item(style.name.clone())
                    .menu_checked_when(move || fmt.with(|f| f.look.style.as_deref().unwrap_or("Normal") == id))
                    .menu_radio()
                    .on_click(self.act(Command::Style(style.id.clone())))
            })
            .collect();
        picker("Style", select_trigger(132., shown), items)
    }

    fn font_picker(&self) -> View {
        let shown = self.fmt.clone();
        let trigger = select_trigger(132., move || shown.with(|f| f.marks.font.clone().unwrap_or_default()));
        let items = FONTS
            .iter()
            .map(|&name| {
                let fmt = self.fmt.clone();
                menu_item(name)
                    .menu_checked_when(move || fmt.with(|f| f.marks.font.as_deref() == Some(name)))
                    .menu_radio()
                    .on_click(self.act(Command::Font(name.to_owned())))
            })
            .collect();
        picker("Font", trigger, items)
    }

    fn size_picker(&self) -> View {
        let shown = self.fmt.clone();
        let trigger = select_trigger(60., move || shown.with(|f| f.marks.size.map(|size| size.to_string()).unwrap_or_default()));
        let items = SIZES
            .iter()
            .map(|&size| {
                let fmt = self.fmt.clone();
                menu_item(size.to_string())
                    .menu_checked_when(move || fmt.with(|f| f.marks.size == Some(size)))
                    .menu_radio()
                    .on_click(self.act(Command::Size(size)))
            })
            .collect();
        picker("Font size", trigger, items)
    }

    fn colours(&self) -> [View; 2] {
        let text = {
            let (fmt, tools) = (self.fmt.clone(), self.clone());
            let apply = move |color: Option<&str>| tools.act(Command::Color(color.map(str::to_owned)))();
            color_picker("Text colour", Icon::Baseline, "Automatic", SWATCHES, move || fmt.with(|f| f.marks.color.clone()), apply)
        };
        let highlight = {
            let (fmt, tools) = (self.fmt.clone(), self.clone());
            let current = move || {
                let name = fmt.with(|f| f.marks.highlight.clone())?;
                HIGHLIGHTS.iter().find(|(known, _)| known.eq_ignore_ascii_case(&name)).map(|(_, hex)| (*hex).to_owned())
            };
            let apply = move |hex: Option<&str>| {
                let name = hex.and_then(|hex| HIGHLIGHTS.iter().find(|(_, known)| *known == hex)).map(|(name, _)| (*name).to_owned());
                tools.act(Command::Highlight(name))();
            };
            color_picker("Highlight", Icon::Highlighter, "No highlight", HIGHLIGHT_SWATCHES, current, apply)
        };
        [text, highlight]
    }

    fn align(&self, label: &str, glyph: Icon, value: &'static str, also: &'static [&'static str]) -> View {
        let lit = self.lit(move |f| match f.look.align.as_deref() {
            Some(align) => align == value || also.contains(&align),
            None => also.contains(&""),
        });
        tool(label, glyph, lit, self.act(Command::Align(value)))
    }

    fn list(&self, label: &str, glyph: Icon, list: List) -> View {
        tool(label, glyph, self.lit(move |f| f.look.list == Some(list)), self.act(Command::List(list)))
    }
}

pub fn toolbar(app: &App, pages: &Rc<RefCell<Pages>>, moved: &Signal<u64>, proxy: &Proxy) -> View {
    let (app, pages, moved, proxy) = (app.clone(), pages.clone(), moved.clone(), proxy.clone());
    component(move |cx| {
        let fmt = cx.state(Formatting::default());
        let effect = {
            let (app, pages, moved, fmt) = (app.clone(), pages.clone(), moved.clone(), fmt.clone());
            cx.runtime().effect(move || {
                moved.get();
                app.revision.get();
                let now = pages.borrow().formatting();
                if fmt.with_untracked(|f| *f != now) {
                    fmt.set(now);
                }
            })
        };
        cx.retain(effect);
        let tools = Tools { pages: pages.clone(), moved: moved.clone(), proxy: proxy.clone(), fmt };
        let [text_colour, highlight] = tools.colours();

        column()
            .w_full()
            .child(
                row()
                    .w_full()
                    .h(40.)
                    .bg(theme::chrome())
                    .items_center()
                    .px(4.)
                    .gap(2.)
                    .child(tools.style_picker())
                    .child(div().w(4.))
                    .child(tools.font_picker())
                    .child(div().w(4.))
                    .child(tools.size_picker())
                    .child(divider())
                    .child(tool("Bold (Ctrl+B)", Icon::Bold, tools.lit(|f| f.marks.bold), tools.act(Command::Bold)))
                    .child(tool("Italic (Ctrl+I)", Icon::Italic, tools.lit(|f| f.marks.italic), tools.act(Command::Italic)))
                    .child(tool("Underline (Ctrl+U)", Icon::Underline, tools.lit(|f| f.marks.underline), tools.act(Command::Underline)))
                    .child(tool("Strikethrough", Icon::Strikethrough, tools.lit(|f| f.marks.strike), tools.act(Command::Strike)))
                    .child(divider())
                    .child(text_colour)
                    .child(highlight)
                    .child(divider())
                    .child(tools.align("Align left (Ctrl+L)", Icon::AlignLeft, "left", &["", "start"]))
                    .child(tools.align("Centre (Ctrl+E)", Icon::AlignCenter, "center", &[]))
                    .child(tools.align("Align right (Ctrl+R)", Icon::AlignRight, "right", &["end"]))
                    .child(tools.align("Justify (Ctrl+J)", Icon::AlignJustify, "both", &["justify", "distribute"]))
                    .child(divider())
                    .child(tools.list("Bullets (Ctrl+Shift+L)", Icon::Bullets, List::Bullet))
                    .child(tools.list("Numbering", Icon::Numbering, List::Numbered))
                    .child(tool("Decrease indent", Icon::Outdent, || false, tools.act(Command::Indent(false))))
                    .child(tool("Increase indent", Icon::Indent, || false, tools.act(Command::Indent(true)))),
            )
            .child(div().w_full().h(1.).bg(theme::hairline()))
    })
}
