use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use docx_edit::Loc;
use docx_layout::hit::{CaretRect, VerticalDirection};
use zgx::canvas::Path;
use zgx::compose::NodeHandle;
use zgx::compose::prelude::*;
use zgx::cursor::Cursor;
use zgx::input::{EventContext, InputEvent, Key, Modifiers, PointerButton};
use zgx::reactive::Signal;
use zgx::scene::{CanvasView, Color, Rect};
use zgx::theme::Themes;

use super::clipboard;
use super::engine::{Change, Changes, ClipParagraph, Engine, Layout, Selection};
use super::engine::find::Query;
use super::engine::formatting::{Command, Formatting, List, Marks, StyleList};
use super::find::{self, Search};
use super::host::{Host, Update};
use super::paint::{Band, BandKey, Glyphs, Images, paint_bands, paint_cover, paint_sheet};
use super::toolbar::toolbar;
use super::view::pixel_scale;
use crate::xlsx::find::Mode;
use crate::app::{self, App, Landed, Writing, Written};
use crate::theme;

const MARGIN: f32 = 24.;
const GAP: f32 = 16.;
const LINE: f32 = 48.;
const BLEED: f32 = 8.;
const BLINK: Duration = Duration::from_millis(530);
const SELECTION: Color = Color(51, 144, 255, 80);
const MATCH: Color = Color(255, 200, 0, 90);
const CLEAR: Color = Color(0, 0, 0, 0);

#[derive(Clone, PartialEq, Eq, Hash)]
enum Layer {
    Sheet,
    Band(BandKey),
    Cover,
}

struct Painted {
    version: u64,
    bands: Vec<(Band, u64)>,
}

#[derive(Clone, PartialEq)]
struct Caret {
    anchor: Loc,
    head: Loc,
    upstream: bool,
    goal_x: Option<f64>,
}

pub struct Pages {
    host: Host,
    layout: Layout,
    versions: Vec<u64>,
    painted: Vec<Painted>,
    stamps: u64,
    glyphs: Glyphs,
    images: Images,
    frames: Vec<Rect>,
    width: f32,
    height: f32,
    caret: Option<Caret>,
    depth: usize,
    sent: u64,
    done: u64,
    edited_at: u64,
    selected_at: u64,
    adopted: u64,
    known: Option<Selection>,
    deferred: Vec<(Key, Modifiers, f32)>,
    saved_job: u64,
    copied: Option<(String, Vec<ClipParagraph>)>,
    pending: Option<Marks>,
    styles: StyleList,
    matches: Vec<Selection>,
    match_rects: Vec<Rect>,
}

impl Pages {
    pub fn new(host: Host, update: Update) -> Self {
        let mut pages = Self {
            host,
            layout: Layout::default(),
            versions: Vec::new(),
            painted: Vec::new(),
            stamps: 0,
            glyphs: Glyphs::default(),
            images: Images::default(),
            frames: Vec::new(),
            width: 0.,
            height: 0.,
            caret: None,
            depth: update.depth,
            sent: 0,
            done: 0,
            edited_at: 0,
            selected_at: 0,
            adopted: 0,
            known: update.selection.clone(),
            deferred: Vec::new(),
            saved_job: 0,
            copied: None,
            pending: None,
            styles: update.styles,
            matches: Vec::new(),
            match_rects: Vec::new(),
        };
        pages.glyphs.add(update.outlines);
        pages.take_layout(update.layout);
        pages.place_pages();
        pages.caret = pages.layout.first().map(|at| Caret { anchor: at.clone(), head: at, upstream: false, goal_x: None });
        pages
    }

    pub fn host(&self) -> &Host {
        &self.host
    }

    fn take_layout(&mut self, changes: Changes) {
        let changed = self.layout.apply_returning_changed_pages(changes);
        self.versions.resize(self.layout.pages().len(), 0);
        for index in changed {
            self.versions[index] += 1;
        }
    }

    fn version(&self, index: usize) -> u64 {
        self.versions.get(index).copied().unwrap_or(0)
    }

    fn bands(&mut self, index: usize) -> &[(Band, u64)] {
        let version = self.version(index);
        if self.painted.len() <= index {
            self.painted.resize_with(index + 1, || Painted { version: u64::MAX, bands: Vec::new() });
        }
        if self.painted[index].version != version
            && let Some(page) = self.layout.pages().get(index)
        {
            let old = std::mem::take(&mut self.painted[index].bands);
            let mut stamps = self.stamps;
            let bands = paint_bands(page, &self.glyphs, &mut self.images)
                .into_iter()
                .map(|band| {
                    let kept = old.iter().find(|(was, _)| was.key == band.key && was.canvas == band.canvas);
                    let stamp = kept.map_or_else(
                        || {
                            stamps += 1;
                            stamps
                        },
                        |(_, stamp)| *stamp,
                    );
                    (band, stamp)
                })
                .collect();
            self.stamps = stamps;
            self.painted[index] = Painted { version, bands };
        }
        &self.painted[index].bands
    }

    fn band(&mut self, index: usize, key: &BandKey) -> Option<&(Band, u64)> {
        self.bands(index).iter().find(|(band, _)| band.key == *key)
    }

    fn layers(&mut self, zoom: f32, scroll: (f32, f32), height: f32) -> Vec<(usize, Layer)> {
        let margin = height / zoom / 2.;
        let (from, to) = (scroll.1 - margin, scroll.1 + height / zoom + margin);
        let mut layers = Vec::new();
        for index in self.visible(zoom, scroll, height) {
            let y = self.frames[index].y;
            layers.push((index, Layer::Sheet));
            for (band, _) in self.bands(index) {
                let top = y + band.origin_y as f32;
                if top + band.inked.end >= from && top + band.inked.start <= to {
                    layers.push((index, Layer::Band(band.key.clone())));
                }
            }
            layers.push((index, Layer::Cover));
        }
        layers
    }

    pub fn absorb(&mut self, update: Update) -> Option<Change> {
        self.take_layout(update.layout);
        self.glyphs.add(update.outlines);
        self.done = update.done;
        let before_save = update.done < self.saved_job;
        if !before_save {
            self.depth = update.depth;
        }
        if (self.selected_at..=self.edited_at).contains(&update.done) && update.done > self.adopted {
            self.adopted = update.done;
            if let Some((anchor, head)) = update.selection.clone() {
                self.caret = Some(Caret { anchor, head, upstream: false, goal_x: None });
            }
            self.known = update.selection;
        }
        let synced = self.caret.as_ref().map(|caret| (caret.anchor.clone(), caret.head.clone())) == self.known;
        self.pending = update.pending.filter(|_| synced);
        self.place_pages();
        update.change.filter(|_| !before_save)
    }

