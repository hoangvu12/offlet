use std::cell::{Cell, RefCell};
use std::rc::Rc;

use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETWHEELSCROLLLINES, SystemParametersInfoW};

use zgx::canvas::{CanvasText, Path, Stroke, TextAnchor, TextBaseline};
use zgx::compose::prelude::*;
use zgx::input::{InputEvent, Key, Modifiers, PointerButton};
use zgx::scene::Rect;
use zgx::text_layout::{FontFamily, FontStyle};
use zgx::theme::Themes;

use super::deck::{Deck, reveal};
use super::paint::{Placement, paint};
use crate::app::App;
use crate::controls::button;
use crate::theme::{self, color};
use crate::ui::zoom_controls;

const MARGIN: f32 = 32.;
const THUMB_WIDTH: f32 = 168.;

fn label(text: &str, x: f32, y: f32, size: f32, ink: zgx::scene::Color) -> CanvasText {
    CanvasText {
        text: text.into(),
        x,
        y,
        size,
        color: ink,
        font: FontStyle { family: FontFamily::Named("Segoe UI".into()), ..Default::default() },
        anchor: TextAnchor::Center,
        baseline: TextBaseline::Middle,
        known_size: Default::default(),
        width: f32::INFINITY,
    }
}

fn page(canvas: &mut Canvas, deck: &Deck, index: usize, at: Placement) {
    match deck.slides.get(index) {
        Some(Some(list)) => paint(canvas, list, &deck.images, at),
        _ => {
            let (w, h) = (deck.size.0 * at.scale, deck.size.1 * at.scale);
            canvas.fill(Path::rectangle(Rect::new(at.x, at.y, w, h)), rgb(0xFFFFFF));
            canvas.text(label("This slide couldn't be shown", at.x + w / 2., at.y + h / 2., (14. * at.scale * 2.).clamp(8., 18.), rgb(0x5F6670)));
        }
    }
}

pub fn keys(app: &App, key: &Key, modifiers: &Modifiers) -> bool {
    let last = app.slide_count.get().saturating_sub(1);
    let at = app.slide.get();
    if app.presenting.get() {
        match key {
            Key::ArrowRight | Key::ArrowDown | Key::PageDown | Key::Enter | Key::Space => app.advance(true),
            Key::Character(c) if c.eq_ignore_ascii_case("n") => app.advance(true),
            Key::ArrowLeft | Key::ArrowUp | Key::PageUp | Key::Backspace => app.advance(false),
            Key::Character(c) if c.eq_ignore_ascii_case("p") => app.advance(false),
            Key::Home => app.present_jump(0),
            Key::End => app.present_jump(last),
            Key::Escape => app.stop_presenting(),
            _ => return false,
        }
        return true;
    }
    if modifiers.control || modifiers.alt {
        return false;
    }
    match key {
        Key::ArrowLeft | Key::ArrowUp | Key::PageUp => app.go_to_slide(at.saturating_sub(1)),
        Key::ArrowRight | Key::ArrowDown | Key::PageDown => app.go_to_slide(at + 1),
        Key::Home => app.go_to_slide(0),
        Key::End => app.go_to_slide(last),
        Key::Function(5) if modifiers.shift => app.present(at),
        Key::Function(5) => app.present(0),
        _ => return false,
    }
    true
}

#[derive(Default)]
struct Travel {
    distance: f32,
    slides: i32,
}

impl Travel {
    fn slides(&mut self, delta: f32, notch: f32) -> i32 {
        if self.distance * delta < 0. {
            *self = Self::default();
        }
        self.distance += delta;
        let due = (self.distance / notch).round() as i32;
        let step = due - self.slides;
        self.slides = due;
        step
    }
}

/// The points zgx-desktop scrolls for one wheel notch: Windows' lines per notch at 100/3 points each,
/// or 7/8 of the view when Windows scrolls a screen at a time.
fn notch(page: f32) -> f32 {
    let mut lines: u32 = 3;
    unsafe { SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, (&raw mut lines).cast(), 0) };
    if lines == u32::MAX { page * 0.875 } else { lines as f32 * 100. / 3. }
}

