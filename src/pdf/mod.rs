pub mod engine;
pub mod layout;
pub mod text;
pub mod view;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use zgx::compose::NodeHandle;
use zgx::image::ImageData;
use zgx::reactive::Signal;
use zgx::task::LatestReceiver;
use zgx::reactive::Runtime;
use zgx_desktop::TaskSpawner;

use crate::app::Problem;
use engine::{Done, Engine, Job, OpenError};
use layout::{Layout, MAX_ZOOM, MIN_ZOOM};
use text::PageText;

const MAX_PIXELS: f32 = 16_777_216.;
const LINE: f32 = 40.;
const AUTO_MAX: f32 = 1.25;

pub type Caret = (usize, usize);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fit {
    Auto,
    Width,
    Manual,
}

pub struct Opened {
    engine: Engine,
    sizes: Vec<(f32, f32)>,
    wake: LatestReceiver<()>,
}

pub fn read(bytes: &[u8], name: &str) -> Result<Opened, Problem> {
    let (sender, wake) = zgx::task::latest::<()>();
    match Engine::open(bytes.to_vec(), move || {
        sender.send(());
    }) {
        Ok((engine, sizes)) => Ok(Opened { engine, sizes, wake }),
        Err(OpenError::Locked) => Err(Problem {
            title: format!("{name} couldn't be opened"),
            body: "It's password-protected. Offlet can't open protected PDFs yet; remove the password in the app that set it, then try again.".into(),
            locked: true,
        }),
        Err(OpenError::Invalid) => Err(Problem {
            title: format!("{name} couldn't be opened"),
            body: "It may be damaged, or not a PDF.".into(),
            locked: false,
        }),
    }
}

struct Doc {
    engine: Engine,
    layout: Layout,
    images: HashMap<usize, (f32, Arc<ImageData>)>,
    texts: Vec<Option<PageText>>,
    hits: Vec<Vec<(usize, usize)>>,
    asked: Vec<Job>,
}

#[derive(Default)]
pub struct Nodes {
    pub pages: Option<NodeHandle>,
    pub find: Option<NodeHandle>,
}

#[derive(Clone)]
pub struct Viewer {
    doc: Rc<RefCell<Option<Doc>>>,
    pub revision: Signal<u64>,
    pub scroll: Signal<(f32, f32)>,
    zoom: Signal<f32>,
    fit: Signal<Fit>,
    pub viewport: Signal<(f32, f32)>,
    pub finding: Signal<bool>,
    pub query: Signal<String>,
    pub hit: Signal<Option<(usize, usize)>>,
    pub selection: Signal<Option<(Caret, Caret)>>,
    pub over_text: Signal<bool>,
    pub pixel_scale: Signal<f32>,
    pub nodes: Rc<RefCell<Nodes>>,
    generation: Rc<Cell<u64>>,
    tasks: TaskSpawner,
}

fn ordered(selection: (Caret, Caret)) -> (Caret, Caret) {
    if selection.0 <= selection.1 { selection } else { (selection.1, selection.0) }
}

impl Viewer {
    pub fn new(runtime: &Runtime, tasks: TaskSpawner) -> Self {
        Self {
            doc: Rc::new(RefCell::new(None)),
            revision: runtime.signal(0),
            scroll: runtime.signal((0., 0.)),
            zoom: runtime.signal(1.),
            fit: runtime.signal(Fit::Auto),
            viewport: runtime.signal((0., 0.)),
            finding: runtime.signal(false),
            query: runtime.signal(String::new()),
            hit: runtime.signal(None),
            selection: runtime.signal(None),
            over_text: runtime.signal(false),
            pixel_scale: runtime.signal(1.),
            nodes: Rc::new(RefCell::new(Nodes::default())),
            generation: Rc::new(Cell::new(0)),
            tasks,
        }
    }

    pub fn show(&self, opened: Opened) {
        let pages = opened.sizes.len();
        *self.doc.borrow_mut() = Some(Doc {
            engine: opened.engine,
            layout: Layout::new(opened.sizes),
            images: HashMap::new(),
            texts: vec![None; pages],
            hits: vec![Vec::new(); pages],
            asked: Vec::new(),
        });
        self.scroll.set((0., 0.));
        self.fit.set(Fit::Auto);
        self.selection.set(None);
        self.search();
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        let (viewer, mut wake) = (self.clone(), opened.wake);
        self.tasks.spawn(async move {
            while wake.recv().await.is_some() {
                if viewer.generation.get() != generation {
                    return;
                }
                viewer.receive();
            }
        });
    }

    fn touch(&self) {
        self.revision.set(self.revision.get().wrapping_add(1));
    }

