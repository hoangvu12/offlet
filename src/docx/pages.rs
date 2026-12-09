use std::cell::RefCell;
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

use super::engine::{Change, Layout};
use super::host::{Host, Update};
use super::paint::{Glyphs, Images, paint_page};
use crate::app::App;
use crate::theme;

const MARGIN: f32 = 24.;
const GAP: f32 = 16.;
const LINE: f32 = 48.;
const BLINK: Duration = Duration::from_millis(530);
const SELECTION: Color = Color(51, 144, 255, 80);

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
    glyphs: Glyphs,
    images: Images,
    frames: Vec<Rect>,
    width: f32,
    height: f32,
    caret: Option<Caret>,
    depth: usize,
}

impl Pages {
    pub fn new(host: Host, update: Update) -> Self {
        let mut pages = Self {
            host,
            layout: update.layout,
            glyphs: Glyphs::default(),
            images: Images::default(),
            frames: Vec::new(),
            width: 0.,
            height: 0.,
            caret: None,
            depth: update.depth,
        };
        pages.glyphs.add(update.outlines);
        pages.place_pages();
        pages.caret = pages.layout.first().map(|at| Caret { anchor: at.clone(), head: at, upstream: false, goal_x: None });
        pages
    }

    pub fn host(&self) -> &Host {
        &self.host
    }