    pub fn formatting(&self) -> Formatting {
        let Some(caret) = &self.caret else { return Formatting::default() };
        let mut formatting = self.layout.formatting(&caret.anchor, &caret.head);
        if let Some(pending) = &self.pending {
            formatting.marks = pending.clone();
        }
        formatting
    }

    pub fn styles(&self) -> StyleList {
        self.styles.clone()
    }

    pub fn format(&mut self, command: Command) {
        self.edit(move |engine| engine.format(command));
    }

    pub fn heading(&self, level: u8) -> Option<Command> {
        let (id, name) = (format!("Heading{level}"), format!("Heading {level}"));
        let style = self.styles.iter().find(|style| style.id == id || style.name.eq_ignore_ascii_case(&name))?;
        Some(Command::Style(style.id.clone()))
    }

    fn in_list(&self) -> bool {
        self.formatting().look.list.is_some()
    }

    pub fn find(&mut self, query: &Query) {
        self.matches = if query.text.is_empty() { Vec::new() } else { self.layout.find(query) };
        self.match_rects = self.matches.iter().flat_map(|(from, to)| self.rects(from, to)).collect();
    }

    pub fn matches(&self) -> (Option<usize>, usize) {
        let here = self.caret.as_ref().map(|caret| (caret.anchor.clone(), caret.head.clone()));
        (self.matches.iter().position(|found| Some(found) == here.as_ref()), self.matches.len())
    }

    pub fn step_match(&mut self, forward: bool) {
        let Some(caret) = &self.caret else { return };
        let layout = &self.layout;
        let found = if forward {
            self.matches.iter().find(|(from, _)| layout.order(from, &caret.head).is_gt())
        } else {
            let start = if layout.order(&caret.anchor, &caret.head).is_le() { &caret.anchor } else { &caret.head };
            self.matches.iter().rev().find(|(from, _)| layout.order(from, start).is_lt())
        };
        let Some((from, to)) = found.or(if forward { self.matches.first() } else { self.matches.last() }).cloned() else { return };
        self.put(from, false, false, None);
        self.put(to, true, false, None);
        self.select_now();
    }

    pub fn replace(&mut self, query: Query, with: String, all: bool) {
        let here = self.caret.as_ref().map(|caret| (caret.anchor.clone(), caret.head.clone()));
        let targets: Vec<Selection> = match all {
            true => self.matches.clone(),
            false => self.matches.iter().filter(|found| Some(*found) == here.as_ref()).cloned().collect(),
        };
        if targets.is_empty() {
            self.step_match(true);
            return;
        }
        self.edit(move |engine| engine.replace(&query, targets, &with));
    }

    pub fn save(&mut self, path: PathBuf) -> Writing {
        let (sender, receiver) = zgx::task::latest();
        self.saved_job = self.run(move |engine| {
            let written = engine.flushed().and_then(|(doc, source)| super::save::save(doc, source)).and_then(|saved| {
                app::write_file(&path, &saved.bytes)?;
                Ok(Written { bytes: saved.bytes, depth: engine.depth(), dropped: saved.dropped })
            });
            sender.send(written);
            Ok(())
        });
        receiver
    }

    pub fn saved(&mut self, depth: usize) -> Landed {
        if self.edited_at > self.saved_job {
            return Landed::EditsPending;
        }
        self.depth = depth;
        Landed::Current
    }

    fn run(&mut self, job: impl FnOnce(&mut Engine) -> Result<(), String> + Send + 'static) -> u64 {
        self.host.run(job);
        self.sent += 1;
        self.sent
    }

    fn select_now(&mut self) {
        let Some(caret) = &self.caret else { return };
        let selection = (caret.anchor.clone(), caret.head.clone());
        self.known = Some(selection.clone());
        self.selected_at = self.run(move |engine| {
            engine.select(selection.0, selection.1);
            Ok(())
        });
    }

    pub fn edit(&mut self, job: impl FnOnce(&mut Engine) -> Result<(), String> + Send + 'static) {
        let caught_up = self.done >= self.edited_at;
        let moved = self.caret.as_ref().map(|caret| (caret.anchor.clone(), caret.head.clone())) != self.known;
        if caught_up && moved {
            self.select_now();
        }
        self.edited_at = self.run(job);
    }

    pub fn navigate(&mut self, key: &Key, modifiers: Modifiers, screen: f32) -> bool {
        let navigation = matches!(
            key,
            Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown | Key::Home | Key::End | Key::PageUp | Key::PageDown
        );
        if navigation && self.done < self.edited_at {
            self.deferred.push((key.clone(), modifiers, screen));
            return true;
        }
        navigation && self.key(key, modifiers, screen)
    }

    pub fn replay(&mut self) -> bool {
        if self.done < self.edited_at || self.deferred.is_empty() {
            return false;
        }
        for (key, modifiers, screen) in std::mem::take(&mut self.deferred) {
            self.key(&key, modifiers, screen);
        }
        true
    }

    fn copy(&mut self, cut: bool) -> Result<Option<(String, String)>, String> {
        let (sender, receiver) = std::sync::mpsc::channel();
        self.edit(move |engine| {
            let _ = sender.send(if cut { engine.cut() } else { engine.copy() });
            Ok(())
        });
        let copied = receiver.recv().map_err(|_| "the Word engine stopped".to_owned())??;
        if copied.is_empty() {
            return Ok(None);
        }
        let text = clipboard::plain(&copied);
        let html = clipboard::html(&copied);
        self.copied = Some((text.clone(), copied));
        Ok(Some((text, html)))
    }

    fn paste(&mut self, text: String, html: Option<String>) {
        let (paragraphs, exact) = match &self.copied {
            Some((copied, paragraphs)) if clipboard::same_text(copied, &text) => (paragraphs.clone(), true),
            _ => match html.map(|html| clipboard::from_html(&html)).filter(|pasted| !pasted.is_empty()) {
                Some(pasted) => (pasted, false),
                None => (clipboard::from_text(&text), false),
            },
        };
        self.edit(move |engine| engine.paste(paragraphs, exact));
    }

    pub fn select_all(&mut self) {
        if let (Some(first), Some(last)) = (self.layout.first(), self.layout.last()) {
            self.put(first, false, false, None);
            self.put(last, true, false, None);
        }
    }

    pub fn depth(&self) -> usize {
        self.depth
    }