    fn receive(&self) {
        let query = self.query.get();
        let mut found = false;
        {
            let mut doc = self.doc.borrow_mut();
            let Some(doc) = doc.as_mut() else { return };
            for done in doc.engine.take() {
                match done {
                    Done::Render { page, scale, image } => {
                        doc.images.insert(page, (scale, image));
                    }
                    Done::Text { page, text } => {
                        doc.hits[page] = text.find(&query);
                        found |= !doc.hits[page].is_empty();
                        doc.texts[page] = Some(text);
                    }
                }
            }
        }
        if found && self.hit.get().is_none() {
            self.step_hit(true);
        }
        self.touch();
    }

    pub fn with_layout<R>(&self, f: impl FnOnce(&Layout) -> R) -> Option<R> {
        self.doc.borrow().as_ref().map(|d| f(&d.layout))
    }

    pub fn page_text<R>(&self, page: usize, f: impl FnOnce(&PageText) -> R) -> Option<R> {
        self.doc.borrow().as_ref()?.texts.get(page)?.as_ref().map(f)
    }

    pub fn image(&self, page: usize) -> Option<Arc<ImageData>> {
        self.doc.borrow().as_ref()?.images.get(&page).map(|(_, image)| image.clone())
    }

    pub fn hits_on(&self, page: usize) -> Vec<(usize, usize)> {
        self.doc.borrow().as_ref().and_then(|d| d.hits.get(page).cloned()).unwrap_or_default()
    }

    pub fn zoom(&self) -> f32 {
        let width = self.viewport.get().0;
        let fitted = || self.with_layout(|l| l.fit_width(width)).unwrap_or(1.);
        match self.fit.get() {
            Fit::Auto => fitted().min(AUTO_MAX),
            Fit::Width => fitted(),
            Fit::Manual => self.zoom.get(),
        }
    }

    pub fn page_count(&self) -> usize {
        self.with_layout(Layout::len).unwrap_or(0)
    }

    pub fn current_page(&self) -> usize {
        let (zoom, (_, y), (_, h)) = (self.zoom(), self.scroll.get(), self.viewport.get());
        self.with_layout(|l| l.page_at(y + h * 0.4, zoom)).unwrap_or(0)
    }

    pub fn scroll_to(&self, x: f32, y: f32) {
        let (vw, vh) = self.viewport.get();
        let zoom = self.zoom();
        let (cw, ch) = self.with_layout(|l| l.content(zoom)).unwrap_or((0., 0.));
        self.scroll.set((x.clamp(0., (cw - vw).max(0.)), y.clamp(0., (ch - vh).max(0.))));
    }

    pub fn scroll_by(&self, dx: f32, dy: f32) {
        let (x, y) = self.scroll.get();
        self.scroll_to(x + dx, y + dy);
    }

    pub fn scroll_lines(&self, lines: f32) {
        self.scroll_by(0., lines * LINE);
    }

    pub fn scroll_pages(&self, pages: f32) {
        self.scroll_by(0., pages * (self.viewport.get().1 - LINE).max(LINE));
    }

    pub fn set_zoom(&self, zoom: f32, anchor: Option<(f32, f32)>) {
        let (vw, vh) = self.viewport.get();
        let (ax, ay) = anchor.unwrap_or((vw / 2., vh / 2.));
        let old = self.zoom();
        let new = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        let (sx, sy) = self.scroll.get();
        let Some((x, y)) = self.with_layout(|l| {
            let page = l.page_at(sy + ay, old);
            let (before, after) = (l.frame(page, old, vw), l.frame(page, new, vw));
            let ratio = new / old;
            let x = after.x + (sx + ax - before.x) * ratio - ax;
            let y = after.y + (sy + ay - before.y) * ratio - ay;
            (x, y)
        }) else {
            return;
        };
        self.fit.set(Fit::Manual);
        self.zoom.set(new);
        self.scroll_to(x, y);
    }

    pub fn fit_width(&self) {
        let (vw, _) = self.viewport.get();
        let fitted = self.with_layout(|l| l.fit_width(vw)).unwrap_or(1.);
        self.set_zoom(fitted, Some((vw / 2., 0.)));
        self.fit.set(Fit::Width);
    }

    pub fn reveal(&self, page: usize, b: [f32; 4]) {
        let (vw, vh) = self.viewport.get();
        let zoom = self.zoom();
        let Some((frame, (pw, _))) = self.with_layout(|l| (l.frame(page, zoom, vw), l.size(page))) else { return };
        let k = frame.w / pw;
        let (x0, y0, x1, y1) = (frame.x + b[0] * k, frame.y + b[1] * k, frame.x + (b[0] + b[2]) * k, frame.y + (b[1] + b[3]) * k);
        let (mut sx, mut sy) = self.scroll.get();
        if y0 < sy || y1 > sy + vh {
            sy = (y0 + y1) / 2. - vh / 2.;
        }
        if x0 < sx || x1 > sx + vw {
            sx = (x0 + x1) / 2. - vw / 2.;
        }
        self.scroll_to(sx, sy);
    }

