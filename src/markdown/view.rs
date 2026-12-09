use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use zgx::compose::prelude::*;
use zgx::compose::{NodeHandle, RowAlign};
use zgx::image::ImageData;
use zgx::input::{EventContext, InputEvent, Key, Modifiers, PointerButton, held_modifiers};
use zgx::reactive::Signal;
use zgx::svg::SvgData;
use zgx::text::TextValue;
use zgx::theme::Themes;
use zgx::widgets::{ClipboardContent, CopyRequest, EditorHandle, LineInset};

use super::blocks::{common_prefix, common_suffix};
use super::doc::{self, Source};
use super::editor::{Change, Choice, Mark, Note, plain_of};
use super::look::{self, Look, Picture, ROW};
use super::parse::{self, Kind};
use super::resources::{self, ImageSource, Target};
use crate::app::{App, Document, Page};
use crate::controls::{button, menu_item};
use crate::format::Format;
use crate::theme;

pub const RAW_LIMIT: usize = 5 << 20;
const COLUMN: f32 = 760.;
const MAX_PICTURE: f32 = 640.;
const EM: f32 = 15.;
const MENU: f32 = 390.;

pub struct Markdown {
    pub source: Source,
    pub note: Option<Note>,
    raw: TextValue,
}

impl Markdown {
    pub fn state(&self) -> usize {
        match &self.note {
            Some(note) => note.revision(),
            None => usize::from(self.raw != *self.source.text),
        }
    }

    fn text(&self) -> Cow<'_, str> {
        match &self.note {
            Some(note) => Cow::Borrowed(note.markdown()),
            None => self.raw.to_cow(),
        }
    }

    pub fn bytes(&self) -> Vec<u8> {
        doc::encode(&self.text(), &self.source)
    }

    pub fn saved(&mut self, bytes: &[u8]) {
        if let Ok(source) = doc::read(bytes, "") {
            self.source = source;
        }
        if let Some(note) = &mut self.note {
            note.seal();
        }
    }
}

pub fn show(app: &App, source: Source, path: PathBuf) {
    let big = source.text.len() > RAW_LIMIT;
    let notice = if source.read_only {
        Some("This file isn't valid UTF-8, so Offlet opened it read-only")
    } else if big {
        Some("This file is over 5 MB, so Offlet shows it as plain text")
    } else {
        None
    };
    let note = (!big).then(|| Note::new(source.text.clone()));
    let raw = if big { TextValue::from(source.text.as_str()) } else { TextValue::default() };
    app.install(path, Document::Markdown(Rc::new(RefCell::new(Markdown { source, note, raw }))));
    app.notice.set(notice.map(String::from));
    app.page.set(Page::Viewer(Format::Markdown));
}

pub fn viewer(app: &App, themes: Rc<Themes>) -> View {
    let Some(md) = app.markdown() else { return div() };
    let raw_only = md.borrow().note.is_none();
    let app = app.clone();
    component(move |cx| {
        let raw = cx.state(raw_only);
        let body = {
            let (app, md, themes, raw) = (app.clone(), md.clone(), themes.clone(), raw.clone());
            switch(move || raw.get(), move |raw_on, _| if raw_on { source(&app, &md) } else { rich(&app, &md, &themes) })
        };
        let toggle = {
            let raw = raw.clone();
            move |e: &mut EventContext| {
                let InputEvent::KeyDown { key: Key::Character(c), modifiers, .. } = &e.event else { return };
                if modifiers.control && c == "/" && !raw_only {
                    raw.set(!raw.with_untracked(Clone::clone));
                    e.prevent_default();
                    e.stop_propagation();
                }
            }
        };
        column().w_full().h_full().on_event(toggle).child(div().grow().min_h(0.).w_full().child(body)).child(bar(&app, raw, raw_only))
    })
}

fn bar(app: &App, raw: Signal<bool>, raw_only: bool) -> View {
    let notice = {
        let notice = app.notice.clone();
        move || notice.get()
    };
    let label = {
        let raw = raw.clone();
        text_signal(move || if raw.get() { "Show formatted".to_string() } else { "Show markdown".to_string() }).text_size(12.).text_color(theme::ink())
    };
    let switcher = button()
        .child(row().gap(6.).items_center().child(label).child(text("Ctrl+/").text_size(11.).text_color(theme::muted())))
        .px(10.)
        .py(5.)
        .rounded(4.)
        .bg(rgba(0))
        .border(0.)
        .hover(|s| s.bg(theme::hover()))
        .on_click(move || {
            raw.set(!raw.with_untracked(Clone::clone));
        });
    let mut line = row().w_full().h(36.).bg(theme::chrome()).items_center().pr(9.).focus_on_press(false).child(
        div().grow().min_w(0.).child_when(notice, |message, _| text(message).text_size(12.).text_color(theme::danger()).truncate().px(16.)),
    );
    if !raw_only {
        line = line.child(switcher);
    }
    column().w_full().child(div().w_full().h(1.).bg(theme::hairline())).child(line.child(crate::ui::zoom_controls(app)))
}