    fn place_pages(&mut self) {
        let sizes: Vec<(f32, f32)> =
            self.layout.pages().iter().map(|page| (page.width.as_f64().unwrap_or(0.) as f32, page.height.as_f64().unwrap_or(0.) as f32)).collect();
        let widest = sizes.iter().map(|size| size.0).fold(0., f32::max);
        let mut top = MARGIN;
        self.frames = sizes
            .into_iter()
            .map(|(w, h)| {
                let frame = Rect::new(MARGIN + (widest - w) / 2., top, w, h);
                top += h + GAP;
                frame
            })
            .collect();
        self.width = widest + 2. * MARGIN;
        self.height = top - GAP + MARGIN;
    }

    pub fn page_count(&self) -> usize {
        self.frames.len()
    }

    pub fn page_at(&self, y: f32) -> usize {
        self.frames.partition_point(|frame| frame.y + frame.height + GAP / 2. < y).min(self.frames.len().saturating_sub(1))
    }

    fn origin(&self, zoom: f32, (sx, sy): (f32, f32), width: f32) -> (f32, f32) {
        let x = if self.width * zoom <= width { (width - self.width * zoom) / 2. } else { -sx * zoom };
        (x, -sy * zoom)
    }

    fn visible(&self, zoom: f32, (_, sy): (f32, f32), height: f32) -> Vec<usize> {
        let bottom = sy + height / zoom;
        (self.page_at(sy)..self.frames.len()).take_while(|&i| self.frames[i].y < bottom).collect()
    }

    fn spot(&self, x: f32, y: f32) -> Option<(usize, f64, f64)> {
        let page = self.page_at(y);
        let frame = self.frames.get(page)?;
        let local = |v: f32, size: f32| f64::from(v.clamp(0., size - 0.5));
        Some((page, local(x - frame.x, frame.width), local(y - frame.y, frame.height)))
    }

    fn hit(&self, x: f32, y: f32) -> Option<Loc> {
        let (page, x, y) = self.spot(x, y)?;
        self.layout.hit(page, x, y)
    }

    fn click(&mut self, x: f32, y: f32, extend: bool) -> bool {
        let Some(head) = self.hit(x, y) else { return false };
        self.put(head, extend, false, None);
        let Some((page, x, y)) = self.spot(x, y).filter(|_| self.done < self.edited_at) else {
            self.select_now();
            return true;
        };
        let job = self.run(move |engine| {
            engine.select_at(page, x, y, extend);
            Ok(())
        });
        (self.selected_at, self.edited_at) = (job, job);
        true
    }

    fn caret_rect(&self, caret: &Caret) -> Option<Rect> {
        let rect = if caret.upstream { self.layout.caret_after(&caret.head) } else { None }.or_else(|| self.layout.caret(&caret.head))?;
        self.in_document(&rect)
    }

    fn in_document(&self, rect: &CaretRect) -> Option<Rect> {
        let frame = self.frames.get(rect.page_index)?;
        Some(Rect::new(frame.x + rect.x as f32, frame.y + rect.y as f32, 0., rect.height as f32))
    }

    fn selection(&self) -> Vec<Rect> {
        let Some(caret) = self.caret.as_ref().filter(|caret| caret.anchor != caret.head) else { return Vec::new() };
        self.rects(&caret.anchor, &caret.head)
    }

    fn rects(&self, from: &Loc, to: &Loc) -> Vec<Rect> {
        self.layout
            .range_rects(from, to)
            .into_iter()
            .filter_map(|rect| {
                let frame = self.frames.get(rect.page_index)?;
                Some(Rect::new(frame.x + rect.x as f32, frame.y + rect.y as f32, rect.width as f32, rect.height as f32))
            })
            .collect()
    }

    fn put(&mut self, head: Loc, extend: bool, upstream: bool, goal_x: Option<f64>) {
        self.pending = None;
        let anchor = match &self.caret {
            Some(caret) if extend => caret.anchor.clone(),
            _ => head.clone(),
        };
        self.caret = Some(Caret { anchor, head, upstream, goal_x });
    }

    fn key(&mut self, key: &Key, modifiers: Modifiers, screen: f32) -> bool {
        let Some(caret) = self.caret.clone() else { return false };
        let (extend, word) = (modifiers.shift, modifiers.control);
        let layout = &self.layout;
        let collapsed = caret.anchor == caret.head;
        let edge = |forward: bool| {
            let before = layout.order(&caret.anchor, &caret.head).is_le();
            if before == forward { caret.head.clone() } else { caret.anchor.clone() }
        };
        let (head, upstream, goal_x) = match key {
            Key::ArrowLeft | Key::ArrowRight if !extend && !collapsed => (edge(*key == Key::ArrowRight), false, None),
            Key::ArrowLeft => (layout.step(&caret.head, false, word).unwrap_or(caret.head), false, None),
            Key::ArrowRight => (layout.step(&caret.head, true, word).unwrap_or(caret.head), false, None),
            Key::ArrowUp | Key::ArrowDown if word => return false,
            Key::ArrowUp | Key::ArrowDown => {
                let direction = if *key == Key::ArrowUp { VerticalDirection::Up } else { VerticalDirection::Down };
                match layout.vertical_move(&caret.head, direction, caret.goal_x) {
                    Some((head, goal)) => (head, false, Some(goal)),
                    None => (caret.head, false, caret.goal_x),
                }
            }
            Key::Home if word => (layout.first().unwrap_or(caret.head), false, None),
            Key::End if word => (layout.last().unwrap_or(caret.head), false, None),
            Key::Home => (layout.line_edge(&caret.head, caret.upstream, false).unwrap_or(caret.head), false, None),
            Key::End => {
                let end = layout.line_edge(&caret.head, caret.upstream, true).unwrap_or(caret.head);
                let upstream = !layout.is_paragraph_end(&end);
                (end, upstream, None)
            }
            Key::PageUp | Key::PageDown => {
                let Some(rect) = self.caret_rect(&caret) else { return false };
                let step = if *key == Key::PageUp { -screen } else { screen };
                let x = caret.goal_x.map_or(rect.x, |goal| self.frames[self.page_at(rect.y)].x + goal as f32);
                let head = self.hit(x, (rect.y + rect.height / 2. + step).clamp(0., self.height)).unwrap_or(caret.head);
                (head, false, caret.goal_x)
            }
            _ => return false,
        };
        self.put(head, extend, upstream, goal_x);
        true
    }
}