    pub fn want(&self) {
        let pixel_scale = self.pixel_scale.get();
        let (vw, vh) = self.viewport.get();
        let (_, sy) = self.scroll.get();
        let zoom = self.zoom();
        let searching = !self.query.with(|q| q.trim().is_empty());
        let current = self.current_page();
        let mut doc = self.doc.borrow_mut();
        let Some(doc) = doc.as_mut() else { return };
        let count = doc.layout.len();
        let (first, last) = (doc.layout.page_at(sy, zoom), doc.layout.page_at(sy + vh, zoom));
        let near = first.saturating_sub(1)..=(last + 1).min(count - 1);
        doc.images.retain(|page, _| near.contains(page) || (first.saturating_sub(2)..=last + 2).contains(page));
        let mut jobs = Vec::new();
        for page in (first..=last).chain([first.wrapping_sub(1), last + 1]).filter(|p| near.contains(p)) {
            let (w, h) = doc.layout.size(page);
            let frame = doc.layout.frame(page, zoom, vw);
            let scale = (frame.w / w * pixel_scale).min((MAX_PIXELS / (w * h)).sqrt());
            if doc.images.get(&page).is_none_or(|(had, _)| *had != scale) {
                jobs.push(Job::Render { page, scale });
            }
        }
        let missing = |page: &usize| doc.texts[*page].is_none();
        jobs.extend((first..=last).filter(missing).map(|page| Job::Text { page }));
        if searching {
            jobs.extend((current..count).chain(0..current).filter(|p| missing(p) && !(first..=last).contains(p)).map(|page| Job::Text { page }));
        }
        if jobs != doc.asked {
            doc.engine.want(jobs.clone());
            doc.asked = jobs;
        }
    }

    pub fn search(&self) {
        let query = self.query.get();
        if let Some(doc) = self.doc.borrow_mut().as_mut() {
            for (page, text) in doc.texts.iter().enumerate() {
                doc.hits[page] = text.as_ref().map(|t| t.find(&query)).unwrap_or_default();
            }
        }
        self.hit.set(None);
        self.step_hit(true);
        self.touch();
    }

    pub fn search_progress(&self) -> (Option<usize>, usize, bool) {
        let doc = self.doc.borrow();
        let Some(doc) = doc.as_ref() else { return (None, 0, true) };
        let total = doc.hits.iter().map(Vec::len).sum();
        let at = self.hit.get().map(|(page, i)| doc.hits[..page].iter().map(Vec::len).sum::<usize>() + i + 1);
        (at, total, doc.texts.iter().all(Option::is_some))
    }

    pub fn step_hit(&self, forward: bool) {
        let target = {
            let doc = self.doc.borrow();
            let Some(doc) = doc.as_ref() else { return };
            let count = doc.hits.len();
            let all = |from: usize| (0..count).map(move |n| (from + if forward { n } else { count - n }) % count);
            match self.hit.get() {
                Some((page, i)) if forward && i + 1 < doc.hits[page].len() => Some((page, i + 1)),
                Some((page, i)) if !forward && i > 0 => Some((page, i - 1)),
                Some((page, _)) => all(page).skip(1).chain([page]).find(|p| !doc.hits[*p].is_empty()).map(|p| (p, if forward { 0 } else { doc.hits[p].len() - 1 })),
                None => all(self.current_page()).find(|p| !doc.hits[*p].is_empty()).map(|p| (p, if forward { 0 } else { doc.hits[p].len() - 1 })),
            }
        };
        self.hit.set(target);
        if let Some((page, i)) = target {
            let start = self.hits_on(page)[i].0;
            if let Some(b) = self.page_text(page, |t| t.boxes[start]) {
                self.reveal(page, b);
            }
        }
    }

    pub fn open_find(&self) {
        self.finding.set(true);
        if let Some(find) = self.nodes.borrow().find.clone() {
            find.focus();
            find.select_all();
        }
    }

    pub fn close_find(&self) {
        self.finding.set(false);
        self.query.set(String::new());
        self.search();
        self.focus_pages();
    }

    pub fn focus_pages(&self) {
        if let Some(pages) = self.nodes.borrow().pages.clone() {
            pages.focus();
        }
    }

    pub fn selected_text(&self) -> Option<String> {
        let ((p0, i0), (p1, i1)) = ordered(self.selection.get()?);
        let doc = self.doc.borrow();
        let doc = doc.as_ref()?;
        let parts: Vec<String> = (p0..=p1)
            .filter_map(|page| {
                let text = doc.texts[page].as_ref()?;
                let start = if page == p0 { i0 } else { 0 };
                let end = if page == p1 { i1 } else { text.chars.len() };
                Some(text.slice(start, end))
            })
            .collect();
        let joined = parts.join("\n");
        (!joined.is_empty()).then_some(joined)
    }

    pub fn selected_on(&self, page: usize) -> Option<(usize, usize)> {
        let ((p0, i0), (p1, i1)) = ordered(self.selection.get()?);
        if page < p0 || page > p1 {
            return None;
        }
        let len = self.page_text(page, |t| t.chars.len())?;
        Some((if page == p0 { i0 } else { 0 }, if page == p1 { i1 } else { len }))
    }
}
