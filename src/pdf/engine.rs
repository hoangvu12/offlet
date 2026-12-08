use std::collections::VecDeque;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};

use hayro::hayro_interpret::font::{self, GlyphRun};
use hayro::hayro_interpret::hayro_cmap::BfString;
use hayro::hayro_interpret::hayro_syntax::{LoadPdfError, Pdf};
use hayro::hayro_interpret::hayro_syntax::page::Page;
use hayro::hayro_interpret::kurbo::{Affine, BezPath, Point, Rect};
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps, InterpreterCache, InterpreterSettings,
    SoftMask, TransformExt, interpret_page,
};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use zgx::image::ImageData;

use super::text::{Glyph, PageText};

const GLYPH_DESCENT: f64 = -200.;
const GLYPH_ASCENT: f64 = 800.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Job {
    Render { page: usize, scale: f32 },
    Text { page: usize },
}

pub enum Done {
    Render { page: usize, scale: f32, image: Arc<ImageData> },
    Text { page: usize, text: PageText },
}

#[derive(Debug, PartialEq)]
pub enum OpenError {
    Locked,
    Invalid,
}

pub struct Engine {
    jobs: Sender<Vec<Job>>,
    done: Arc<Mutex<Vec<Done>>>,
}

impl Engine {
    pub fn open(bytes: Vec<u8>, wake: impl Fn() + Send + 'static) -> Result<(Self, Vec<(f32, f32)>), OpenError> {
        let (jobs, queue) = mpsc::channel();
        let (opened, sizes) = mpsc::channel();
        let done = Arc::new(Mutex::new(Vec::new()));
        let results = done.clone();
        std::thread::spawn(move || {
            let pdf = match Pdf::new(bytes) {
                Ok(pdf) => pdf,
                Err(e) => {
                    let _ = opened.send(Err(match e {
                        LoadPdfError::Decryption(_) => OpenError::Locked,
                        LoadPdfError::Invalid => OpenError::Invalid,
                    }));
                    return;
                }
            };
            let pages = pdf.pages();
            if opened.send(Ok(pages.iter().map(Page::render_dimensions).collect::<Vec<_>>())).is_err() {
                return;
            }
            work(pages, queue, &results, wake);
        });
        match sizes.recv() {
            Ok(Ok(sizes)) if !sizes.is_empty() => Ok((Self { jobs, done }, sizes)),
            Ok(Err(e)) => Err(e),
            _ => Err(OpenError::Invalid),
        }
    }

    pub fn want(&self, jobs: Vec<Job>) {
        let _ = self.jobs.send(jobs);
    }

    pub fn take(&self) -> Vec<Done> {
        std::mem::take(&mut *self.done.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

fn work(pages: &[Page<'_>], queue: Receiver<Vec<Job>>, done: &Mutex<Vec<Done>>, wake: impl Fn()) {
    let settings = InterpreterSettings::default();
    let cache = RenderCache::new();
    let text_cache = InterpreterCache::new();
    let mut pending: VecDeque<Job> = VecDeque::new();
    let mut finished: Vec<Job> = Vec::new();
    loop {
        let mut latest = if pending.is_empty() {
            match queue.recv() {
                Ok(jobs) => Some(jobs),
                Err(_) => return,
            }
        } else {
            None
        };
        while let Ok(jobs) = queue.try_recv() {
            latest = Some(jobs);
        }
        if let Some(jobs) = latest {
            pending = jobs.into_iter().filter(|job| !finished.contains(job)).collect();
            finished.clear();
        }
        let Some(job) = pending.pop_front() else { continue };
        finished.push(job);
        let result = match job {
            Job::Render { page, scale } => pages.get(page).and_then(|p| {
                let image = render_page(p, &cache, &settings, scale)?;
                Some(Done::Render { page, scale, image: Arc::new(image) })
            }),
            Job::Text { page } => pages.get(page).map(|p| Done::Text { page, text: page_text(p, &text_cache, &settings) }),
        };
        if let Some(result) = result {
            done.lock().unwrap_or_else(|e| e.into_inner()).push(result);
            wake();
        }
    }
}

fn render_page<'a>(page: &'a Page<'a>, cache: &RenderCache<'a>, settings: &InterpreterSettings, scale: f32) -> Option<ImageData> {
    let pixmap = render(
        page,
        cache,
        settings,
        &RenderSettings::default(),
        &PixmapSettings { x_scale: scale, y_scale: scale, bg_color: WHITE },
    );
    let (w, h) = (pixmap.width() as u32, pixmap.height() as u32);
    ImageData::new_premultiplied(w, h, pixmap.data_as_u8_slice().to_vec()).ok()
}

fn page_text<'a>(page: &Page<'a>, cache: &InterpreterCache<'a>, settings: &InterpreterSettings) -> PageText {
    let transform = page.initial_transform(true).to_kurbo();
    let (w, h) = page.render_dimensions();
    let mut context = Context::new(transform, Rect::new(0., 0., w as f64, h as f64), cache, page.xref(), settings.clone());
    let mut glyphs = Glyphs::default();
    interpret_page(page, &mut context, &mut glyphs);
    PageText::from_glyphs(glyphs.0)
}

#[derive(Default)]
struct Glyphs(Vec<Glyph>);

impl<'a> Device<'a> for Glyphs {
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        let start = self.0.len();
        for glyph in run.glyphs() {
            let Some(text) = glyph.as_unicode() else { continue };
            let advance = match &**glyph {
                font::Glyph::Outline(g) => g.advance_width(),
                font::Glyph::Type3(g) => g.advance_width(),
            }
            .filter(|a| *a > 0.)
            .unwrap_or(500.) as f64;
            let place: Affine = props.transform * glyph.transform();
            let corners = [(0., GLYPH_DESCENT), (advance, GLYPH_DESCENT), (0., GLYPH_ASCENT), (advance, GLYPH_ASCENT)]
                .map(|(x, y)| place * Point::new(x, y));
            let bounds = corners.iter().skip(1).fold(Rect::from_points(corners[0], corners[0]), |r, p| r.union_pt(*p));
            let (origin, end) = (place * Point::ZERO, place * Point::new(advance, 0.));
            let text = match text {
                BfString::Char(c) => c.to_string(),
                BfString::String(s) => s,
            };
            self.0.push(Glyph {
                text,
                bounds: [bounds.x0 as f32, bounds.y0 as f32, bounds.width() as f32, bounds.height() as f32],
                origin: (origin.x as f32, origin.y as f32),
                end: (end.x as f32, end.y as f32),
                em: corners[0].distance(corners[2]) as f32,
            });
        }
        let added = self.0.len() - start;
        if added > 0 && start >= added && self.0[start - added..start] == self.0[start..] {
            self.0.truncate(start);
        }
    }

    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode, _: bool, _: bool) {}
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}