pub fn viewer(app: &App, pages: Rc<RefCell<Pages>>, themes: Rc<Themes>) -> View {
    let app = app.clone();
    component(move |cx| {
        let size = cx.state((0_f32, 0_f32));
        let moved = cx.state(0_u64);
        let shown = cx.state(true);
        let node: Rc<RefCell<Option<NodeHandle>>> = Rc::default();
        let proxy: Rc<RefCell<Option<NodeHandle>>> = Rc::default();
        cx.tasks().spawn({
            let (moved, shown) = (moved.clone(), shown.clone());
            async move {
                let mut seen = moved.with_untracked(|m| *m);
                loop {
                    zgx::timer::sleep(BLINK).await;
                    let now = moved.with_untracked(|m| *m);
                    if now == seen {
                        shown.set(!shown.with_untracked(|s| *s));
                    } else {
                        seen = now;
                        shown.set(true);
                    }
                }
            }
        });

        let backdrop = {
            let (app, size, themes) = (app.clone(), size.clone(), themes.clone());
            canvas(move |(w, h): (f32, f32)| {
                app.viewport.set((w, h));
                if size.with_untracked(|s| *s) != (w, h) {
                    size.set((w, h));
                }
                let mut canvas = Canvas::new();
                canvas.fill(Path::rectangle(Rect::new(0., 0., w, h)), rgb(theme::current(&themes).backdrop));
                canvas
            })
            .absolute()
            .left(0.)
            .top(0.)
            .w_full()
            .h_full()
        };

        let sheets = {
            let (app, pages, size) = (app.clone(), pages.clone(), size.clone());
            let build = {
                let (app, pages, size) = (app.clone(), pages.clone(), size.clone());
                move |(index, layer): (usize, Layer), cx: &mut zgx::compose::Context| match layer {
                    Layer::Band(key) => band_view(cx, &app, &pages, &size, index, key),
                    layer => page_view(cx, &app, &pages, &size, index, layer == Layer::Sheet),
                }
            };
            keyed(
                move || {
                    app.revision.get();
                    let (zoom, scroll, (_, h)) = (app.zoom.get(), app.scroll.get(), size.get());
                    pages.borrow_mut().layers(zoom, scroll, h)
                },
                build,
            )
            .absolute()
            .left(0.)
            .top(0.)
            .w_full()
            .h_full()
        };

        let highlight = {
            let (app, pages, size, moved) = (app.clone(), pages.clone(), size.clone(), moved.clone());
            canvas(move |_| {
                moved.get();
                app.revision.get();
                let (zoom, scroll, (w, _)) = (app.zoom.get(), app.scroll.get(), size.get());
                let mut canvas = Canvas::new();
                let pages = pages.borrow();
                let (x, y) = pages.origin(zoom, scroll, w);
                let on_screen = |rect: &Rect| Path::rectangle(Rect::new(x + rect.x * zoom, y + rect.y * zoom, rect.width * zoom, rect.height * zoom));
                for rect in &pages.match_rects {
                    canvas.fill(on_screen(rect), MATCH);
                }
                for rect in pages.selection() {
                    canvas.fill(on_screen(&rect), SELECTION);
                }
                canvas
            })
            .absolute()
            .left(0.)
            .top(0.)
            .w_full()
            .h_full()
            .pointer_events(false)
        };

        let caret = {
            let (app, pages, size, moved, shown) = (app.clone(), pages.clone(), size.clone(), moved.clone(), shown.clone());
            div().absolute().bg(rgb(0)).pointer_events(false).reactive_style(move || {
                moved.get();
                app.revision.get();
                let (zoom, scroll, (w, _), on) = (app.zoom.get(), app.scroll.get(), size.get(), shown.get());
                let pages = pages.borrow();
                let rect = pages.caret.as_ref().filter(|caret| caret.anchor == caret.head).and_then(|caret| pages.caret_rect(caret));
                match rect {
                    Some(rect) if on => {
                        let (x, y) = pages.origin(zoom, scroll, w);
                        Styles::new().left((x + rect.x * zoom).round()).top(y + rect.y * zoom).w(zoom.max(1.).round()).h(rect.height * zoom).visible()
                    }
                    _ => Styles::new().left(0.).top(0.).w(0.).h(0.).invisible(),
                }
            })
        };

        let typed = cx.state(String::new());
        let composing = cx.state(false);
        let seen: Rc<RefCell<String>> = Rc::default();
        let commit = {
            let (app, pages, moved, typed, seen, proxy) = (app.clone(), pages.clone(), moved.clone(), typed.clone(), seen.clone(), proxy.clone());
            cx.runtime().effect(move || {
                let text = typed.get();
                let old = seen.replace(text.clone());
                if text == old {
                    return;
                }
                let same = common_prefix(&old, &text);
                let back = old[same..].encode_utf16().count() as u32;
                let inserted = text[same..].to_owned();
                pages.borrow_mut().edit(move |engine| engine.type_text(back, &inserted));
                bump(&moved);
                let (typed, seen, proxy) = (typed.clone(), seen.clone(), proxy.clone());
                app.tasks.spawn(async move {
                    if !composing_in(&proxy) && !typed.with_untracked(String::is_empty) {
                        seen.replace(String::new());
                        typed.set(String::new());
                    }
                });
            })
        };
        cx.retain(commit);

        let search = Search::new(cx);
        let searching = {
            let (app, pages, moved, search) = (app.clone(), pages.clone(), moved.clone(), search.clone());
            cx.runtime().effect(move || {
                app.revision.get();
                let query = search.query();
                pages.borrow_mut().find(&query);
                bump(&moved);
            })
        };
        cx.retain(searching);

        let field = {
            let handler = keys(&app, &pages, &size, &moved, &proxy, &search);
            let (app, pages, size, moved, composing) = (app.clone(), pages.clone(), size.clone(), moved.clone(), composing.clone());
            let mounted = (proxy.clone(), composing.clone());
            text_input("Document text", typed)
                .absolute()
                .px(0.)
                .py(0.)
                .border(0.)
                .rounded(0.)
                .focus(|style| style)
                .font_family("Calibri")
                .text_color(rgb(0))
                .pointer_events(false)
                .reactive_style(move || {
                    moved.get();
                    app.revision.get();
                    let (zoom, scroll, (w, _)) = (app.zoom.get(), app.scroll.get(), size.get());
                    let pages = pages.borrow();
                    let shown = if composing.get() { rgb(0xFFFFFF) } else { CLEAR };
                    match pages.caret.as_ref().and_then(|caret| pages.caret_rect(caret)) {
                        Some(rect) => {
                            let (x, y) = pages.origin(zoom, scroll, w);
                            let height = rect.height * zoom;
                            Styles::new().left(x + rect.x * zoom).top(y + rect.y * zoom).w(480.).h(height).text_size((height * 0.75).max(8.)).bg(shown)
                        }
                        None => Styles::new().left(0.).top(0.).w(480.).h(16.).text_size(12.).bg(shown),
                    }
                })
                .on_mount(move |handle| {
                    let (proxy, composing) = &mounted;
                    if let Some(editor) = handle.editor() {
                        editor.set_caret_style(Some(CLEAR), Some(0.));
                        let (watched, composing) = (editor.clone(), composing.clone());
                        editor.on_drawn(move || {
                            let now = watched.editor.try_borrow().is_ok_and(|editor| editor.preedit().is_some());
                            if composing.with_untracked(|was| *was != now) {
                                composing.set(now);
                            }
                        });
                    }
                    handle.focus();
                    proxy.replace(Some(handle));
                })
                .on_event(handler)
        };

        let events = events(&app, &pages, &size, &moved, &node, &proxy);
        let page_area = div()
            .relative()
            .grow()
            .min_h(0.)
            .w_full()
            .overflow_hidden()
            .focus_on_press(false)
            .cursor(Cursor::Text)
            .on_mount(move |handle| {
                node.replace(Some(handle));
            })
            .on_event(events)
            .child(backdrop)
            .child(sheets)
            .child(highlight)
            .child(caret)
            .child(field)
            .child(find::panel(&app, &pages, &search, &moved, &proxy));
        column().w_full().h_full().child(toolbar(&app, &pages, &moved, &proxy)).child(page_area)
    })
}

