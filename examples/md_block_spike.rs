use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use zgx::compose::NodeHandle;
use zgx::compose::prelude::*;
use zgx::image::ImageData;
use zgx::input::{InputEvent, Key};
use zgx::reactive::Signal;
use zgx::scene::Color;
use zgx::widgets::{LineSpans, SpanStyle};
use zgx_desktop::{Application, WindowOptions};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Style {
    bold: bool,
    italic: bool,
    code: bool,
    link: bool,
}

#[derive(Clone, Debug)]
struct Run {
    len: usize,
    style: Style,
}

#[derive(Debug)]
struct Model {
    text: String,
    runs: Vec<Run>,
}

impl Model {
    fn new(parts: &[(&str, Style)]) -> Self {
        let text = parts.iter().map(|(t, _)| *t).collect();
        let runs = parts.iter().map(|(t, s)| Run { len: t.len(), style: *s }).collect();
        let mut m = Model { text, runs };
        m.tidy();
        m
    }

    fn tidy(&mut self) {
        self.runs.retain(|r| r.len > 0);
        let mut out: Vec<Run> = Vec::new();
        for r in self.runs.drain(..) {
            match out.last_mut() {
                Some(last) if last.style == r.style => last.len += r.len,
                _ => out.push(r),
            }
        }
        self.runs = out;
    }

    fn style_at(&self, at: usize) -> Style {
        let mut start = 0;
        let mut found = None;
        for r in &self.runs {
            if at > start && at <= start + r.len {
                return r.style;
            }
            if at == start && found.is_none() {
                found = Some(r.style);
            }
            start += r.len;
        }
        found.unwrap_or_default()
    }

    fn split_runs(&mut self, at: usize) {
        let mut start = 0;
        for i in 0..self.runs.len() {
            let len = self.runs[i].len;
            if at > start && at < start + len {
                let style = self.runs[i].style;
                self.runs[i].len = at - start;
                self.runs.insert(i + 1, Run { len: start + len - at, style });
                return;
            }
            start += len;
        }
    }

    fn remove(&mut self, from: usize, to: usize) {
        if from >= to {
            return;
        }
        self.split_runs(from);
        self.split_runs(to);
        let mut start = 0;
        self.runs.retain(|r| {
            let keep = start + r.len <= from || start >= to;
            start += r.len;
            keep
        });
    }

    fn insert(&mut self, at: usize, len: usize, style: Style) {
        if len == 0 {
            return;
        }
        self.split_runs(at);
        let mut start = 0;
        let mut index = self.runs.len();
        for (i, r) in self.runs.iter().enumerate() {
            if start == at {
                index = i;
                break;
            }
            start += r.len;
        }
        self.runs.insert(index, Run { len, style });
    }

    fn reconcile(&mut self, new: &str) {
        let old = self.text.as_bytes();
        let fresh = new.as_bytes();
        let mut prefix = old.iter().zip(fresh).take_while(|(a, b)| a == b).count();
        while !new.is_char_boundary(prefix) || !self.text.is_char_boundary(prefix) {
            prefix -= 1;
        }
        let room = old.len().min(fresh.len()) - prefix;
        let mut suffix = old.iter().rev().zip(fresh.iter().rev()).take(room).take_while(|(a, b)| a == b).count();
        while !new.is_char_boundary(new.len() - suffix) || !self.text.is_char_boundary(old.len() - suffix) {
            suffix -= 1;
        }
        let style = if prefix > 0 { self.style_at(prefix) } else { self.style_at(0) };
        self.remove(prefix, old.len() - suffix);
        self.insert(prefix, fresh.len() - suffix - prefix, style);
        self.text = new.to_string();
        self.tidy();
    }

    fn toggle(&mut self, from: usize, to: usize, flip: impl Fn(&mut Style) -> &mut bool) {
        if from >= to {
            return;
        }
        self.split_runs(from);
        self.split_runs(to);
        let mut start = 0;
        let mut all_on = true;
        for r in &mut self.runs {
            if start >= from && start + r.len <= to {
                all_on &= *flip(&mut r.style);
            }
            start += r.len;
        }
        start = 0;
        for r in &mut self.runs {
            if start >= from && start + r.len <= to {
                *flip(&mut r.style) = !all_on;
            }
            start += r.len;
        }
        self.tidy();
    }