#[derive(PartialEq)]
enum Tracking {
    Revision,
    Content,
}

fn source(app: &App, md: &Rc<RefCell<Markdown>>) -> View {
    let (app, md) = (app.clone(), md.clone());
    component(move |cx| {
        let read_only = md.borrow().source.read_only;
        let value = cx.state(TextValue::from(md.borrow().text().as_ref()));
        let effect = {
            let (app, md, value) = (app.clone(), md.clone(), value.clone());
            cx.runtime().effect(move || {
                let text = value.get();
                let changed = {
                    let md = &mut *md.borrow_mut();
                    match &mut md.note {
                        Some(note) => note.set_source(&text.to_cow()).then_some(Tracking::Revision),
                        None if md.raw != text => {
                            md.raw = text;
                            Some(Tracking::Content)
                        }
                        None => None,
                    }
                };
                if let Some(tracking) = changed {
                    app.edited(tracking == Tracking::Content);
                }
            })
        };
        cx.retain(effect);
        let zoom = app.zoom.clone();
        text_area_value("Markdown source", value)
            .read_only(read_only)
            .w_full()
            .h_full()
            .px(32.)
            .py(24.)
            .border(0.)
            .focus(|style| style)
            .font_family("Consolas")
            .reactive_style(move || Styles::new().text_size(14. * zoom.get()))
            .text_color(theme::ink())
            .bg(theme::paper())
            .on_mount(|node| {
                node.focus();
            })
    })
}

#[derive(Clone, Debug, PartialEq)]
struct Slash {
    block: usize,
    start: usize,
    query: String,
    selected: usize,
    x: f32,
    place: Place,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    Above(f32),
    Below(f32),
}

#[derive(Clone, Debug, PartialEq)]
struct Popup {
    from: usize,
    to: usize,
    row: usize,
    column: usize,
    x: f32,
    y: f32,
    width: f32,
}

const CHOICES: [(&str, &str); 12] = [
    ("Text", "paragraph plain"),
    ("Heading 1", "h1 title"),
    ("Heading 2", "h2 subtitle"),
    ("Heading 3", "h3"),
    ("Bulleted list", "bullet ul"),
    ("Numbered list", "number ol"),
    ("To-do list", "todo task checkbox"),
    ("Quote", "blockquote"),
    ("Code", "code block snippet"),
    ("Divider", "rule hr line"),
    ("Table", "grid"),
    ("Image", "picture photo"),
];

fn choice(index: usize) -> Option<Choice> {
    Some(match index {
        0 => Choice::Text(Kind::Paragraph),
        1..=3 => Choice::Text(Kind::Heading(index as u8)),
        4 => Choice::Text(Kind::Bullet),
        5 => Choice::Text(Kind::Numbered(1)),
        6 => Choice::Text(Kind::Task(false)),
        7 => Choice::Text(Kind::Quote),
        8 => Choice::Text(Kind::Code { language: String::new() }),
        9 => Choice::Rule,
        10 => Choice::Table,
        _ => return None,
    })
}

fn matches(query: &str) -> Vec<usize> {
    let query = query.to_lowercase();
    (0..CHOICES.len()).filter(|i| CHOICES[*i].0.to_lowercase().contains(&query) || CHOICES[*i].1.contains(&query)).collect()
}

#[derive(Clone)]
struct Ed {
    app: App,
    md: Rc<RefCell<Markdown>>,
    value: Signal<String>,
    look: Rc<RefCell<Look>>,
    node: Rc<RefCell<Option<NodeHandle>>>,
    root: Rc<RefCell<Option<NodeHandle>>>,
    menu: Signal<Option<Slash>>,
    link: Signal<Option<Popup>>,
    link_text: Signal<String>,
    cell: Signal<Option<Popup>>,
    cell_text: Signal<String>,
    held: Signal<Modifiers>,
    slash: Rc<Cell<Option<usize>>>,
    stale: Rc<Cell<bool>>,
    width: Rc<Cell<f32>>,
    pad: Signal<f32>,
    folder: PathBuf,
    hosts: Rc<RefCell<HashSet<String>>>,
    loading: Rc<RefCell<HashSet<String>>>,
}