    pub fn absorb(&mut self, update: Update) -> Option<Change> {
        self.layout = update.layout;
        self.glyphs.add(update.outlines);
        self.depth = update.depth;
        self.place_pages();
        update.change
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

    fn hit(&self, x: f32, y: f32) -> Option<Loc> {
        let page = self.page_at(y);
        let frame = self.frames.get(page)?;
        let local = |v: f32, size: f32| f64::from(v.clamp(0., size - 0.5));
        self.layout.hit(page, local(x - frame.x, frame.width), local(y - frame.y, frame.height))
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
        self.layout
            .range_rects(&caret.anchor, &caret.head)
            .into_iter()
            .filter_map(|rect| {
                let frame = self.frames.get(rect.page_index)?;
                Some(Rect::new(frame.x + rect.x as f32, frame.y + rect.y as f32, rect.width as f32, rect.height as f32))
            })
            .collect()
    }

    fn put(&mut self, head: Loc, extend: bool, upstream: bool, goal_x: Option<f64>) {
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
                move |index: usize, _: &mut zgx::compose::Context| page_view(&app, &pages, &size, index)
            };
            keyed(
                move || {
                    let (zoom, scroll, (_, h)) = (app.zoom.get(), app.scroll.get(), size.get());
                    pages.borrow().visible(zoom, scroll, h)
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
            let view = {
                let (app, pages, size) = (app.clone(), pages.clone(), size.clone());
                move || {
                    let (zoom, scroll, (w, _)) = (app.zoom.get(), app.scroll.get(), size.get());
                    let (x, y) = pages.borrow().origin(zoom, scroll, w);
                    CanvasView { x, y, scale: zoom }
                }
            };
            canvas(move |_| {
                moved.get();
                app.revision.get();
                let mut canvas = Canvas::new();
                for rect in pages.borrow().selection() {
                    canvas.fill(Path::rectangle(rect), SELECTION);
                }
                canvas
            })
            .canvas_view(view)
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

        let events = events(&app, &pages, &size, &moved, &node);
        div()
            .relative()
            .w_full()
            .h_full()
            .overflow_hidden()
            .focusable(true)
            .cursor(Cursor::Text)
            .on_mount(move |handle| {
                handle.focus();
                node.replace(Some(handle));
            })
            .on_event(events)
            .child(backdrop)
            .child(sheets)
            .child(highlight)
            .child(caret)
    })
}

fn page_view(app: &App, pages: &Rc<RefCell<Pages>>, size: &Signal<(f32, f32)>, index: usize) -> View {
    let view = {
        let (app, pages, size) = (app.clone(), pages.clone(), size.clone());
        move || {
            let (zoom, scroll, (w, _)) = (app.zoom.get(), app.scroll.get(), size.get());
            let pages = pages.borrow();
            let (x, y) = pages.origin(zoom, scroll, w);
            let frame = pages.frames.get(index).copied().unwrap_or(Rect::new(0., 0., 0., 0.));
            CanvasView { x: x + frame.x * zoom, y: y + frame.y * zoom, scale: zoom }
        }
    };
    let (app, pages) = (app.clone(), pages.clone());
    canvas(move |_| {
        app.revision.get();
        let mut canvas = Canvas::new();
        let mut pages = pages.borrow_mut();
        let Pages { layout, glyphs, images, frames, .. } = &mut *pages;
        if let (Some(page), Some(frame)) = (layout.pages().get(index), frames.get(index)) {
            canvas.shadow(Path::rectangle(Rect::new(0., 0., frame.width, frame.height)), Color(0, 0, 0, 48), Point::new(0., 1.), 3., 0.);
            paint_page(&mut canvas, page, glyphs, images);
        }
        canvas
    })
    .canvas_view(view)
    .absolute()
    .left(0.)
    .top(0.)
    .w_full()
    .h_full()
}

fn scroll_by(app: &App, pages: &Pages, (w, h): (f32, f32), dx: f32, dy: f32) {
    let zoom = app.zoom.get();
    let (x, y) = app.scroll.get();
    let x = (x + dx / zoom).clamp(0., (pages.width - w / zoom).max(0.));
    let y = (y + dy / zoom).clamp(0., (pages.height - h / zoom).max(0.));
    if app.scroll.get() != (x, y) {
        app.scroll.set((x, y));
    }
}

fn reveal(app: &App, pages: &Pages, (w, h): (f32, f32)) {
    let Some(rect) = pages.caret.as_ref().and_then(|caret| pages.caret_rect(caret)) else { return };
    let zoom = app.zoom.get();
    let (sx, sy) = app.scroll.get();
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
    scroll_by(app, pages, (w, h), (x - sx) * zoom, (y - sy) * zoom);
}

fn events(
    app: &App,
    pages: &Rc<RefCell<Pages>>,
    size: &Signal<(f32, f32)>,
    moved: &Signal<u64>,
    node: &Rc<RefCell<Option<NodeHandle>>>,
) -> impl FnMut(&mut EventContext) + 'static {
    let (app, pages, size, moved, node) = (app.clone(), pages.clone(), size.clone(), moved.clone(), node.clone());
    let bounds = Rc::new(std::cell::Cell::new(Rect::new(0., 0., 0., 0.)));
    let mut dragging = false;
    let bump = move |moved: &Signal<u64>| moved.set(moved.with_untracked(|m| m.wrapping_add(1)));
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
                e.focus();
                e.capture_pointer();
                let (dx, dy) = to_document(x, y);
                let extend = e.pointer_modifiers().shift;
                let mut pages = pages.borrow_mut();
                if let Some(head) = pages.hit(dx, dy) {
                    pages.put(head, extend, false, None);
                    drop(pages);
                    bump(&moved);
                }
                dragging = true;
            }
            InputEvent::PointerMove { x, y } if dragging => {
                let b = bounds.get();
                let below = (y - b.y - b.height).max(0.);
                let above = (y - b.y).min(0.);
                if below > 0. || above < 0. {
                    scroll_by(&app, &pages.borrow(), view, 0., below + above);
                }
                let (dx, dy) = to_document(x, y);
                let mut pages = pages.borrow_mut();
                if let Some(head) = pages.hit(dx, dy)
                    && pages.caret.as_ref().is_none_or(|caret| caret.head != head)
                {
                    pages.put(head, true, false, None);
                    drop(pages);
                    bump(&moved);
                }
            }
            InputEvent::PointerUp { .. } => {
                dragging = false;
                e.release_pointer();
            }
            InputEvent::Scroll { delta_x, delta_y, .. } => {
                let modifiers = e.pointer_modifiers();
                if modifiers.control {
                    app.set_zoom(app.zoom.get() * if delta_y < 0. { 1.1 } else { 1. / 1.1 });
                } else if modifiers.shift && delta_x == 0. {
                    scroll_by(&app, &pages.borrow(), view, delta_y, 0.);
                } else {
                    scroll_by(&app, &pages.borrow(), view, delta_x, delta_y);
                }
                e.prevent_default();
                e.stop_propagation();
            }
            InputEvent::KeyDown { key, modifiers, .. } => {
                let screen = ((view.1 - LINE) / app.zoom.get()).max(LINE);
                let handled = pages.borrow_mut().key(&key, modifiers, screen);
                if handled {
                    if matches!(key, Key::PageUp | Key::PageDown) {
                        let step = if key == Key::PageUp { -screen } else { screen };
                        scroll_by(&app, &pages.borrow(), view, 0., step * app.zoom.get());
                    }
                    reveal(&app, &pages.borrow(), view);
                    bump(&moved);
                    e.prevent_default();
                    e.stop_propagation();
                }
            }
            _ => {}
        }
    }
}