    fn spans(&self) -> LineSpans {
        let mut start = 0;
        let mut spans = Vec::new();
        for r in &self.runs {
            let s = r.style;
            let mut look = SpanStyle::default();
            if s.bold {
                look = look.weight(700);
            }
            if s.italic {
                look = look.italic();
            }
            if s.code {
                look = look.mono().background(Color(0x80, 0x80, 0x80, 0x30)).chip([3., 1.], 3.).color(Color(0xc0, 0x40, 0x40, 0xff));
            }
            if s.link {
                look = look.underline().color(Color(0x25, 0x63, 0xeb, 0xff));
            }
            if s != Style::default() {
                spans.push((start..start + r.len, look));
            }
            start += r.len;
        }
        spans
    }

    fn split_off(&mut self, at: usize) -> Model {
        self.split_runs(at);
        let mut start = 0;
        let mut index = self.runs.len();
        for (i, r) in self.runs.iter().enumerate() {
            if start == at {
                index = i;
                break;
            }
            start += r.len;
        }
        let runs = self.runs.split_off(index);
        let text = self.text.split_off(at);
        let mut tail = Model { text, runs };
        tail.tidy();
        self.tidy();
        tail
    }

    fn append(&mut self, other: Model) {
        self.text.push_str(&other.text);
        self.runs.extend(other.runs);
        self.tidy();
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Heading(u8),
    Paragraph,
    Bullet,
    Numbered(u32),
    Quote,
    Code,
    Table,
    Image,
    Rule,
}

impl Kind {
    fn is_text(self) -> bool {
        matches!(self, Kind::Heading(_) | Kind::Paragraph | Kind::Bullet | Kind::Numbered(_) | Kind::Quote)
    }
}

struct Block {
    kind: Kind,
    text: RefCell<Option<Signal<String>>>,
    model: Rc<RefCell<Model>>,
    node: RefCell<Option<NodeHandle>>,
    focus_at: Cell<Option<usize>>,
}

#[derive(Clone)]
struct Doc {
    order: Signal<Vec<u64>>,
    blocks: Rc<RefCell<HashMap<u64, Rc<Block>>>>,
    next: Rc<Cell<u64>>,
}

impl Doc {
    fn add(&self, kind: Kind, model: Model) -> u64 {
        let id = self.next.get();
        self.next.set(id + 1);
        self.blocks.borrow_mut().insert(id, Rc::new(Block { kind, text: RefCell::new(None), model: Rc::new(RefCell::new(model)), node: RefCell::new(None), focus_at: Cell::new(None) }));
        id
    }

    fn block(&self, id: u64) -> Rc<Block> {
        self.blocks.borrow()[&id].clone()
    }

    fn neighbour_text(&self, id: u64, step: isize) -> Option<u64> {
        let order = self.order.get();
        let mut at = order.iter().position(|&b| b == id)? as isize;
        loop {
            at += step;
            let other = *order.get(usize::try_from(at).ok()?)?;
            if self.block(other).kind.is_text() {
                return Some(other);
            }
        }
    }

    fn focus(&self, id: u64, at: usize) {
        let block = self.block(id);
        match block.node.borrow().as_ref() {
            Some(node) => {
                node.focus();
                node.set_selection(at, at);
            }
            None => block.focus_at.set(Some(at)),
        }
    }

    fn split(&self, id: u64, at: usize) {
        let block = self.block(id);
        let tail = block.model.borrow_mut().split_off(at);
        set_text(&block);
        rehighlight(&block);
        let kind = match block.kind {
            Kind::Heading(_) | Kind::Quote => Kind::Paragraph,
            other => other,
        };
        let new = self.add(kind, tail);
        let mut order = self.order.get();
        let at_index = order.iter().position(|&b| b == id).unwrap_or(0);
        order.insert(at_index + 1, new);
        self.block(new).focus_at.set(Some(0));
        self.order.set(order);
    }