pub fn refocus(proxy: &Rc<RefCell<Option<NodeHandle>>>) {
    if let Some(proxy) = proxy.borrow().as_ref() {
        proxy.focus();
    }
}

pub fn bump(moved: &Signal<u64>) {
    moved.set(moved.with_untracked(|m| m.wrapping_add(1)));
}

fn composing_in(proxy: &Rc<RefCell<Option<NodeHandle>>>) -> bool {
    proxy.borrow().as_ref().and_then(NodeHandle::editor).is_some_and(|editor| editor.editor.borrow().preedit().is_some())
}

fn common_prefix(a: &str, b: &str) -> usize {
    a.char_indices().zip(b.chars()).find(|((_, x), y)| x != y).map_or(a.len().min(b.len()), |((at, _), _)| at)
}

pub fn reveal_caret(app: &App, pages: &RefCell<Pages>) {
    reveal(&app.scroll, app.zoom.get(), pages, app.viewport.get());
}

fn keys(
    app: &App,
    pages: &Rc<RefCell<Pages>>,
    size: &Signal<(f32, f32)>,
    moved: &Signal<u64>,
    proxy: &Rc<RefCell<Option<NodeHandle>>>,
    search: &Search,
) -> impl FnMut(&mut EventContext) + 'static {
    let (app, pages, size, moved, proxy, search) = (app.clone(), pages.clone(), size.clone(), moved.clone(), proxy.clone(), search.clone());
    move |e: &mut EventContext| {
        let InputEvent::KeyDown { key, modifiers, .. } = e.event.clone() else { return };
        if composing_in(&proxy) {
            return;
        }
        let view = size.with_untracked(|s| *s);
        let (ctrl, shift, alt) = (modifiers.control, modifiers.shift, modifiers.alt);
        let character = match &key {
            Key::Character(c) => c.to_lowercase(),
            _ => String::new(),
        };
        if ctrl && !alt && matches!(character.as_str(), "f" | "h") {
            search.open(if character == "h" { Mode::Replace } else { Mode::Find });
            e.prevent_default();
            e.stop_propagation();
            return;
        }
        let mut document = pages.borrow_mut();
        let shortcut = match character.as_str() {
            _ if !ctrl => None,
            "1" | "2" | "3" if alt => document.heading(character.parse().unwrap_or(1)),
            _ if alt => None,
            "b" => Some(Command::Bold),
            "i" => Some(Command::Italic),
            "u" => Some(Command::Underline),
            "e" => Some(Command::Align("center")),
            "l" if shift => Some(Command::List(List::Bullet)),
            "l" => Some(Command::Align("left")),
            "r" => Some(Command::Align("right")),
            "j" => Some(Command::Align("both")),
            _ => None,
        };
        if let Some(command) = shortcut {
            document.format(command);
            drop(document);
            bump(&moved);
            e.prevent_default();
            e.stop_propagation();
            return;
        }
        let edited = match (&key, character.as_str()) {
            (Key::Tab, _) if !ctrl && document.in_list() && document.caret.as_ref().is_some_and(|caret| caret.anchor != caret.head || caret.head.offset == 0) => {
                document.format(Command::Indent(!shift));
                true
            }
            (_, "z") if ctrl => {
                document.edit(move |engine| engine.undo(shift).map(drop));
                true
            }
            (_, "y") if ctrl => {
                document.edit(|engine| engine.undo(true).map(drop));
                true
            }
            (_, "a") if ctrl => {
                document.select_all();
                true
            }
            (_, "c" | "x") if ctrl => {
                copy(&app, &mut document, character == "x");
                true
            }
            (Key::Insert, _) if ctrl => {
                copy(&app, &mut document, false);
                true
            }
            (Key::Delete, _) if shift => {
                copy(&app, &mut document, true);
                true
            }
            (_, "v") if ctrl => {
                paste(&app, &mut document);
                true
            }
            (Key::Insert, _) if shift => {
                paste(&app, &mut document);
                true
            }
            (Key::Backspace, _) => {
                document.edit(move |engine| engine.backspace(ctrl));
                true
            }
            (Key::Delete, _) => {
                document.edit(move |engine| engine.delete_forward(ctrl));
                true
            }
            (Key::Enter, _) => {
                document.edit(move |engine| if shift { engine.line_break() } else { engine.enter() });
                true
            }
            (Key::Tab, _) if !ctrl => {
                document.edit(|engine| engine.type_text(0, "\t"));
                true
            }
            _ => false,
        };
        drop(document);
        let handled = if edited {
            reveal(&app.scroll, app.zoom.get(), &pages, view);
            true
        } else {
            move_caret(&pages, &app.scroll, app.zoom.get(), &key, modifiers, view)
        };
        if handled {
            bump(&moved);
            e.prevent_default();
            e.stop_propagation();
        }
    }
}

fn copy(app: &App, pages: &mut Pages, cut: bool) {
    let Some(platform) = app.nodes.borrow().platform.clone() else { return };
    match pages.copy(cut) {
        Ok(Some((text, html))) => {
            platform.0.set_clipboard_rich_text(text, html);
        }
        Ok(None) => {}
        Err(error) => {
            app.notice.set(Some(format!("Couldn't copy: {error}")));
        }
    }
}

