use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use betteroffice_docx::{Document, Error};
use zgx::canvas::Path;
use zgx::compose::prelude::*;
use zgx::image::ImageData;
use zgx::input::{InputEvent, Key, PointerButton};
use zgx::reactive::Signal;
use zgx::scene::{Color, Rect};
use zgx::style::ObjectFit;
use zgx::theme::Themes;

use super::engine::Change;
use super::host::{Host, Update};
use super::pages::{self, Pages};
use super::render::{Job, Renderer, Rendered};
use crate::app::{self, App, Page as Screen, Problem};
use crate::format::Format;
use crate::theme;

const THUMB: f32 = 0.35;
const MARGIN: f32 = 24.;
const GAP: f32 = 16.;
const LINE: f32 = 48.;

struct Page {
    size: (f32, f32),
    thumb: Option<Arc<ImageData>>,
    sharp: Option<(f32, Option<Arc<ImageData>>)>,
}

pub struct Reader {
    renderer: Renderer,
    pages: Vec<Page>,
    count: Option<usize>,
    asked: Vec<Job>,
}

impl Reader {
    fn width(&self) -> f32 {
        self.pages.iter().map(|p| p.size.0).fold(0., f32::max) + 2. * MARGIN
    }

    fn height(&self) -> f32 {
        self.pages.iter().map(|p| p.size.1).sum::<f32>() + GAP * self.pages.len().saturating_sub(1) as f32 + 2. * MARGIN
    }

    fn tops(&self) -> impl Iterator<Item = (usize, f32, &Page)> {
        self.pages.iter().enumerate().scan(MARGIN, |top, (i, page)| {
            let at = *top;
            *top += page.size.1 + GAP;
            Some((i, at, page))
        })
    }

    fn page_at(&self, y: f32) -> usize {
        self.tops().take_while(|(_, top, _)| *top <= y).last().map_or(0, |(i, _, _)| i)
    }

    fn absorb(&mut self, notice: &Signal<Option<String>>) {
        for result in self.renderer.take() {
            match result {
                Rendered::Page { page, scale, bitmap } => {
                    let size = (bitmap.width as f32 / scale, bitmap.height as f32 / scale);
                    let Ok(image) = ImageData::new(bitmap.width, bitmap.height, bitmap.pixels) else { continue };
                    if page == self.pages.len() {
                        self.pages.push(Page { size, thumb: None, sharp: None });
                    }
                    let Some(slot) = self.pages.get_mut(page) else { continue };
                    if scale == THUMB {
                        slot.thumb = Some(Arc::new(image));
                    } else {
                        slot.size = size;
                        slot.sharp = Some((scale, Some(Arc::new(image))));
                    }
                }
                Rendered::End { pages } => self.count = Some(pages),
                Rendered::Failed { page, scale, error } => {
                    notice.set(Some(format!("Couldn't show page {}: {error}", page + 1)));
                    match self.pages.get_mut(page) {
                        Some(slot) => slot.sharp = Some((scale, None)),
                        None => self.count = Some(self.pages.len()),
                    }
                }
            }
        }
    }
}

pub enum Opened {
    Pages(Host, Box<Update>),
    Pictures(Box<Document>),
}

pub fn read(bytes: &[u8], name: &str) -> Result<Opened, Problem> {
    if let Ok((host, update)) = Host::open(bytes.to_vec()) {
        return Ok(Opened::Pages(host, Box::new(update)));
    }
    Document::open(bytes).map(|document| Opened::Pictures(Box::new(document))).map_err(|error| {
        let body = match error {
            Error::Parse(_) | Error::NotAWordDocument(_) => "It may be password-protected or damaged. Offlet can't open protected files yet; remove the password in the app that set it, then try again.".into(),
            other => other.to_string(),
        };
        Problem { title: format!("{name} couldn't be opened"), body, locked: false }
    })
}