fn rich(app: &App, md: &Rc<RefCell<Markdown>>, themes: &Rc<Themes>) -> View {
    let (app, md, themes) = (app.clone(), md.clone(), themes.clone());
    component(move |cx| {
        let display = md.borrow().note.as_ref().map(|note| note.display().to_string()).unwrap_or_default();
        let read_only = md.borrow().source.read_only;
        let mut look = Look::new(theme::current(&themes));
        look.scale = app.zoom.with_untracked(Clone::clone);
        let ed = Ed {
            app: app.clone(),
            md: md.clone(),
            value: cx.state(display),
            look: Rc::new(RefCell::new(look)),
            node: Rc::default(),
            root: Rc::default(),
            menu: cx.state(None),
            link: cx.state(None),
            link_text: cx.state(String::new()),
            cell: cx.state(None),
            cell_text: cx.state(String::new()),
            held: held_modifiers(&cx.runtime()),
            slash: Rc::default(),
            stale: Rc::default(),
            width: Rc::default(),
            pad: cx.state(48.),
            folder: app.file_path().and_then(|path| path.parent().map(Path::to_path_buf)).unwrap_or_default(),
            hosts: Rc::default(),
            loading: Rc::default(),
        };
        let typed = {
            let ed = ed.clone();
            cx.runtime().effect(move || {
                let text = ed.value.get();
                ed.typed(&text);
            })
        };
        cx.retain(typed);
        let zoomed = {
            let ed = ed.clone();
            cx.runtime().effect(move || {
                let scale = ed.app.zoom.get();
                ed.look.borrow_mut().scale = scale;
                if let Some(editor) = ed.editor() {
                    editor.rehighlight();
                }
            })
        };
        cx.retain(zoomed);
        let pad = ed.pad.clone();
        let zoom = app.zoom.clone();
        let editor = text_area("Document", ed.value.clone())
            .read_only(read_only)
            .w_full()
            .h_full()
            .py(28.)
            .reactive_style(move || Styles::new().px(pad.get()).text_size(EM * zoom.get()))
            .bg(theme::paper())
            .border(0.)
            .focus(|style| style)
            .text_color(theme::ink())
            .font_family("Segoe UI")
            .text_wrap(true)
            .spellcheck(false)
            .span_highlighter(ed.highlighter())
            .line_insets(ed.insets())
            .line_marks(ed.marks())
            .on_copy(ed.copier())
            .on_paste(ed.paster())
            .on_event({
                let ed = ed.clone();
                move |e| ed.event(e, read_only)
            })
            .on_mount({
                let ed = ed.clone();
                move |node| ed.mounted(node)
            });
        div()
            .w_full()
            .h_full()
            .child(editor)
            .child_when(
                {
                    let menu = ed.menu.clone();
                    move || menu.get()
                },
                {
                    let ed = ed.clone();
                    move |menu, _| ed.slash_menu(menu)
                },
            )
            .child_when(
                {
                    let link = ed.link.clone();
                    move || link.get()
                },
                {
                    let ed = ed.clone();
                    move |popup, _| ed.link_box(popup)
                },
            )
            .child_when(
                {
                    let cell = ed.cell.clone();
                    move || cell.get()
                },
                {
                    let ed = ed.clone();
                    move |popup, _| ed.cell_box(popup)
                },
            )
            .on_mount(move |node| *ed.root.borrow_mut() = Some(node))
    })
}

