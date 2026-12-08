use std::path::PathBuf;

use betteroffice_pptx::{Presentation, Primitive, SurfaceDisplayList};
use zgx::compose::{NodeHandle, RowAlign, ScrollIntoView};

use super::paint::Images;
use crate::app::{App, Page, Problem};
use crate::format::Format;
use crate::recent;

pub struct Deck {
    pub slides: Vec<Option<SurfaceDisplayList>>,
    pub images: Images,
    pub size: (f32, f32),
}

fn assets<'a>(primitives: &'a [Primitive], found: &mut Vec<&'a str>) {
    for primitive in primitives {
        match primitive {
            Primitive::Image { asset_id: Some(id), .. } => found.push(id),
            Primitive::Chart { primitives, .. } | Primitive::Table { primitives, .. } => assets(primitives, found),
            _ => {}
        }
    }
}

pub fn read_deck(bytes: &[u8], name: &str) -> Result<Deck, Problem> {
    let deck = Presentation::open(bytes).map_err(|e| match e {
        betteroffice_pptx::Error::Parse(_) => Problem {
            title: format!("{name} couldn't be opened"),
            body: "It may be password-protected or damaged. Offlet can't open protected files yet; remove the password in the app that set it, then try again.".into(),
            locked: true,
        },
        e => Problem { title: format!("{name} couldn't be opened"), body: e.to_string(), locked: false },
    })?;
    let slides: Vec<Option<SurfaceDisplayList>> =
        (0..deck.slides().len()).map(|i| deck.render_slide(i).ok().map(|r| r.display_list)).collect();
    let mut ids = Vec::new();
    for list in slides.iter().flatten() {
        assets(&list.primitives, &mut ids);
    }
    let mut images = Images::new();
    for id in ids {
        if images.contains_key(id) {
            continue;
        }
        if let Ok(bytes) = deck.media_bytes(id)
            && let Ok(image) = zgx_gpu::assets::decode_image(&bytes)
        {
            images.insert(id.to_string(), image);
        }
    }
    let size = slides.iter().flatten().next().map_or((1280., 720.), |l| (l.width, l.height));
    Ok(Deck { slides, images, size })
}

pub fn reveal(thumb: &NodeHandle) {
    thumb.scroll_into_view(ScrollIntoView { block: RowAlign::Nearest, ..Default::default() });
}

impl App {
    pub fn show_deck(&self, deck: Deck, path: PathBuf) {
        self.nodes.borrow_mut().thumbs.clear();
        self.slide_count.set(deck.slides.len());
        *self.reader.borrow_mut() = None;
        *self.deck.borrow_mut() = Some(deck);
        self.slide.set(0);
        self.zoom.set(1.);
        self.scroll.set((0., 0.));
        self.file_name.set(crate::app::file_name(&path));
        self.recents.set(recent::remember(&path));
        self.touch();
        self.show_title();
        self.page.set(Page::Viewer(Format::Pptx));
        self.focus_stage();
    }

    pub fn focus_stage(&self) {
        if let Some(stage) = self.nodes.borrow().stage.clone() {
            stage.focus();
        }
    }

    pub fn go_to_slide(&self, index: usize) {
        let last = self.slide_count.get().saturating_sub(1);
        let index = index.min(last);
        if index != self.slide.get() {
            self.slide.set(index);
            self.scroll.set((0., 0.));
        }
        if let Some(thumb) = self.nodes.borrow().thumbs.get(index) {
            reveal(thumb);
        }
    }

    pub fn present(&self, from: usize) {
        if self.slide_count.get() == 0 {
            return;
        }
        self.go_to_slide(from);
        self.presenting.set(true);
        self.window.set_fullscreen(true);
    }

    pub fn advance(&self, forward: bool) {
        let (at, ended) = (self.slide.get(), self.show_ended.get());
        match (forward, ended) {
            (true, true) => self.stop_presenting(),
            (true, false) if at + 1 < self.slide_count.get() => self.go_to_slide(at + 1),
            (true, false) => {
                self.show_ended.set(true);
            }
            (false, true) => {
                self.show_ended.set(false);
            }
            (false, false) => self.go_to_slide(at.saturating_sub(1)),
        }
    }

    pub fn present_jump(&self, index: usize) {
        self.show_ended.set(false);
        self.go_to_slide(index);
    }

    pub fn stop_presenting(&self) {
        self.presenting.set(false);
        self.show_ended.set(false);
        self.window.set_fullscreen(false);
        self.go_to_slide(self.slide.get());
        self.focus_stage();
    }
}