pub fn show(app: &App, opened: Opened, path: PathBuf) {
    let document = match opened {
        Opened::Pictures(document) => *document,
        Opened::Pages(host, update) => {
            let pages = Rc::new(RefCell::new(Pages::new(host, *update)));
            app.install(path, app::Document::WordPages(pages.clone()));
            let (wake, mut woken) = zgx::task::latest::<()>();
            pages.borrow().host().on_update(move || {
                wake.send(());
            });
            let absorbing = app.clone();
            app.tasks.spawn(async move {
                while woken.recv().await.is_some() {
                    absorb_pages(&absorbing);
                }
            });
            app.scroll.set((0., 0.));
            app.notice.set(None);
            app.page.set(Screen::Viewer(Format::Docx));
            return;
        }
    };
    let (wake, mut woken) = zgx::task::latest::<()>();
    let reader = Reader { renderer: Renderer::start(document, wake), pages: Vec::new(), count: None, asked: Vec::new() };
    app.install(path, app::Document::Word(reader));
    let absorbing = app.clone();
    app.tasks.spawn(async move {
        while woken.recv().await.is_some() {
            absorb(&absorbing);
        }
    });
    app.scroll.set((0., 0.));
    app.notice.set(None);
    app.page.set(Screen::Viewer(Format::Docx));
}

fn absorb_pages(app: &App) {
    let Some(pages) = app.word_pages() else { return };
    loop {
        let Some(update) = pages.borrow().host().try_next() else { break };
        match update {
            Ok(update) => {
                let change = pages.borrow_mut().absorb(update);
                let replayed = pages.borrow_mut().replay();
                if change.is_some() || replayed {
                    pages::reveal_caret(app, &pages.borrow());
                }
                if let Some(change) = change {
                    app.edited(change == Change::Stepped);
                }
            }
            Err(error) => {
                app.notice.set(Some(format!("Couldn't lay out the document: {error}")));
            }
        }
        app.revision.set(app.revision.get().wrapping_add(1));
    }
}

fn absorb(app: &App) {
    if let Some(reader) = app.reader_mut().as_mut() {
        reader.absorb(&app.notice);
    }
    app.revision.set(app.revision.get().wrapping_add(1));
}

pub(super) fn pixel_scale(app: &App) -> f32 {
    let info = &app.window_info;
    let current = info.current_display.get();
    info.displays.with(|displays| current.and_then(|i| displays.get(i)).map_or(1., |d| d.scale_factor as f32))
}

pub fn scroll_by(app: &App, dx: f32, dy: f32) {
    let zoom = app.zoom.get();
    let (vw, vh) = app.viewport.get();
    let Some((width, height)) = app.reader().as_ref().map(|r| (r.width(), r.height())) else { return };
    let (x, y) = app.scroll.get();
    let x = (x + dx / zoom).clamp(0., (width - vw / zoom).max(0.));
    let y = (y + dy / zoom).clamp(0., (height - vh / zoom).max(0.));
    app.scroll.set((x, y));
}

fn page_label(app: &App) -> View {
    let app = app.clone();
    text_signal(move || {
        app.revision.get();
        let (_, y) = app.scroll.get();
        let middle = y + app.viewport.get().1 / app.zoom.get() / 2.;
        if let Some(pages) = app.word_pages() {
            let pages = pages.borrow();
            return format!("Page {} of {}", pages.page_at(middle) + 1, pages.page_count());
        }
        let reader = app.reader();
        let Some(reader) = reader.as_ref().filter(|r| !r.pages.is_empty()) else { return String::new() };
        let at = reader.page_at(middle) + 1;
        match reader.count {
            Some(count) => format!("Page {at} of {count}"),
            None => format!("Page {at}"),
        }
    })
    .text_size(12.)
    .text_color(theme::ink())
}