fn paste(app: &App, pages: &mut Pages) {
    let Some(text) = app.nodes.borrow().platform.clone().and_then(|platform| platform.0.clipboard_text()) else { return };
    pages.paste(text, crate::xlsx::html::clipboard_html());
}

fn page_corner(app: &App, pages: &Pages, size: &Signal<(f32, f32)>, index: usize) -> (f32, f32, f32) {
    let (zoom, scroll, (w, _), scale) = (app.zoom.get(), app.scroll.get(), size.get(), pixel_scale(app));
    let (x, y) = pages.origin(zoom, scroll, w);
    let frame = pages.frames.get(index).copied().unwrap_or(Rect::new(0., 0., 0., 0.));
    let snap = |v: f32| (v * scale).round() / scale;
    (snap(x + frame.x * zoom), snap(y + frame.y * zoom), scale)
}

fn page_view(cx: &mut zgx::compose::Context, app: &App, pages: &Rc<RefCell<Pages>>, size: &Signal<(f32, f32)>, index: usize, sheet: bool) -> View {
    let version = cx.state(pages.borrow().version(index));
    let watch = {
        let (app, pages, version) = (app.clone(), pages.clone(), version.clone());
        cx.runtime().effect(move || {
            app.revision.get();
            version.set(pages.borrow().version(index));
        })
    };
    cx.retain(watch);
    let view = {
        let app = app.clone();
        move || CanvasView { x: BLEED, y: BLEED, scale: app.zoom.get() }
    };
    let place = {
        let (app, pages, size) = (app.clone(), pages.clone(), size.clone());
        move || {
            let pages = pages.borrow();
            let (x, y, _) = page_corner(&app, &pages, &size, index);
            let (width, height) = pages.frames.get(index).map_or((0., 0.), |frame| (frame.width, frame.height));
            let zoom = app.zoom.get();
            Styles::new().left(x - BLEED).top(y - BLEED).w(width * zoom + 2. * BLEED).h(height * zoom + 2. * BLEED)
        }
    };
    let pages = pages.clone();
    canvas(move |_| {
        version.get();
        let mut canvas = Canvas::new();
        let mut pages = pages.borrow_mut();
        let Pages { layout, glyphs, images, frames, .. } = &mut *pages;
        if let (Some(page), Some(frame)) = (layout.pages().get(index), frames.get(index)) {
            if sheet {
                canvas.shadow(Path::rectangle(Rect::new(0., 0., frame.width, frame.height)), Color(0, 0, 0, 48), Point::new(0., 1.), 3., 0.);
                paint_sheet(&mut canvas, page, glyphs, images);
            } else {
                paint_cover(&mut canvas, page, glyphs, images);
            }
        }
        canvas
    })
    .canvas_view(view)
    .absolute()
    .reactive_style(place)
}

fn band_view(cx: &mut zgx::compose::Context, app: &App, pages: &Rc<RefCell<Pages>>, size: &Signal<(f32, f32)>, index: usize, key: BandKey) -> View {
    let stamp = cx.state(pages.borrow_mut().band(index, &key).map(|(_, stamp)| *stamp));
    let watch = {
        let (app, pages, stamp, key) = (app.clone(), pages.clone(), stamp.clone(), key.clone());
        cx.runtime().effect(move || {
            app.revision.get();
            let now = pages.borrow_mut().band(index, &key).map(|(_, stamp)| *stamp);
            if now.is_some() && now != stamp.with_untracked(|stamp| *stamp) {
                stamp.set(now);
            }
        })
    };
    cx.retain(watch);
    let reach = {
        let (app, pages, key) = (app.clone(), pages.clone(), key.clone());
        move || {
            app.revision.get();
            let (zoom, scale) = (app.zoom.get(), pixel_scale(&app));
            let inked = pages.borrow_mut().band(index, &key).map_or(0. .. 0., |(band, _)| band.inked.clone());
            ((inked.start * zoom * scale).floor() / scale, (inked.end * zoom * scale).ceil() / scale)
        }
    };
    let view = {
        let (app, reach) = (app.clone(), reach.clone());
        move || CanvasView { x: 0., y: -reach().0, scale: app.zoom.get() }
    };
    let place = {
        let (app, pages, size, key) = (app.clone(), pages.clone(), size.clone(), key.clone());
        move || {
            let (from, to) = reach();
            let mut pages = pages.borrow_mut();
            let (x, y, scale) = page_corner(&app, &pages, &size, index);
            let zoom = app.zoom.get();
            let width = pages.frames.get(index).map_or(0., |frame| frame.width * zoom);
            let top = pages.band(index, &key).map_or(0., |(band, _)| (band.origin_y as f32 * zoom * scale).round() / scale);
            Styles::new().left(x).top(y + top + from).w(width).h(to - from)
        }
    };
    let pages = pages.clone();
    canvas(move |_| {
        stamp.get();
        pages.borrow_mut().band(index, &key).map_or_else(Canvas::new, |(band, _)| band.canvas.clone())
    })
    .canvas_view(view)
    .absolute()
    .reactive_style(place)
}

fn move_caret(pages: &RefCell<Pages>, scroll: &Signal<(f32, f32)>, zoom: f32, key: &Key, modifiers: Modifiers, view: (f32, f32)) -> bool {
    let screen = ((view.1 - LINE) / zoom).max(LINE);
    if !pages.borrow_mut().navigate(key, modifiers, screen) {
        return false;
    }
    if matches!(key, Key::PageUp | Key::PageDown) {
        let step = if *key == Key::PageUp { -screen } else { screen };
        scroll_by(scroll, zoom, pages, view, 0., step * zoom);
    }
    reveal(scroll, zoom, pages, view);
    true
}

fn scroll_by(scroll: &Signal<(f32, f32)>, zoom: f32, pages: &RefCell<Pages>, view: (f32, f32), dx: f32, dy: f32) {
    let target = scrolled(&pages.borrow(), zoom, view, scroll.get(), dx, dy);
    scroll.set(target);
}

fn scrolled(pages: &Pages, zoom: f32, (w, h): (f32, f32), (x, y): (f32, f32), dx: f32, dy: f32) -> (f32, f32) {
    let x = (x + dx / zoom).clamp(0., (pages.width - w / zoom).max(0.));
    let y = (y + dy / zoom).clamp(0., (pages.height - h / zoom).max(0.));
    (x, y)
}

fn reveal(scroll: &Signal<(f32, f32)>, zoom: f32, pages: &RefCell<Pages>, view: (f32, f32)) {
    let target = revealed(&pages.borrow(), zoom, view, scroll.get());
    scroll.set(target);
}