fn stage(app: &App, themes: Rc<Themes>) -> View {
    let room: Rc<Cell<(f32, f32)>> = Rc::new(Cell::new((0., 0.)));
    let height = Rc::new(Cell::new(0.));
    let travel = RefCell::new(Travel::default());
    let draw = {
        let (app, room, height) = (app.clone(), room.clone(), height.clone());
        move |(w, h): (f32, f32)| {
            height.set(h);
            app.revision.get();
            let index = app.slide.get();
            let zoom = app.zoom.get();
            let (sx, sy) = app.scroll.get();
            let palette = theme::current(&themes);
            let mut canvas = Canvas::new();
            canvas.fill(Path::rectangle(Rect::new(0., 0., w, h)), color(palette.chrome));
            let deck = app.deck.borrow();
            let Some(deck) = deck.as_ref() else { return canvas };
            if deck.slides.is_empty() {
                canvas.text(label("This presentation has no slides", w / 2., h / 2., 14., color(palette.muted)));
                return canvas;
            }
            let (sw, sh) = deck.size;
            let fit = ((w - 2. * MARGIN) / sw).min((h - 2. * MARGIN) / sh).max(0.01);
            let scale = fit * zoom;
            let (cw, ch) = (sw * scale, sh * scale);
            let spare = (cw + 2. * MARGIN - w, ch + 2. * MARGIN - h);
            room.set((spare.0.max(0.), spare.1.max(0.)));
            let x = if spare.0 <= 0. { (w - cw) / 2. } else { MARGIN - sx.min(spare.0) };
            let y = if spare.1 <= 0. { (h - ch) / 2. } else { MARGIN - sy.min(spare.1) };
            let frame = Path::rectangle(Rect::new(x, y, cw, ch));
            canvas.shadow(frame.clone(), zgx::scene::Color(0, 0, 0, 48), Point::new(0., 1.), 3., 0.);
            page(&mut canvas, deck, index, Placement { x, y, scale });
            canvas.stroke(frame, color(palette.hairline), Stroke { width: 1., ..Default::default() });
            canvas
        }
    };
    let events = {
        let app = app.clone();
        move |e: &mut zgx::input::EventContext| match e.event.clone() {
            InputEvent::PointerDown { button: PointerButton::Primary, .. } => {
                e.focus();
            }
            InputEvent::Scroll { delta_x, delta_y, .. } => {
                let zoom = app.zoom.get();
                let (rx, ry) = room.get();
                if e.pointer_modifiers().control {
                    app.set_zoom(zoom * if delta_y < 0. { 1.1 } else { 1. / 1.1 });
                } else if rx > 0. || ry > 0. {
                    let (dx, dy) = if e.pointer_modifiers().shift && delta_x == 0. { (delta_y, 0.) } else { (delta_x, delta_y) };
                    let (x, y) = app.scroll.get();
                    app.scroll.set(((x + dx).clamp(0., rx), (y + dy).clamp(0., ry)));
                } else if delta_y != 0. {
                    let step = travel.borrow_mut().slides(delta_y, notch(height.get()));
                    if step != 0 {
                        app.go_to_slide(app.slide.get().saturating_add_signed(step as isize));
                    }
                }
            }
            _ => {}
        }
    };
    canvas(draw)
        .w_full()
        .h_full()
        .focusable(true)
        .on_mount({
            let app = app.clone();
            move |handle| app.nodes.borrow_mut().stage = Some(handle)
        })
        .on_event(events)
}

fn thumb(app: &App, index: usize, size: (f32, f32)) -> View {
    let height = THUMB_WIDTH * size.1 / size.0;
    let current = {
        let slide = app.slide.clone();
        move || slide.get() == index
    };
    let (ring, edge, number_style) = (current.clone(), current.clone(), current);
    let draw = {
        let app = app.clone();
        move |(w, _): (f32, f32)| {
            app.revision.get();
            let mut canvas = Canvas::new();
            let deck = app.deck.borrow();
            if let Some(deck) = deck.as_ref() {
                page(&mut canvas, deck, index, Placement { x: 0., y: 0., scale: w / deck.size.0 });
            }
            canvas
        }
    };
    let pick = app.clone();
    button()
        .child(
            row()
                .w_full()
                .items_start()
                .gap(6.)
                .child(row().w(24.).pt(2.).justify_end().child(text((index + 1).to_string()).text_size(12.).reactive_style(move || {
                    if number_style() {
                        Styles::new().font_weight(600).text_color(theme::ink())
                    } else {
                        Styles::new().font_weight(400).text_color(theme::muted())
                    }
                })))
                .child(
                    div()
                        .p(1.)
                        .rounded(4.)
                        .reactive_style(move || if ring() { Styles::new().bg(theme::accent()) } else { Styles::new().bg(rgba(0)) })
                        .child(
                            div()
                                .border(1.)
                                .reactive_style(move || Styles::new().border_color(if edge() { theme::accent() } else { theme::hairline() }))
                                .child(canvas(draw).w(THUMB_WIDTH).h(height)),
                        ),
                ),
        )
        .w_full()
        .pl(4.)
        .pr(12.)
        .py(4.)
        .rounded(4.)
        .bg(rgba(0))
        .border(0.)
        .hover(|s| s.bg(theme::hover()))
        .active(|s| s.bg(theme::press()))
        .on_mount({
            let app = app.clone();
            move |handle| {
                let mut nodes = app.nodes.borrow_mut();
                if nodes.thumbs.len() <= index {
                    nodes.thumbs.resize(index + 1, handle.clone());
                }
                if app.slide.get() == index {
                    let shown = handle.clone();
                    handle.after_layout(move || reveal(&shown));
                }
                nodes.thumbs[index] = handle;
            }
        })
        .on_click(move || {
            pick.go_to_slide(index);
            pick.focus_stage();
        })
}