    fn merge_into_previous(&self, id: u64) -> bool {
        let Some(prev) = self.neighbour_text(id, -1) else { return false };
        let (target, block) = (self.block(prev), self.block(id));
        let join = target.model.borrow().text.len();
        let moved = std::mem::replace(&mut *block.model.borrow_mut(), Model { text: String::new(), runs: Vec::new() });
        target.model.borrow_mut().append(moved);
        set_text(&target);
        rehighlight(&target);
        let mut order = self.order.get();
        order.retain(|&b| b != id);
        self.order.set(order);
        self.blocks.borrow_mut().remove(&id);
        self.focus(prev, join);
        true
    }
}

fn set_text(block: &Block) {
    if let Some(text) = block.text.borrow().as_ref() {
        text.set(block.model.borrow().text.clone());
    }
}

fn text_signal(block: &Block, cx: &mut Context) -> Signal<String> {
    let text = cx.state(block.model.borrow().text.clone());
    *block.text.borrow_mut() = Some(text.clone());
    text
}

fn rehighlight(block: &Block) {
    if let Some(editor) = block.node.borrow().as_ref().and_then(NodeHandle::editor) {
        editor.rehighlight();
    }
}

fn keys(doc: &Doc, id: u64) -> impl FnMut(&mut zgx::input::EventContext) + 'static {
    let doc = doc.clone();
    move |e| {
        let InputEvent::KeyDown { key, modifiers, .. } = &e.event else { return };
        let block = doc.block(id);
        let Some(node) = block.node.borrow().clone() else { return };
        let (anchor, focus) = node.selection().unwrap_or((0, 0));
        let (from, to) = (anchor.min(focus), anchor.max(focus));
        let len = block.model.borrow().text.len();
        let character = match key {
            Key::Character(c) => c.to_lowercase(),
            _ => String::new(),
        };
        let handled = match (key, character.as_str()) {
            (Key::Enter, _) if !modifiers.shift => {
                doc.split(id, focus);
                true
            }
            (Key::Enter, _) => true,
            (Key::Backspace, _) if from == 0 && to == 0 => doc.merge_into_previous(id),
            (Key::ArrowLeft, _) if from == 0 && to == 0 && !modifiers.shift => match doc.neighbour_text(id, -1) {
                Some(prev) => {
                    let end = doc.block(prev).model.borrow().text.len();
                    doc.focus(prev, end);
                    true
                }
                None => false,
            },
            (Key::ArrowRight, _) if from == len && to == len && !modifiers.shift => match doc.neighbour_text(id, 1) {
                Some(next) => {
                    doc.focus(next, 0);
                    true
                }
                None => false,
            },
            (_, "b" | "i" | "e" | "k") if modifiers.control && from < to => {
                let mut model = block.model.borrow_mut();
                match character.as_str() {
                    "b" => model.toggle(from, to, |s| &mut s.bold),
                    "i" => model.toggle(from, to, |s| &mut s.italic),
                    "e" => model.toggle(from, to, |s| &mut s.code),
                    _ => model.toggle(from, to, |s| &mut s.link),
                }
                drop(model);
                rehighlight(&block);
                true
            }
            _ => false,
        };
        if handled {
            e.prevent_default();
            e.stop_propagation();
        }
    }
}