fn revealed(pages: &Pages, zoom: f32, (w, h): (f32, f32), (sx, sy): (f32, f32)) -> (f32, f32) {
    let Some(rect) = pages.caret.as_ref().and_then(|caret| pages.caret_rect(caret)) else { return (sx, sy) };
    let (view_w, view_h) = (w / zoom, h / zoom);
    let pad = LINE / zoom;
    let y = if rect.y < sy + pad {
        rect.y - pad
    } else if rect.y + rect.height > sy + view_h - pad {
        rect.y + rect.height + pad - view_h
    } else {
        sy
    };
    let x = if pages.width * zoom <= w {
        sx
    } else if rect.x < sx + pad {
        rect.x - pad
    } else if rect.x > sx + view_w - pad {
        rect.x + pad - view_w
    } else {
        sx
    };
    scrolled(pages, zoom, (w, h), (sx, sy), (x - sx) * zoom, (y - sy) * zoom)
}

fn events(
    app: &App,
    pages: &Rc<RefCell<Pages>>,
    size: &Signal<(f32, f32)>,
    moved: &Signal<u64>,
    node: &Rc<RefCell<Option<NodeHandle>>>,
    proxy: &Rc<RefCell<Option<NodeHandle>>>,
) -> impl FnMut(&mut EventContext) + 'static {
    let (app, pages, size, moved, node, proxy) = (app.clone(), pages.clone(), size.clone(), moved.clone(), node.clone(), proxy.clone());
    let bounds = Rc::new(std::cell::Cell::new(Rect::new(0., 0., 0., 0.)));
    let (mut dragging, mut dragged) = (false, false);
    let to_document = {
        let (app, pages, size, bounds) = (app.clone(), pages.clone(), size.clone(), bounds.clone());
        move |x: f32, y: f32| {
            let b = bounds.get();
            let zoom = app.zoom.get();
            let (ox, oy) = pages.borrow().origin(zoom, app.scroll.get(), size.with_untracked(|s| s.0));
            ((x - b.x - ox) / zoom, (y - b.y - oy) / zoom)
        }
    };
    move |e: &mut EventContext| {
        if let Some(rect) = node.borrow().as_ref().and_then(NodeHandle::window_bounds) {
            bounds.set(rect);
        }
        let view = size.with_untracked(|s| *s);
        match e.event.clone() {
            InputEvent::PointerDown { x, y, button: PointerButton::Primary } => {
                if let Some(proxy) = proxy.borrow().as_ref() {
                    proxy.focus();
                }
                e.capture_pointer();
                let (dx, dy) = to_document(x, y);
                let extend = e.pointer_modifiers().shift;
                let clicked = pages.borrow_mut().click(dx, dy, extend);
                if clicked {
                    bump(&moved);
                }
                (dragging, dragged) = (true, false);
            }
            InputEvent::PointerMove { x, y } if dragging => {
                let b = bounds.get();
                let below = (y - b.y - b.height).max(0.);
                let above = (y - b.y).min(0.);
                if below > 0. || above < 0. {
                    scroll_by(&app.scroll, app.zoom.get(), &pages, view, 0., below + above);
                }
                let (dx, dy) = to_document(x, y);
                let mut pages = pages.borrow_mut();
                if let Some(head) = pages.hit(dx, dy)
                    && pages.caret.as_ref().is_none_or(|caret| caret.head != head)
                {
                    pages.put(head, true, false, None);
                    drop(pages);
                    dragged = true;
                    bump(&moved);
                }
            }
            InputEvent::PointerUp { .. } => {
                if std::mem::take(&mut dragging) && std::mem::take(&mut dragged) {
                    pages.borrow_mut().select_now();
                }
                e.release_pointer();
            }
            InputEvent::Scroll { delta_x, delta_y, .. } => {
                let modifiers = e.pointer_modifiers();
                if modifiers.control {
                    app.set_zoom(app.zoom.get() * if delta_y < 0. { 1.1 } else { 1. / 1.1 });
                } else if modifiers.shift && delta_x == 0. {
                    scroll_by(&app.scroll, app.zoom.get(), &pages, view, delta_y, 0.);
                } else {
                    scroll_by(&app.scroll, app.zoom.get(), &pages, view, delta_x, delta_y);
                }
                e.prevent_default();
                e.stop_propagation();
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::io::Read;
    use std::pin::pin;
    use std::sync::mpsc::channel;
    use std::task::{Context, Poll, Waker};
    use std::time::{Duration, Instant};

    use docx_edit::Loc;
    use zgx::input::{Key, Modifiers};
    use zgx::reactive::{Effect, Runtime, Signal};
    use zgx::task::LatestReceiver;

    use zgx::canvas::Canvas;

    use super::{BandKey, Landed, Pages, move_caret, reveal};
    use crate::docx::host::Host;
    use crate::docx::sample;

    fn settle(pages: &mut Pages) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while pages.done < pages.edited_at {
            match pages.host().try_next() {
                Some(update) => {
                    pages.absorb(update.unwrap());
                }
                None => std::thread::sleep(Duration::from_millis(5)),
            }
            assert!(Instant::now() < deadline, "the engine never answered");
        }
    }

    #[test]
    fn enter_and_backspace_move_the_bands_below_without_changing_their_drawing() {
        let body: String = (1..=16)
            .map(|n| format!(r#"<w:p w14:paraId="{:08X}"><w:r><w:t>Paragraph {n} says something about the number {n}.</w:t></w:r></w:p>"#, 0x1000_0000 + n))
            .collect();
        let (host, first) = Host::open(sample::docx(&body)).unwrap();
        let mut pages = Pages::new(host, first);
        let drawn = |pages: &mut Pages| pages.bands(0).iter().map(|(band, _)| (band.key.clone(), band.origin_y, band.canvas.clone())).collect::<Vec<_>>();
        let before = drawn(&mut pages);
        let at = Loc { story: "body".to_owned(), para: "10000003".to_owned(), offset: 0 };
        let below = |bands: &[(BandKey, f64, Canvas)]| bands.iter().filter(|(_, top, _)| *top > before[1].1 + 40.).cloned().collect::<Vec<_>>();
        assert!(below(&before).len() > 1, "the test needs several bands below the edit, not {}", below(&before).len());

        pages.edit(move |engine| {
            engine.select(at.clone(), at);
            engine.enter()
        });
        settle(&mut pages);
        let entered = drawn(&mut pages);

        for (key, top, canvas) in below(&before) {
            let (_, moved, now) = entered.iter().find(|(now, ..)| *now == key).unwrap_or_else(|| panic!("band {key:?} is gone after Enter"));
            assert!(*moved > top, "band {key:?} stayed at {top} after Enter");
            assert!(*now == canvas, "band {key:?} was drawn differently after Enter");
        }

        pages.edit(|engine| engine.backspace(false));
        settle(&mut pages);
        let merged = drawn(&mut pages);

        for (key, top, canvas) in below(&before) {
            assert!(merged.iter().any(|(now, at, drawn)| *now == key && *at == top && *drawn == canvas), "band {key:?} is not back as it was after Backspace");
        }
    }

    #[test]
    fn a_click_while_an_edit_is_pending_lands_where_the_edited_layout_puts_it() {
        let body = r#"<w:p w14:paraId="10000001"><w:r><w:t>Alpha beta gamma delta</w:t></w:r></w:p>"#;
        let (host, first) = Host::open(sample::docx(body)).unwrap();
        let mut pages = Pages::new(host, first);
        let delta = Loc { story: "body".to_owned(), para: "10000001".to_owned(), offset: 19 };
        let rect = pages.layout.caret(&delta).unwrap();
        let frame = pages.frames[rect.page_index];
        let (x, y) = (frame.x + rect.x as f32 + 1., frame.y + (rect.y + rect.height / 2.) as f32);

        pages.edit(|engine| engine.type_text(0, "WWWW"));
        assert!(pages.click(x, y, false));
        settle(&mut pages);

        let expected = pages.hit(x, y).unwrap();
        assert_ne!(expected, delta, "the typing should have moved the clicked word");
        assert_eq!(pages.caret.as_ref().map(|caret| &caret.head), Some(&expected));
        let (sender, receiver) = channel();
        pages.run(move |engine| {
            sender.send(engine.selection().cloned()).unwrap();
            Ok(())
        });
        assert_eq!(receiver.recv().unwrap(), Some((expected.clone(), expected)));
    }

    #[test]
    fn moving_the_caret_past_the_view_scrolls_to_it_while_the_view_reads_the_pages() {
        let body: String = (0..3)
            .map(|page| {
                let break_before = if page > 0 { "<w:pPr><w:pageBreakBefore/></w:pPr>" } else { "" };
                format!(r#"<w:p w14:paraId="{:08X}">{break_before}<w:r><w:t>Page {page} text</w:t></w:r></w:p>"#, 0x1000_0001 + page)
            })
            .collect();
        let (host, first) = Host::open(sample::docx(&body)).unwrap();
        let pages = Rc::new(RefCell::new(Pages::new(host, first)));
        let runtime = Runtime::new();
        let scroll = runtime.signal((0_f32, 0_f32));
        let view = (600., 400.);
        let _sheets = mount_sheets(&runtime, &scroll, &pages, view);

        for key in [Key::ArrowDown, Key::PageDown] {
            let before = scroll.get().1;
            assert!(move_caret(&pages, &scroll, 1., &key, Modifiers::default(), view));
            let (top, pages) = (scroll.get().1, pages.borrow());
            let caret = pages.caret.as_ref().and_then(|caret| pages.caret_rect(caret)).unwrap();
            assert!(top > before, "{key:?} left the view at {top}");
            assert!(caret.y >= top && caret.y + caret.height <= top + view.1, "{key:?} put the caret at {caret:?}, out of the view at {top}");
        }
    }

    fn mount_sheets(runtime: &Runtime, scroll: &Signal<(f32, f32)>, pages: &Rc<RefCell<Pages>>, view: (f32, f32)) -> Effect {
        let (scroll, pages) = (scroll.clone(), pages.clone());
        runtime.effect(move || {
            let scroll = scroll.get();
            pages.borrow_mut().layers(1., scroll, view.1);
        })
    }

    #[test]
    fn typing_past_the_bottom_of_the_view_scrolls_to_the_caret_while_the_sheets_are_mounted() {
        let body = r#"<w:p w14:paraId="10000001"><w:r><w:t>Alpha</w:t></w:r></w:p>"#;
        let (host, first) = Host::open(sample::docx(body)).unwrap();
        let pages = Rc::new(RefCell::new(Pages::new(host, first)));
        let runtime = Runtime::new();
        let scroll = runtime.signal((0_f32, 0_f32));
        let view = (600., 300.);
        let _sheets = mount_sheets(&runtime, &scroll, &pages, view);

        for _ in 0..20 {
            pages.borrow_mut().edit(|engine| engine.enter());
            settle(&mut pages.borrow_mut());
            reveal(&scroll, 1., &pages, view);
        }

        let (top, pages) = (scroll.get().1, pages.borrow());
        let caret = pages.caret.as_ref().and_then(|caret| pages.caret_rect(caret)).unwrap();
        assert!(top > 0., "the view never scrolled; the caret is at {caret:?}");
        assert!(caret.y >= top && caret.y + caret.height <= top + view.1, "the caret is at {caret:?}, out of the view at {top}");
    }

    fn wait<T>(mut receiver: LatestReceiver<T>) -> T {
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut context = Context::from_waker(Waker::noop());
        loop {
            if let Poll::Ready(value) = pin!(receiver.recv()).poll(&mut context) {
                return value.unwrap();
            }
            assert!(Instant::now() < deadline, "the save never finished");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn alpha(offset: u32) -> Loc {
        Loc { story: "body".to_owned(), para: "10000001".to_owned(), offset }
    }

    #[test]
    fn an_edit_typed_while_a_save_is_in_flight_stays_out_of_the_file_and_unsaved() {
        let body = r#"<w:p w14:paraId="10000001"><w:r><w:t>Alpha beta</w:t></w:r></w:p>"#;
        let (host, first) = Host::open(sample::docx(body)).unwrap();
        let mut pages = Pages::new(host, first);
        pages.edit(|engine| engine.insert(&alpha(0), "One"));
        settle(&mut pages);
        let path = std::env::temp_dir().join(format!("offlet-save-in-flight-{}.docx", std::process::id()));

        let writing = pages.save(path.clone());
        pages.edit(|engine| engine.insert(&alpha(3), "Two"));
        let written = wait(writing).unwrap();
        let landed = pages.saved(written.depth);
        settle(&mut pages);

        let mut document = String::new();
        zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap().by_name("word/document.xml").unwrap().read_to_string(&mut document).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert!(document.contains("OneAlpha beta"), "{document}");
        assert!(!document.contains("Two"), "{document}");
        assert_eq!(landed, Landed::EditsPending, "the typed edit was still on its way when the save landed");
        assert_eq!(pages.depth(), written.depth + 1, "the typed edit is one unsaved step past the file");
    }
}