impl Ed {
    fn highlighter(&self) -> impl Fn(&str, u32) -> (zgx::widgets::LineSpans, u32) + 'static {
        let ed = self.clone();
        move |line, state| {
            let index = state as usize;
            let (Ok(md), Ok(look)) = (ed.md.try_borrow(), ed.look.try_borrow()) else {
                ed.stale.set(true);
                return (Vec::new(), state + 1);
            };
            let Some(note) = md.note.as_ref() else { return (Vec::new(), state + 1) };
            let known = note.line(index).map(|info| {
                let text = &note.blocks()[info.block].text;
                let end = text[info.start..].find('\n').map_or(text.len(), |at| info.start + at);
                text[info.start..end] == *line
            });
            if known != Some(true) {
                ed.stale.set(true);
            }
            (look::spans(note, index, line, &look), state + 1)
        }
    }

    fn insets(&self) -> impl Fn(usize, &str, u32) -> LineInset + 'static {
        let ed = self.clone();
        move |index, _, _| match (ed.md.try_borrow(), ed.look.try_borrow()) {
            (Ok(md), Ok(look)) => md.note.as_ref().map(|note| look::inset(note, index, &look)).unwrap_or_default(),
            _ => LineInset::default(),
        }
    }

    fn marks(&self) -> impl Fn(usize, &str, u32) -> Vec<zgx::widgets::LineMark> + 'static {
        let ed = self.clone();
        move |index, _, _| match (ed.md.try_borrow(), ed.look.try_borrow()) {
            (Ok(md), Ok(look)) => md.note.as_ref().map(|note| look::marks(note, index, &look)).unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    fn copier(&self) -> impl Fn(&CopyRequest) -> Option<ClipboardContent> + 'static {
        let ed = self.clone();
        move |request| {
            let md = ed.md.borrow();
            let text = md.note.as_ref()?.copy(request.range.start, request.range.end);
            Some(ClipboardContent::new(text, None))
        }
    }

    fn paster(&self) -> impl Fn(Option<&str>) -> bool + 'static {
        let ed = self.clone();
        move |text| {
            let Some(text) = text.map(str::to_string) else { return false };
            let ed = ed.clone();
            ed.app.tasks.clone().spawn(async move {
                let (anchor, focus) = ed.selection();
                let change = ed.note(|note| note.paste(anchor, focus, &text));
                ed.apply(change, false);
            });
            true
        }
    }

    fn mounted(&self, node: NodeHandle) {
        if let Some(editor) = node.editor() {
            let watched = self.clone();
            editor.on_caret(move |_| watched.refresh_menu());
            let drawn = self.clone();
            editor.on_drawn(move || drawn.drawn());
            editor.set_selection(0, 0);
        }
        node.focus();
        *self.node.borrow_mut() = Some(node);
        self.load_images();
    }

    fn drawn(&self) {
        let Some(width) = self.root.borrow().as_ref().and_then(NodeHandle::window_bounds).map(|bounds| bounds.width) else { return };
        if (width - self.width.get()).abs() < 0.5 {
            return;
        }
        self.width.set(width);
        let pad = ((width - COLUMN) / 2.).max(48.);
        self.pad.set(pad);
        self.look.borrow_mut().width = (width - 2. * pad).max(200.);
        if let Some(editor) = self.editor() {
            editor.rehighlight();
        }
    }

    fn editor(&self) -> Option<EditorHandle> {
        self.node.borrow().as_ref().and_then(NodeHandle::editor)
    }

    fn selection(&self) -> (usize, usize) {
        self.editor().map_or((0, 0), |editor| editor.selection())
    }

    fn note<R>(&self, f: impl FnOnce(&mut Note) -> R) -> Option<R> {
        self.md.borrow_mut().note.as_mut().map(f)
    }

    fn typed(&self, text: &str) {
        let Some(change) = self.note(|note| note.typed(text)).flatten() else { return };
        self.app.edited(false);
        let differs = self.md.borrow().note.as_ref().is_some_and(|note| note.display() != text);
        if let Some(start) = self.slash.take()
            && text.get(start..).is_some_and(|rest| rest.starts_with('/'))
        {
            self.open_menu(start);
        }
        if differs || change.restyle || self.stale.get() {
            let ed = self.clone();
            self.app.tasks.spawn(async move { ed.push(change) });
        } else {
            self.refresh_menu();
        }
    }

    fn apply(&self, change: Option<Change>, undo: bool) {
        if let Some(change) = change {
            self.app.edited(undo);
            self.push(change);
        }
    }

    fn push(&self, change: Change) {
        let Some(editor) = self.editor() else { return };
        let target = self.md.borrow().note.as_ref().map(|note| note.display().to_string()).unwrap_or_default();
        let current = self.value.with_untracked(String::clone);
        if current != target {
            let p = common_prefix(&current, &target);
            let s = common_suffix(&current[p..], &target[p..]);
            editor.replace_text(p..current.len() - s, &target[p..target.len() - s]);
        }
        editor.set_selection(change.anchor, change.caret);
        if change.restyle || self.stale.take() {
            editor.rehighlight();
        }
        self.load_images();
        self.refresh_menu();
    }

    fn event(&self, e: &mut EventContext, read_only: bool) {
        let handled = match &e.event {
            InputEvent::KeyDown { key, modifiers, .. } if !read_only => self.key(key, *modifiers),
            InputEvent::PointerDown { x, y, button: PointerButton::Primary } => self.press(*x, *y, read_only),
            _ => false,
        };
        if handled {
            e.prevent_default();
            e.stop_propagation();
        }
    }

    fn key(&self, key: &Key, modifiers: Modifiers) -> bool {
        let (ctrl, shift, alt) = (modifiers.control, modifiers.shift, modifiers.alt);
        let (anchor, focus) = self.selection();
        let (from, to) = (anchor.min(focus), anchor.max(focus));
        if let Some(menu) = self.menu.with_untracked(Clone::clone) {
            let found = matches(&menu.query);
            match key {
                Key::ArrowDown | Key::ArrowUp if !found.is_empty() => {
                    let step = if *key == Key::ArrowDown { 1 } else { found.len() - 1 };
                    self.menu.set(Some(Slash { selected: (menu.selected + step) % found.len(), ..menu }));
                    return true;
                }
                Key::Enter | Key::Tab if !found.is_empty() => {
                    self.pick(found[menu.selected.min(found.len() - 1)]);
                    return true;
                }
                Key::Escape => {
                    self.menu.set(None);
                    return true;
                }
                _ => {}
            }
        }
        let character = match key {
            Key::Character(c) => c.to_lowercase(),
            _ => String::new(),
        };
        let toggle = |mark| self.apply(self.note(|note| note.toggle(mark, anchor, focus)).flatten(), false);
        let plain = !ctrl && !alt;
        match (key, character.as_str()) {
            (_, "z") if ctrl => self.apply(self.note(|note| note.undo(shift)).flatten(), true),
            (_, "y") if ctrl => self.apply(self.note(|note| note.undo(true)).flatten(), true),
            (_, "b") if ctrl => toggle(Mark::Bold),
            (_, "i") if ctrl => toggle(Mark::Italic),
            (_, "e") if ctrl => toggle(Mark::Code),
            (_, "x") if ctrl && shift => toggle(Mark::Strike),
            (_, "k") if ctrl => self.open_link(from, to),
            (Key::Enter, _) if plain => {
                let change = self.note(|note| if shift { note.replace(from..to, "\n") } else { note.enter(from, to) });
                self.apply(change, false);
            }
            (Key::Backspace, _) if from == to && !ctrl => return self.run(|note| note.backspace(from)),
            (Key::Delete, _) if from == to && !ctrl => return self.run(|note| note.delete(from)),
            (Key::Tab, _) if !ctrl => self.apply(self.note(|note| note.indent(focus, shift)), false),
            (Key::Space, _) if from == to && plain => return self.run(|note| note.shortcut(from, ' ')),
            (Key::Character(c), _) if (c == " " || c == "-") && from == to && plain => {
                let typed = c.chars().next().unwrap_or(' ');
                return self.run(|note| note.shortcut(from, typed));
            }
            (Key::Character(c), _) if c == "/" && plain => {
                self.slash.set(Some(from));
                return false;
            }
            _ => return false,
        }
        true
    }

    fn run(&self, f: impl FnOnce(&mut Note) -> Option<Change>) -> bool {
        let change = self.note(f).flatten();
        let handled = change.is_some();
        self.apply(change, false);
        handled
    }

    fn press(&self, x: f32, y: f32, read_only: bool) -> bool {
        let Some(editor) = self.editor() else { return false };
        let Some(offset) = editor.offset_at(x, y) else { return false };
        let ctrl = self.held.with_untracked(Clone::clone).control;
        let (block, kind, start, link) = {
            let md = self.md.borrow();
            let Some(note) = md.note.as_ref() else { return false };
            let (block, _) = note.locate(offset);
            (block, note.blocks()[block].kind.clone(), note.offset(block, 0), note.link_at(offset))
        };
        if ctrl && let Some(href) = link {
            self.follow(&href);
            return true;
        }
        let s = self.look.borrow().scale;
        let line = editor.text_area(start..start);
        match kind {
            Kind::Task(_) if !read_only => {
                let Some(line) = line else { return false };
                let hit = x < line.x - 2. * s && x > line.x - 30. * s && y >= line.y && y <= line.y + line.height;
                if hit {
                    if let Some(node) = self.node.borrow().as_ref() {
                        node.focus();
                    }
                    self.apply(self.note(|note| note.check(block)).flatten(), false);
                }
                hit
            }
            Kind::Table { rows, .. } if !read_only => {
                let (Some(line), Some(origin)) = (line, self.root.borrow().as_ref().and_then(NodeHandle::window_bounds)) else { return false };
                let row = ((y - line.y) / (ROW * s)).floor();
                if row < 0. || row as usize >= rows.len() {
                    return false;
                }
                let row = row as usize;
                let room = self.look.borrow().width - (line.x - origin.x - self.pad.with_untracked(Clone::clone));
                let mut left = line.x;
                for (column, width) in look::columns(&rows, room, s).into_iter().enumerate() {
                    if x >= left && x < left + width {
                        self.cell_text.set(rows[row].get(column).map(|cell| plain_of(cell)).unwrap_or_default());
                        self.cell.set(Some(Popup { from: block, to: block, row, column, x: left - origin.x, y: line.y + row as f32 * ROW * s - origin.y, width }));
                        return true;
                    }
                    left += width;
                }
                false
            }
            Kind::Image { src, .. } => {
                let ImageSource::Remote { host, .. } = resources::image_source(&src, &self.folder) else { return false };
                if self.hosts.borrow_mut().insert(host) {
                    self.look.borrow_mut().pictures.remove(&src);
                    self.load_images();
                }
                true
            }
            _ => false,
        }
    }

    fn follow(&self, href: &str) {
        let platform = self.app.nodes.borrow().platform.clone();
        match resources::classify(href, &self.folder) {
            Target::Web(url) | Target::Mail(url) => {
                if let Some(platform) = platform {
                    platform.0.open_url(&url);
                }
            }
            Target::Anchor(anchor) => self.jump(&anchor),
            Target::Document(path) => self.app.open(path),
            Target::LocalFile(path) => {
                let _ = std::process::Command::new("explorer").arg(format!("/select,{}", path.display())).spawn();
                if let Some(platform) = platform {
                    platform.0.set_clipboard_text(path.display().to_string());
                }
                self.app.notice.set(Some("Offlet doesn't open that kind of file, so it's shown in its folder and its path is copied".into()));
            }
            Target::Network(link) | Target::Blocked(link) => {
                if let Some(platform) = platform {
                    platform.0.set_clipboard_text(link);
                }
                self.app.notice.set(Some("Offlet doesn't open that kind of link, so it's copied to the clipboard instead".into()));
            }
        }
    }

    fn jump(&self, anchor: &str) {
        let found = {
            let md = self.md.borrow();
            let Some(note) = md.note.as_ref() else { return };
            let mut taken = HashSet::new();
            let wanted = anchor.to_lowercase();
            note.blocks()
                .iter()
                .enumerate()
                .filter(|(_, shown)| matches!(shown.kind, Kind::Heading(_)))
                .find(|(_, shown)| parse::slug(&shown.text, &mut taken) == wanted)
                .map(|(at, _)| (note.offset(at, 0), note.first_line(at)))
        };
        if let (Some((offset, line)), Some(editor)) = (found, self.editor()) {
            editor.set_selection(offset, offset);
            editor.scroll_to_line(line, RowAlign::Start);
        }
    }

    fn caret_point(&self) -> (f32, f32) {
        let (x, _, below) = self.caret_box();
        (x, below)
    }

    fn caret_box(&self) -> (f32, f32, f32) {
        let origin = self.root.borrow().as_ref().and_then(NodeHandle::window_bounds);
        let area = self.editor().map(|editor| editor.input_method_area());
        match (origin, area) {
            (Some(origin), Some(area)) => (area.x - origin.x, origin.height - (area.y - origin.y) + 4., area.y + area.height - origin.y + 4.),
            _ => (48., 0., 48.),
        }
    }

    fn open_menu(&self, start: usize) {
        let Some((block, within)) = self.md.borrow().note.as_ref().map(|note| note.locate(start)) else { return };
        let (x, above, below) = self.caret_box();
        let height = self.root.borrow().as_ref().and_then(NodeHandle::window_bounds).map_or(0., |bounds| bounds.height);
        let place = if below + MENU > height && height - above > MENU { Place::Above(above) } else { Place::Below(below) };
        self.menu.set(Some(Slash { block, start: within, query: String::new(), selected: 0, x, place }));
    }

    fn refresh_menu(&self) {
        let Some(menu) = self.menu.with_untracked(Clone::clone) else { return };
        let (_, focus) = self.selection();
        let query = {
            let Ok(md) = self.md.try_borrow() else { return };
            let Some(note) = md.note.as_ref() else { return };
            let (block, within) = note.locate(focus);
            let text = note.blocks().get(menu.block).map_or("", |shown| shown.text.as_str());
            let inside = block == menu.block && within > menu.start && text.get(menu.start..).is_some_and(|rest| rest.starts_with('/'));
            if inside { text.get(menu.start + 1..within).map(str::to_string) } else { None }
        };
        match query {
            Some(query) if !matches(&query).is_empty() => {
                if query != menu.query {
                    self.menu.set(Some(Slash { query, selected: 0, ..menu }));
                }
            }
            _ => {
                self.menu.set(None);
            }
        }
    }

    fn pick(&self, index: usize) {
        let Some(menu) = self.menu.with_untracked(Clone::clone) else { return };
        self.menu.set(None);
        let query = menu.start..menu.start + 1 + menu.query.len();
        match choice(index) {
            Some(choice) => {
                let change = self.note(|note| note.choose(menu.block, query, choice));
                self.apply(change, false);
            }
            None => self.choose_image(menu.block, query),
        }
    }

    fn choose_image(&self, block: usize, query: Range<usize>) {
        let ed = self.clone();
        let dialogs = self.app.dialogs();
        self.app.tasks.spawn(async move {
            let options = zgx_desktop::FileDialogOptions::new("Insert image")
                .filter(zgx_desktop::FileFilter::new("Images", ["png", "jpg", "jpeg", "gif", "webp"]))
                .directory(ed.folder.clone());
            let Ok(Some(path)) = dialogs.open_file(options).await else { return };
            let src = match path.strip_prefix(&ed.folder) {
                Ok(relative) => relative.to_string_lossy().replace('\\', "/"),
                Err(_) => path.to_string_lossy().replace('\\', "/"),
            };
            let alt = path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
            let change = ed.note(|note| note.choose(block, query, Choice::Image { src, alt }));
            ed.apply(change, false);
        });
    }

    fn open_link(&self, from: usize, to: usize) {
        if from == to {
            return;
        }
        let current = self.md.borrow().note.as_ref().and_then(|note| note.link_at(from)).unwrap_or_default();
        self.link_text.set(current);
        let (x, y) = self.caret_point();
        self.link.set(Some(Popup { from, to, row: 0, column: 0, x, y, width: 360. }));
    }

    fn back_to_text(&self) {
        if let Some(node) = self.node.borrow().as_ref() {
            node.focus();
        }
    }

    fn slash_menu(&self, menu: Slash) -> View {
        let mut list = column().w(240.).p(4.).gap(1.);
        for (i, index) in matches(&menu.query).into_iter().enumerate() {
            let ed = self.clone();
            let item = menu_item(CHOICES[index].0).w_full().rounded(4.).on_click(move || ed.pick(index));
            list = list.child(if i == menu.selected { item.bg(theme::accent_soft()) } else { item });
        }
        let popup = div().absolute().left(menu.x);
        match menu.place {
            Place::Above(bottom) => popup.bottom(bottom),
            Place::Below(top) => popup.top(top),
        }
        .focus_on_press(false)
            .child(list.rounded(6.).bg(theme::paper()).border(1.).border_color(theme::hairline()))
    }

    fn popup_keys(&self, commit: impl Fn(&Ed) + 'static, close: impl Fn(&Ed) + 'static) -> impl FnMut(&mut EventContext) + 'static {
        let ed = self.clone();
        move |e| {
            let InputEvent::KeyDown { key, .. } = &e.event else { return };
            match key {
                Key::Enter | Key::Tab => commit(&ed),
                Key::Escape => close(&ed),
                _ => return,
            }
            ed.back_to_text();
            e.prevent_default();
            e.stop_propagation();
        }
    }

    fn link_box(&self, popup: Popup) -> View {
        let keys = self.popup_keys(
            move |ed| {
                let href = ed.link_text.with_untracked(Clone::clone);
                ed.link.set(None);
                ed.apply(ed.note(|note| note.link(popup.from, popup.to, &href)).flatten(), false);
            },
            |ed| {
                ed.link.set(None);
            },
        );
        let field = text_input("Link address", self.link_text.clone())
            .w(popup.width)
            .px(8.)
            .py(6.)
            .text_size(13.)
            .placeholder("Paste a link, then press Enter")
            .on_event(keys)
            .on_mount(|node| {
                node.focus();
            });
        div().absolute().left(popup.x).top(popup.y).child(field.rounded(6.).bg(theme::paper()).border(1.).border_color(theme::accent()))
    }

    fn cell_box(&self, popup: Popup) -> View {
        let keys = self.popup_keys(
            move |ed| {
                let text = ed.cell_text.with_untracked(Clone::clone);
                ed.cell.set(None);
                ed.apply(ed.note(|note| note.edit_cell(popup.from, popup.row, popup.column, &text)).flatten(), false);
            },
            |ed| {
                ed.cell.set(None);
            },
        );
        let s = self.look.borrow().scale;
        let field = text_input("Table cell", self.cell_text.clone())
            .w(popup.width.max(120.))
            .h(ROW * s + 1.)
            .px(8.)
            .text_size(14. * s)
            .on_event(keys)
            .on_mount(|node| {
                node.focus();
            });
        div().absolute().left(popup.x).top(popup.y).child(field.bg(theme::paper()).border(2.).border_color(theme::accent()))
    }

    fn load_images(&self) {
        let wanted: Vec<(String, ImageSource)> = {
            let md = self.md.borrow();
            let Some(note) = md.note.as_ref() else { return };
            let look = self.look.borrow();
            let loading = self.loading.borrow();
            let mut seen = HashSet::new();
            note.blocks()
                .iter()
                .filter_map(|shown| if let Kind::Image { src, .. } = &shown.kind { Some(src.clone()) } else { None })
                .filter(|src| !look.pictures.contains_key(src) && !loading.contains(src) && seen.insert(src.clone()))
                .map(|src| {
                    let source = resources::image_source(&src, &self.folder);
                    (src, source)
                })
                .collect()
        };
        for (src, source) in wanted {
            match source {
                ImageSource::Local(path) => self.fetch(src, move |folder| resources::load_local(&path, &folder)),
                ImageSource::Remote { url, host } if self.hosts.borrow().contains(&host) => {
                    let hosts = self.hosts.borrow().clone();
                    self.fetch(src, move |_| resources::fetch_remote(&url, &hosts));
                }
                ImageSource::Remote { host, .. } => self.placeholder(&src, format!("Click to load images from {host}")),
                ImageSource::Blocked(_) => self.placeholder(&src, "Offlet only loads images from the document's folder".into()),
            }
        }
    }

    fn fetch(&self, src: String, load: impl FnOnce(PathBuf) -> Result<Arc<ImageData>, String> + Send + 'static) {
        self.loading.borrow_mut().insert(src.clone());
        let (sender, mut receiver) = zgx::task::latest::<Result<(Vec<u8>, f32, f32), String>>();
        let folder = self.folder.clone();
        std::thread::spawn(move || sender.send(load(folder).and_then(|image| picture(&image))));
        let ed = self.clone();
        self.app.tasks.spawn(async move {
            let Some(result) = receiver.recv().await else { return };
            ed.loading.borrow_mut().remove(&src);
            match result {
                Ok((svg, width, height)) => ed.register(&src, svg, width, height),
                Err(problem) => ed.placeholder(&src, format!("Couldn't load the image: {problem}")),
            }
        });
    }

    fn placeholder(&self, src: &str, message: String) {
        self.show(src, Picture::Missing(message));
    }

    fn register(&self, src: &str, svg: Vec<u8>, width: f32, height: f32) {
        let Some(editor) = self.editor() else { return };
        let Ok(svg) = SvgData::new(svg) else { return };
        self.show(src, Picture::Shown(editor.inline_svg(Arc::new(svg), [width / EM, height / EM, 0.])));
    }

    fn show(&self, src: &str, picture: Picture) {
        self.look.borrow_mut().pictures.insert(src.to_string(), picture);
        if let Some(editor) = self.editor() {
            editor.rehighlight();
        }
    }
}