fn text_block(doc: &Doc, id: u64, cx: &mut Context) -> View {
    let block = doc.block(id);
    let value = text_signal(&block, cx);
    let model = block.model.clone();
    let highlighter = move |line: &str, state: u32| {
        let mut m = model.borrow_mut();
        if m.text != line {
            m.reconcile(line);
        }
        (m.spans(), state)
    };
    let (size, weight) = match block.kind {
        Kind::Heading(1) => (28., 700),
        Kind::Heading(2) => (22., 650),
        Kind::Heading(_) => (18., 600),
        _ => (15., 400),
    };
    let mounted = block.clone();
    let line = (size * 1.45f32).ceil();
    let height = cx.state(if std::env::var("SPIKE_FIXED").is_ok() { 80. } else { line + 4. });
    let fitted = height.clone();
    let editor = text_area(format!("Block {id}"), value)
        .grow()
        .flex_basis(0.)
        .min_w(0.)
        .bg(rgba(0))
        .border(0.)
        .p(2.)
        .text_size(size)
        .font_weight(weight)
        .text_color(rgb(0x1f2328))
        .text_wrap(true)
        .reactive_style(move || Styles::new().h(fitted.get()))
        .on_mount(move |node| {
            if let Some(editor) = node.editor() {
                let measured = editor.clone();
                let height = height.clone();
                let model = mounted.model.clone();
                editor.on_drawn(move || {
                    let len = model.borrow().text.len();
                    let area = measured.text_area(0..len);
                    let boxes: Vec<_> = area.into_iter().collect();
                    let (top, bottom) = area.map_or((0., 0.), |a| (a.y, a.y + a.height));
                    let text = area.map_or(line, |a| a.height.max(line));
                    let want = (text + 16.).ceil();
                    if std::env::var("SPIKE_DEBUG").is_ok() && len < 400 {
                        eprintln!("spike: drawn len {len} boxes {} top {top} bottom {bottom} want {want} first {:?}", boxes.len(), boxes.first());
                    }
                    if std::env::var("SPIKE_FIXED").is_err() && (want - height.with_untracked(|h| *h)).abs() > 0.5 {
                        height.set(want);
                    }
                });
            }
            if let Some(at) = mounted.focus_at.take() {
                node.focus();
                node.set_selection(at, at);
            }
            *mounted.node.borrow_mut() = Some(node);
        })
        .span_highlighter(highlighter)
        .on_event(keys(doc, id));
    let marker = match block.kind {
        Kind::Bullet => Some("•".to_string()),
        Kind::Numbered(n) => Some(format!("{n}.")),
        _ => None,
    };
    let body = row().w_full().items_start().gap(6.);
    let body = match (marker, block.kind) {
        (Some(m), _) => body.pl(16.).child(text(m).w(18.).pt(3.).text_size(15.).text_color(rgb(0x57606a))).child(editor),
        (None, Kind::Quote) => body.child(div().w(3.).h_full().min_h(24.).bg(rgb(0xd0d7de))).child(editor),
        _ => body.child(editor),
    };
    let top = if matches!(block.kind, Kind::Heading(_)) { 14. } else { 2. };
    body.mt(top)
}

fn other_block(doc: &Doc, id: u64, picture: &Arc<ImageData>, cx: &mut Context) -> View {
    let block = doc.block(id);
    match block.kind {
        Kind::Code => text_area(format!("Code {id}"), text_signal(&block, cx))
            .w_full()
            .h(block.model.borrow().text.lines().count() as f32 * 19. + 26.)
            .p(12.)
            .my(6.)
            .rounded(6.)
            .bg(rgb(0xf6f8fa))
            .border(1.)
            .border_color(rgb(0xd0d7de))
            .font_family("Consolas")
            .text_size(13.)
            .text_color(rgb(0x1f2328)),
        Kind::Table => {
            let cells = |r: usize| {
                (0..3).fold(row().w_full(), move |row, c| {
                    let label = if r == 0 { format!("Header {}", c + 1) } else { format!("Cell {r},{c}") };
                    row.child(div().grow().flex_basis(0.).border(1.).border_color(rgb(0xd0d7de)).px(8.).py(4.).child(text(label).text_size(14.).text_color(rgb(0x1f2328))))
                })
            };
            (0..4).fold(column().w_full().my(6.), |col, r| col.child(cells(r)))
        }
        Kind::Image => image(format!("Picture {id}"), picture.clone()).w(480.).h(160.).my(6.).rounded(6.),
        _ => div().w_full().h(1.).my(10.).bg(rgb(0xd0d7de)),
    }
}

fn picture() -> Arc<ImageData> {
    let (w, h) = (480u32, 160u32);
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            px.extend_from_slice(&[(x * 255 / w) as u8, (y * 255 / h) as u8, 180, 255]);
        }
    }
    Arc::new(ImageData::new(w, h, px).expect("picture"))
}

fn plain() -> Style {
    Style::default()
}