fn pages(app: &App, themes: Rc<Themes>) -> View {
    let draw = {
        let app = app.clone();
        move |(w, h): (f32, f32)| {
            app.revision.get();
            let zoom = app.zoom.get();
            let (sx, sy) = app.scroll.get();
            let dpr = pixel_scale(&app);
            app.viewport.set((w, h));
            let mut canvas = Canvas::new();
            canvas.fill(Path::rectangle(Rect::new(0., 0., w, h)), rgb(theme::current(&themes).backdrop));
            let mut reader = app.reader_mut();
            let Some(reader) = reader.as_mut() else { return canvas };

            let width = reader.width();
            let sx = sx.clamp(0., (width - w / zoom).max(0.));
            let sy = sy.clamp(0., (reader.height() - h / zoom).max(0.));
            let left = if width * zoom <= w { (w - width * zoom) / 2. } else { -sx * zoom };
            let snap = |v: f32| (v * dpr).round() / dpr;
            let target = (zoom * dpr * 100.).round() / 100.;

            let mut shown = Vec::new();
            for (i, top, page) in reader.tops() {
                let (pw, ph) = (page.size.0 * zoom, page.size.1 * zoom);
                let rect = Rect::new(snap(left + (width - page.size.0) / 2. * zoom), snap((top - sy) * zoom), pw, ph);
                if rect.y + ph < 0. || rect.y > h {
                    continue;
                }
                shown.push(i);
                canvas.shadow(Path::rectangle(rect), Color(0, 0, 0, 48), Point::new(0., 1.), 3., 0.);
                canvas.fill(Path::rectangle(rect), rgb(0xFFFFFF));
                let image = page.sharp.as_ref().and_then(|(_, image)| image.clone()).or_else(|| page.thumb.clone());
                if let Some(image) = image {
                    canvas.image(image, rect, ObjectFit::Fill, 0., 1.);
                }
            }

            let next = reader.pages.len();
            let end = reader.tops().last().map_or(MARGIN, |(_, top, p)| top + p.size.1 + GAP);
            let mut jobs: Vec<Job> = Vec::new();
            if reader.count.is_none() && (end - sy) * zoom < h {
                jobs.push((next, target));
            }
            let (first, last) = (shown.first().copied().unwrap_or(0), shown.last().copied().unwrap_or(0));
            let near = first.saturating_sub(1)..(last + 2).min(next);
            for i in shown.iter().copied().chain(near.clone()) {
                if reader.pages[i].sharp.as_ref().map(|s| s.0) != Some(target) && !jobs.contains(&(i, target)) {
                    jobs.push((i, target));
                }
            }
            if reader.count.is_none() && !jobs.contains(&(next, target)) {
                jobs.push((next, THUMB));
            }
            for (i, page) in reader.pages.iter_mut().enumerate() {
                if !near.contains(&i) && !shown.contains(&i) {
                    page.sharp = None;
                }
            }
            if jobs != reader.asked {
                reader.renderer.want(jobs.clone());
                reader.asked = jobs;
            }
            canvas
        }
    };

    let events = {
        let app = app.clone();
        move |e: &mut zgx::input::EventContext| match e.event.clone() {
            InputEvent::PointerDown { button: PointerButton::Primary, .. } => e.focus(),
            InputEvent::Scroll { delta_x, delta_y, .. } => {
                let zoom = app.zoom.get();
                if e.pointer_modifiers().control {
                    app.set_zoom(zoom * if delta_y < 0. { 1.1 } else { 1. / 1.1 });
                } else if e.pointer_modifiers().shift && delta_x == 0. {
                    scroll_by(&app, delta_y, 0.);
                } else {
                    scroll_by(&app, delta_x, delta_y);
                }
            }
            InputEvent::KeyDown { key, modifiers, .. } if !modifiers.control => {
                let screen = (app.viewport.get().1 - LINE).max(LINE);
                let step = match key {
                    Key::ArrowDown => LINE,
                    Key::ArrowUp => -LINE,
                    Key::PageDown | Key::Space => screen,
                    Key::PageUp => -screen,
                    Key::End => f32::MAX,
                    Key::Home => f32::MIN,
                    _ => return,
                };
                scroll_by(&app, 0., step);
                e.prevent_default();
                e.stop_propagation();
            }
            _ => {}
        }
    };

    canvas(draw)
        .w_full()
        .h_full()
        .focusable(true)
        .on_mount(|handle| {
            handle.focus();
        })
        .on_event(events)
}

pub fn viewer(app: &App, themes: Rc<Themes>) -> View {
    let notice = {
        let notice = app.notice.clone();
        move || notice.get()
    };
    column()
        .w_full()
        .h_full()
        .child(div().grow().min_h(0.).w_full().child(match app.word_pages() {
            Some(document) => pages::viewer(app, document, themes),
            None => pages(app, themes),
        }))
        .child(div().w_full().h(1.).bg(theme::hairline()))
        .child(
            row()
                .w_full()
                .h(36.)
                .bg(theme::chrome())
                .items_center()
                .pl(16.)
                .pr(9.)
                .child(page_label(app))
                .child(row().grow().min_w(0.).child_when(notice, |message, _| text(message).text_size(12.).text_color(theme::danger()).truncate().px(16.)))
                .child(crate::ui::zoom_controls(app)),
        )
}