fn picture(image: &ImageData) -> Result<(Vec<u8>, f32, f32), String> {
    let (w, h) = (image.width().max(1), image.height().max(1));
    let width = (w as f32).min(MAX_PICTURE);
    let height = width * h as f32 / w as f32;
    let mut step = 1;
    loop {
        let (sw, sh) = (w.div_ceil(step), h.div_ceil(step));
        let png = encode_png(image, step, sw, sh)?;
        let svg = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' width='{width}' height='{height}' viewBox='0 0 {width} {height}'><image width='{width}' height='{height}' preserveAspectRatio='none' xlink:href='data:image/png;base64,{}'/></svg>",
            base64(&png)
        );
        if (svg.len() < 4 << 20 && sw <= 1600) || step > 64 {
            return Ok((svg.into_bytes(), width, height));
        }
        step *= 2;
    }
}

fn encode_png(image: &ImageData, step: u32, width: u32, height: u32) -> Result<Vec<u8>, String> {
    let pixels = image.pixels();
    let premultiplied = image.is_premultiplied();
    let mut out = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let at = (((y * step).min(image.height() - 1) * image.width() + (x * step).min(image.width() - 1)) * 4) as usize;
            let a = pixels[at + 3];
            let straight = |c: u8| if premultiplied && a > 0 { ((u32::from(c) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8 } else { c };
            out.extend_from_slice(&[straight(pixels[at]), straight(pixels[at + 1]), straight(pixels[at + 2]), a]);
        }
    }
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(&out).map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())?;
    Ok(bytes)
}

fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16) | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8) | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            out.push(if i <= chunk.len() { TABLE[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_standard_alphabet() {
        for (bytes, encoded) in [(&b""[..], ""), (b"f", "Zg=="), (b"fo", "Zm8="), (b"foo", "Zm9v"), (b"foobar", "Zm9vYmFy"), (&[0xFB, 0xFF], "+/8=")] {
            assert_eq!(base64(bytes), encoded);
        }
    }
}