fn fill(doc: &Doc, count: usize) -> Vec<u64> {
    let b = Style { bold: true, ..plain() };
    let i = Style { italic: true, ..plain() };
    let c = Style { code: true, ..plain() };
    let l = Style { link: true, ..plain() };
    let mut order = Vec::new();
    let mut n = 0;
    while order.len() < count {
        n += 1;
        let section: Vec<(Kind, Model)> = vec![
            (Kind::Heading(1), Model::new(&[(&format!("Section {n}: mixed blocks"), plain())])),
            (Kind::Paragraph, Model::new(&[("Some ", plain()), ("bold", b), (" and ", plain()), ("italic", i), (" text with ", plain()), ("inline code", c), (" and a ", plain()), ("link", l), (". Tiếng Việt có dấu.", plain())])),
            (Kind::Bullet, Model::new(&[("First bullet with ", plain()), ("bold", b), (" words", plain())])),
            (Kind::Bullet, Model::new(&[("Second bullet", plain())])),
            (Kind::Numbered(1), Model::new(&[("Numbered item one", plain())])),
            (Kind::Numbered(2), Model::new(&[("Numbered item ", plain()), ("two", i)])),
            (Kind::Heading(2), Model::new(&[("A smaller heading", plain())])),
            (Kind::Quote, Model::new(&[("A quote that wraps across more than one line when the window is narrow enough to need it, to show wrapping inside one block.", plain())])),
            (Kind::Code, Model::new(&[("fn main() {\n    println!(\"hello\");\n}", plain())])),
            (Kind::Table, Model::new(&[])),
            (Kind::Image, Model::new(&[])),
            (Kind::Rule, Model::new(&[])),
        ];
        for (kind, model) in section {
            if order.len() < count {
                order.push(doc.add(kind, model));
            }
        }
    }
    order
}

struct Line {
    kind: Kind,
    model: Model,
}

struct Lines {
    lines: Vec<Line>,
    text: String,
}

impl Lines {
    fn joined(&self) -> String {
        self.lines.iter().map(|l| l.model.text.as_str()).collect::<Vec<_>>().join("\n")
    }

    fn locate(&self, at: usize) -> (usize, usize) {
        let mut start = 0;
        for (i, l) in self.lines.iter().enumerate() {
            let end = start + l.model.text.len();
            if at <= end {
                return (i, at - start);
            }
            start = end + 1;
        }
        (self.lines.len().saturating_sub(1), 0)
    }

    fn reconcile(&mut self, new: &str) {
        if new == self.text {
            return;
        }
        let fresh: Vec<&str> = new.split('\n').collect();
        if fresh.len() == self.lines.len() {
            for (line, text) in self.lines.iter_mut().zip(&fresh) {
                if line.model.text != *text {
                    line.model.reconcile(text);
                }
            }
        } else {
            let old: Vec<String> = self.lines.iter().map(|l| l.model.text.clone()).collect();
            let head = old.iter().zip(&fresh).take_while(|(a, b)| a.as_str() == **b).count();
            let room = old.len().min(fresh.len()) - head;
            let tail = old.iter().rev().zip(fresh.iter().rev()).take(room).take_while(|(a, b)| a.as_str() == **b).count();
            let kind = self.lines.get(head).map_or(Kind::Paragraph, |l| l.kind);
            let made: Vec<Line> = fresh[head..fresh.len() - tail].iter().map(|t| Line { kind, model: Model::new(&[(t, plain())]) }).collect();
            self.lines.splice(head..old.len() - tail, made);
        }
        self.text = new.to_string();
    }
}