fn rail(app: &App) -> View {
    let size = app.deck.borrow().as_ref().map_or((1280., 720.), |d| d.size);
    let count = app.slide_count.clone();
    let rail_app = app.clone();
    component(move |cx| {
        let offset = cx.state(0_f32);
        let (count, rail_app) = (count.clone(), rail_app.clone());
        scroll(offset).w(THUMB_WIDTH + 52.).h_full().bg(theme::chrome()).py(8.).px(4.).child(keyed(
            move || (0..count.get()).collect::<Vec<_>>(),
            move |index, _| thumb(&rail_app, index, size),
        ))
    })
}

fn bottom_bar(app: &App) -> View {
    let position = {
        let (slide, count) = (app.slide.clone(), app.slide_count.clone());
        text_signal(move || match count.get() {
            0 => "No slides".to_string(),
            n => format!("Slide {} of {n}", slide.get() + 1),
        })
        .text_size(12.)
        .text_color(theme::ink())
    };
    column().w_full().child(div().w_full().h(1.).bg(theme::hairline())).child(
        row()
            .w_full()
            .h(36.)
            .bg(theme::chrome())
            .items_center()
            .pl(16.)
            .pr(9.)
            .child(row().grow().child(position))
            .child(zoom_controls(app)),
    )
}

fn show(app: &App) -> View {
    let draw = {
        let app = app.clone();
        move |(w, h): (f32, f32)| {
            app.revision.get();
            let index = app.slide.get();
            let ended = app.show_ended.get();
            let mut canvas = Canvas::new();
            canvas.fill(Path::rectangle(Rect::new(0., 0., w, h)), rgb(0x000000));
            if ended {
                canvas.text(label("End of slide show. Click to exit.", w / 2., 40., 16., rgb(0xE8EAED)));
                return canvas;
            }
            let deck = app.deck.borrow();
            let Some(deck) = deck.as_ref() else { return canvas };
            let (sw, sh) = deck.size;
            let scale = (w / sw).min(h / sh);
            page(&mut canvas, deck, index, Placement { x: (w - sw * scale) / 2., y: (h - sh * scale) / 2., scale });
            canvas
        }
    };
    let clicks = app.clone();
    canvas(draw)
        .w_full()
        .h_full()
        .focusable(true)
        .on_mount(|handle| {
            handle.focus();
        })
        .on_event(move |e| {
            if let InputEvent::PointerDown { button: PointerButton::Primary, .. } = e.event {
                e.prevent_default();
                clicks.advance(true);
            }
        })
}

pub fn viewer(app: &App, themes: Rc<Themes>) -> View {
    let presenting = {
        let presenting = app.presenting.clone();
        move || presenting.get()
    };
    let app = app.clone();
    switch(presenting, move |on, _| {
        if on {
            return show(&app);
        }
        column()
            .w_full()
            .h_full()
            .child(
                row()
                    .grow()
                    .min_h(0.)
                    .w_full()
                    .child(rail(&app))
                    .child(div().w(1.).h_full().bg(theme::hairline()))
                    .child(div().grow().min_w(0.).h_full().overflow_hidden().child(stage(&app, themes.clone()))),
            )
            .child(bottom_bar(&app))
    })
}

#[cfg(test)]
mod tests {
    use super::Travel;

    fn slides(deltas: &[f32]) -> Vec<i32> {
        let mut travel = Travel::default();
        deltas.iter().map(|&d| travel.slides(d, 100.)).collect()
    }

    #[test]
    fn an_eased_notch_moves_one_slide_once_half_of_it_arrives() {
        assert_eq!(slides(&[30., 25., 20., 15., 10.]), [0, 1, 0, 0, 0]);
    }

    #[test]
    fn a_fast_swipe_skips_as_many_slides_as_notches() {
        assert_eq!(slides(&[20., 240., 70., 4.]), [0, 3, 0, 0]);
    }

    #[test]
    fn turning_back_starts_counting_again() {
        assert_eq!(slides(&[60., -30., -30.]), [1, 0, -1]);
    }
}