fn doc_mode(cx: &mut zgx_desktop::WindowContext, count: usize, started: Instant, autoscroll: bool) {
    let b = Style { bold: true, ..plain() };
    let i = Style { italic: true, ..plain() };
    let c = Style { code: true, ..plain() };
    let l = Style { link: true, ..plain() };
    let mut lines = Vec::new();
    let mut n = 0;
    while lines.len() < count {
        n += 1;
        let section: Vec<(Kind, Model)> = vec![
            (Kind::Heading(1), Model::new(&[(&format!("Section {n}: mixed blocks"), plain())])),
            (Kind::Paragraph, Model::new(&[("Some ", plain()), ("bold", b), (" and ", plain()), ("italic", i), (" text with ", plain()), ("inline code", c), (" and a ", plain()), ("link", l), (". Tiếng Việt có dấu, and a long tail so this paragraph wraps onto a second line in an ordinary window width.", plain())])),
            (Kind::Bullet, Model::new(&[("First bullet with ", plain()), ("bold", b), (" words", plain())])),
            (Kind::Bullet, Model::new(&[("Second bullet", plain())])),
            (Kind::Numbered(1), Model::new(&[("Numbered item one", plain())])),
            (Kind::Numbered(2), Model::new(&[("Numbered item ", plain()), ("two", i)])),
            (Kind::Heading(2), Model::new(&[("A smaller heading", plain())])),
            (Kind::Quote, Model::new(&[("A quote that wraps across more than one line when the window is narrow enough to need it.", plain())])),
            (Kind::Code, Model::new(&[("fn main() {", plain())])),
            (Kind::Code, Model::new(&[("    println!(\"hello\");", plain())])),
            (Kind::Code, Model::new(&[("}", plain())])),
        ];
        for (kind, model) in section {
            if lines.len() < count {
                lines.push(Line { kind, model });
            }
        }
    }
    let mut doc = Lines { lines, text: String::new() };
    doc.text = doc.joined();
    let value = cx.ui.signal(doc.text.clone());
    let doc = Rc::new(RefCell::new(doc));
    let editor_node: Rc<RefCell<Option<NodeHandle>>> = Rc::new(RefCell::new(None));

    let watched = value.clone();
    let synced = doc.clone();
    let _sync = cx.ui.runtime.effect(move || {
        let text = watched.get();
        synced.borrow_mut().reconcile(&text);
    });

    std::mem::forget(_sync);
    let shading = doc.clone();
    let highlighter = move |line: &str, state: u32| {
        let mut doc = shading.borrow_mut();
        let index = state as usize;
        let Some(entry) = doc.lines.get_mut(index) else { return (Vec::new(), state + 1) };
        if entry.model.text != line {
            entry.model.reconcile(line);
        }
        let mut spans = Vec::new();
        match entry.kind {
            Kind::Heading(1) => spans.push((0..line.len(), SpanStyle::default().size(28.).line_height(40.).weight(700))),
            Kind::Heading(_) => spans.push((0..line.len(), SpanStyle::default().size(22.).line_height(32.).weight(650))),
            Kind::Code => spans.push((0..line.len(), SpanStyle::default().mono())),
            _ => {}
        }
        spans.extend(entry.model.spans());
        (spans, state + 1)
    };
    let kinds = doc.clone();
    let insets = move |index: usize, _: &str, _: u32| {
        let kind = kinds.borrow().lines.get(index).map_or(Kind::Paragraph, |l| l.kind);
        match kind {
            Kind::Heading(_) => zgx::widgets::LineInset::new(0., 16., 4.),
            Kind::Bullet | Kind::Numbered(_) => zgx::widgets::LineInset::new(28., 2., 2.),
            Kind::Quote => zgx::widgets::LineInset::new(16., 4., 4.),
            Kind::Code => zgx::widgets::LineInset::new(12., 0., 0.).in_group(1).unwrapped(),
            _ => zgx::widgets::LineInset::new(0., 4., 4.),
        }
    };
    let marked = doc.clone();
    let marks = move |index: usize, _: &str, _: u32| {
        let kind = marked.borrow().lines.get(index).map_or(Kind::Paragraph, |l| l.kind);
        let grey = Color(0x57, 0x60, 0x6a, 0xff);
        match kind {
            Kind::Bullet => {
                let mut m = zgx::widgets::LineMark::new(8., 0., 16., 21., Color(0, 0, 0, 0));
                m.label = Some((Arc::from("•"), grey, 15.));
                vec![m]
            }
            Kind::Numbered(n) => {
                let mut m = zgx::widgets::LineMark::new(4., 0., 20., 21., Color(0, 0, 0, 0));
                m.label = Some((Arc::from(format!("{n}.").as_str()), grey, 15.));
                vec![m]
            }
            Kind::Quote => vec![zgx::widgets::LineMark::new(0., 0., 3., 21., Color(0xd0, 0xd7, 0xde, 0xff))],
            Kind::Code => vec![zgx::widgets::LineMark::new(0., 0., 700., 21., Color(0xf6, 0xf8, 0xfa, 0xff))],
            _ => Vec::new(),
        }
    };

    let keyed_doc = doc.clone();
    let keyed_node = editor_node.clone();
    let keys = move |e: &mut zgx::input::EventContext| {
        let InputEvent::KeyDown { key, modifiers, .. } = &e.event else { return };
        let Some(node) = keyed_node.borrow().clone() else { return };
        let Some(editor) = node.editor() else { return };
        let (anchor, focus) = editor.selection();
        let (from, to) = (anchor.min(focus), anchor.max(focus));
        let handled = match key {
            Key::Enter if !modifiers.shift && from == to => {
                let mut d = keyed_doc.borrow_mut();
                let (line, col) = d.locate(from);
                let tail = d.lines[line].model.split_off(col);
                let kind = match d.lines[line].kind {
                    Kind::Heading(_) | Kind::Quote => Kind::Paragraph,
                    other => other,
                };
                d.lines.insert(line + 1, Line { kind, model: tail });
                d.text = d.joined();
                drop(d);
                editor.replace_text(from..from, "\n");
                editor.set_selection(from + 1, from + 1);
                true
            }
            Key::Backspace if from == to => {
                let mut d = keyed_doc.borrow_mut();
                let (line, col) = d.locate(from);
                if col == 0 && line > 0 {
                    let moved = d.lines.remove(line).model;
                    d.lines[line - 1].model.append(moved);
                    d.text = d.joined();
                    drop(d);
                    editor.replace_text(from - 1..from, "");
                    editor.set_selection(from - 1, from - 1);
                    true
                } else {
                    false
                }
            }
            Key::Character(c) if modifiers.control && from < to && matches!(c.to_lowercase().as_str(), "b" | "i" | "e") => {
                let mut d = keyed_doc.borrow_mut();
                let (l0, c0) = d.locate(from);
                let (l1, c1) = d.locate(to);
                for line in l0..=l1 {
                    let len = d.lines[line].model.text.len();
                    let (s, e2) = (if line == l0 { c0 } else { 0 }, if line == l1 { c1 } else { len });
                    let m = &mut d.lines[line].model;
                    match c.to_lowercase().as_str() {
                        "b" => m.toggle(s, e2, |s| &mut s.bold),
                        "i" => m.toggle(s, e2, |s| &mut s.italic),
                        _ => m.toggle(s, e2, |s| &mut s.code),
                    }
                }
                drop(d);
                editor.rehighlight();
                true
            }
            _ => false,
        };
        if handled {
            e.prevent_default();
            e.stop_propagation();
        }
    };

    let mounted = editor_node.clone();
    let view = text_area("Document", value)
        .w_full()
        .h_full()
        .px(40.)
        .py(24.)
        .bg(rgb(0xffffff))
        .border(0.)
        .font_family("Segoe UI")
        .text_size(15.)
        .text_color(rgb(0x1f2328))
        .text_wrap(true)
        .span_highlighter(highlighter)
        .line_insets(insets)
        .line_marks(marks)
        .on_event(keys)
        .on_mount(move |node| {
            node.after_layout(move || eprintln!("spike: doc mode {count} lines laid out {:.1} ms after start", started.elapsed().as_secs_f64() * 1000.));
            *mounted.borrow_mut() = Some(node);
        });
    cx.render(view);
    if autoscroll {
        let node = editor_node.clone();
        cx.tasks.spawn(async move {
            zgx::timer::sleep(Duration::from_millis(1500)).await;
            let Some(editor) = node.borrow().as_ref().and_then(NodeHandle::editor) else { return };
            let mut steps = Vec::new();
            for pass in 0..2 {
                for i in 0..600 {
                    let t = Instant::now();
                    let y = if pass == 0 { i as f32 * 40. } else { (600 - i) as f32 * 40. };
                    editor.set_scroll_offset(y);
                    zgx::timer::sleep(Duration::from_millis(16)).await;
                    steps.push(t.elapsed().as_secs_f64() * 1000.);
                }
            }
            steps.sort_by(f64::total_cmp);
            let pct = |p: f64| steps[((steps.len() as f64 - 1.) * p) as usize];
            eprintln!("spike: doc mode {} scroll steps of 40 pt, step time p50 {:.1} ms p95 {:.1} ms p99 {:.1} ms max {:.1} ms (16 ms sleep each)", steps.len(), pct(0.5), pct(0.95), pct(0.99), pct(1.0));
        });
    }
    if std::env::var("SPIKE_TYPE").is_ok() {
        let node = editor_node.clone();
        cx.tasks.spawn(async move {
            zgx::timer::sleep(Duration::from_millis(1500)).await;
            let Some(editor) = node.borrow().as_ref().and_then(NodeHandle::editor) else { return };
            let mut times = Vec::new();
            for k in 0..200 {
                let at = editor.selection().1.max(40 + k);
                let t = Instant::now();
                editor.replace_text(at..at, "x");
                times.push(t.elapsed().as_secs_f64() * 1000.);
                zgx::timer::sleep(Duration::from_millis(16)).await;
            }
            times.sort_by(f64::total_cmp);
            let pct = |p: f64| times[((times.len() as f64 - 1.) * p) as usize];
            eprintln!("spike: doc mode 200 inserts, replace_text p50 {:.2} ms p95 {:.2} ms max {:.2} ms", pct(0.5), pct(0.95), pct(1.0));
        });
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let started = Instant::now();
    let count: usize = std::env::var("SPIKE_BLOCKS").ok().and_then(|v| v.parse().ok()).unwrap_or(200);
    let autoscroll = std::env::var("SPIKE_AUTOSCROLL").is_ok();
    let doc_mode_on = std::env::var("SPIKE_MODE").is_ok_and(|m| m == "doc");
    Application::new()
        .window(WindowOptions { title: "md block spike".into(), width: 1000., height: 800., ..Default::default() })
        .run(move |cx| {
            if doc_mode_on {
                doc_mode(cx, count, started, autoscroll);
                return;
            }
            let ui = &cx.ui;
            let doc = Doc { order: ui.signal(Vec::new()), blocks: Rc::new(RefCell::new(HashMap::new())), next: Rc::new(Cell::new(1)) };
            let order = fill(&doc, count);
            doc.order.set(order);
            let offset = ui.signal(0f32);
            let pic = picture();
            let list_doc = doc.clone();
            let keys_doc = doc.clone();
            let list = keyed(move || keys_doc.order.get(), move |id, cx| {
                if list_doc.block(id).kind.is_text() { text_block(&list_doc, id, cx) } else { other_block(&list_doc, id, &pic, cx) }
            });
            let view = scroll(offset.clone())
                .w_full()
                .h_full()
                .bg(rgb(0xffffff))
                .font_family("Segoe UI")
                .child(column().w_full().max_w(820.).px(40.).py(24.).child(list))
                .on_mount(move |node| {
                    node.after_layout(move || eprintln!("spike: {count} blocks laid out {:.1} ms after start", started.elapsed().as_secs_f64() * 1000.));
                });
            cx.render(view);
            if autoscroll {
                cx.tasks.spawn(async move {
                    zgx::timer::sleep(Duration::from_millis(1500)).await;
                    let mut steps = Vec::new();
                    for pass in 0..2 {
                        for i in 0..600 {
                            let t = Instant::now();
                            let y = if pass == 0 { i as f32 * 40. } else { (600 - i) as f32 * 40. };
                            offset.set(y);
                            zgx::timer::sleep(Duration::from_millis(16)).await;
                            steps.push(t.elapsed().as_secs_f64() * 1000.);
                        }
                    }
                    steps.sort_by(f64::total_cmp);
                    let pct = |p: f64| steps[((steps.len() as f64 - 1.) * p) as usize];
                    eprintln!("spike: {} scroll steps of 40 pt, step time p50 {:.1} ms p95 {:.1} ms p99 {:.1} ms max {:.1} ms (16 ms sleep each)", steps.len(), pct(0.5), pct(0.95), pct(0.99), pct(1.0));
                });
            }
        })
}
