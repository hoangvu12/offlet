use std::cell::Cell;
use std::rc::Rc;

use zgx::canvas::Path;
use zgx::compose::prelude::*;
use zgx::cursor::Cursor;
use zgx::input::{EventPhase, InputEvent, Key, PointerButton};
use zgx::scene::{BoxShadow, CanvasView, Color, Rect, Transform};
use zgx::style::ObjectFit;
use zgx::theme::Themes;

use super::Viewer;
use super::layout::step;
use crate::icons::{Icon, icon};
use crate::theme::{self, Palette, color};
use crate::ui::icon_button;

const BAR: f32 = 8.;
const MIN_THUMB: f32 = 32.;
const NOTCH: f32 = 80.;

fn tint(value: u32, alpha: u8) -> Color {
    let Color(r, g, b, _) = color(value);
    Color(r, g, b, alpha)
}

#[derive(Clone, Copy)]
struct Thumb {
    rect: Rect,
    travel: f32,
    range: f32,
}

fn thumbs(viewer: &Viewer, w: f32, h: f32) -> (Option<Thumb>, Option<Thumb>) {
    let zoom = viewer.zoom();
    let Some((cw, ch)) = viewer.with_layout(|l| l.content(zoom)) else { return (None, None) };
    let (sx, sy) = viewer.scroll.get();
    let vertical = (ch > h).then(|| {
        let length = (h * h / ch).max(MIN_THUMB);
        let travel = h - length;
        Thumb { rect: Rect::new(w - BAR, sy / (ch - h) * travel, BAR, length), travel, range: ch - h }
    });
    let horizontal = (cw > w).then(|| {
        let length = (w * w / cw).max(MIN_THUMB);
        let travel = w - BAR - length;
        Thumb { rect: Rect::new(sx / (cw - w) * travel, h - BAR, length, BAR), travel, range: cw - w }
    });
    (vertical, horizontal)
}

fn runs(boxes: &[[f32; 4]]) -> Vec<[f32; 4]> {
    let mut out: Vec<[f32; 4]> = Vec::new();
    for b in boxes.iter().filter(|b| b[2] > 0. && b[3] > 0.) {
        match out.last_mut() {
            Some(last) if (last[1] - b[1]).abs() < 0.5 && (last[3] - b[3]).abs() < 0.5 && b[0] <= last[0] + last[2] + 1. && b[0] >= last[0] => {
                last[2] = last[2].max(b[0] + b[2] - last[0]);
            }
            _ => out.push(*b),
        }
    }
    out
}

fn paint_marks(canvas: &mut Canvas, viewer: &Viewer, width: f32, p: &Palette) {
    let zoom = viewer.zoom();
    let hit = viewer.hit.get();
    for page in 0..viewer.page_count() {
        let hits = viewer.hits_on(page);
        let selected = viewer.selected_on(page).filter(|(s, e)| s < e);
        if hits.is_empty() && selected.is_none() {
            continue;
        }
        let Some((frame, (pw, _))) = viewer.with_layout(|l| (l.frame(page, zoom, width), l.size(page))) else { continue };
        let k = frame.w / pw;
        let mut mark = |boxes: &[[f32; 4]], fill: Color| {
            for b in runs(boxes) {
                canvas.fill(Path::rectangle(Rect::new(frame.x + b[0] * k, frame.y + b[1] * k, b[2] * k, b[3] * k)), fill);
            }
        };
        viewer.page_text(page, |text| {
            for (i, (start, end)) in hits.iter().enumerate() {
                let current = hit == Some((page, i));
                mark(&text.boxes[*start..*end], if current { Color(255, 140, 0, 150) } else { Color(255, 212, 0, 110) });
            }
            if let Some((start, end)) = selected {
                mark(&text.boxes[start..end], tint(p.accent, 80));
            }
        });
    }
}

fn snap(v: f32, pixel_scale: f32) -> f32 {
    (v * pixel_scale).round() / pixel_scale
}

fn sheet(viewer: &Viewer, page: usize) -> View {
    let place = {
        let viewer = viewer.clone();
        move || {
            let (zoom, (sx, sy), (vw, _)) = (viewer.zoom(), viewer.scroll.get(), viewer.viewport.get());
            let s = viewer.pixel_scale.get();
            match viewer.with_layout(|l| l.frame(page, zoom, vw)) {
                Some(f) => Styles::new().left(snap(f.x - sx, s)).top(snap(f.y - sy, s)).w(snap(f.w, s)).h(snap(f.h, s)),
                None => Styles::new().w(0.).h(0.),
            }
        }
    };
    let picture = {
        let viewer = viewer.clone();
        move || {
            viewer.revision.get();
            viewer.image(page)
        }
    };
    div()
        .absolute()
        .reactive_style(place)
        .bg(rgb(0xFFFFFF))
        .shadow(BoxShadow { color: Color(0, 0, 0, 48), offset: Transform { x: 0., y: 1. }, blur_radius: 3., spread: 0. })
        .pointer_events(false)
        .child_when(picture, |image, _| zgx::compose::image("", image).object_fit(ObjectFit::Fill).w_full().h_full())
}

fn thumb_style(viewer: &Viewer, themes: &Rc<Themes>, vertical: bool) -> impl FnMut() -> Styles + 'static {
    let (viewer, themes) = (viewer.clone(), themes.clone());
    move || {
        let fill = tint(theme::current(&themes).muted, 140);
        viewer.scroll.get();
        let (w, h) = viewer.viewport.get();
        let (v, horizontal) = thumbs(&viewer, w, h);
        match if vertical { v } else { horizontal } {
            Some(t) => Styles::new().left(t.rect.x + 2.).top(t.rect.y + 2.).w(t.rect.width - 4.).h(t.rect.height - 4.).bg(fill).visible(),
            None => Styles::new().w(0.).h(0.).invisible(),
        }
    }
}

#[derive(Clone, Copy)]
enum Drag {
    None,
    Select,
    Thumb { vertical: bool, from: f32, scroll: f32, thumb: Thumb },
}

pub fn pages(viewer: &Viewer, themes: Rc<Themes>) -> View {
    let bounds: Rc<Cell<Rect>> = Rc::new(Cell::new(Rect::new(0., 0., 0., 0.)));

    let marks = {
        let (viewer, themes) = (viewer.clone(), themes.clone());
        move |(w, h): (f32, f32)| {
            viewer.revision.get();
            viewer.selection.get();
            viewer.viewport.set((w, h));
            let (sx, sy) = viewer.scroll.with_untracked(|s| *s);
            viewer.scroll_to(sx, sy);
            let mut canvas = Canvas::new();
            paint_marks(&mut canvas, &viewer, w, &theme::current(&themes));
            canvas
        }
    };
    let marks_view = {
        let viewer = viewer.clone();
        move || {
            let (sx, sy) = viewer.scroll.get();
            CanvasView { x: -sx, y: -sy, scale: 1. }
        }
    };
    let shown = {
        let viewer = viewer.clone();
        move || {
            viewer.revision.get();
            viewer.want();
            let (zoom, (_, sy), (_, h)) = (viewer.zoom(), viewer.scroll.get(), viewer.viewport.get());
            viewer.with_layout(|l| (l.page_at(sy, zoom)..=l.page_at(sy + h, zoom)).collect()).unwrap_or_default()
        }
    };
    let caret_at = {
        let (viewer, bounds) = (viewer.clone(), bounds.clone());
        move |x: f32, y: f32| -> Option<super::Caret> {
            let b = bounds.get();
            let (lx, ly) = (x - b.x, y - b.y);
            let zoom = viewer.zoom();
            let (sx, sy) = viewer.scroll.get();
            let (vw, _) = viewer.viewport.get();
            let (page, frame, (pw, _)) = viewer.with_layout(|l| {
                let page = l.page_at(sy + ly, zoom);
                (page, l.frame(page, zoom, vw), l.size(page))
            })?;
            let k = frame.w / pw;
            let caret = viewer.page_text(page, |t| t.caret_at((lx + sx - frame.x) / k, (ly + sy - frame.y) / k))??;
            Some((page, caret))
        }
    };

    let mut drag = Drag::None;
    let events = {
        let (viewer, bounds) = (viewer.clone(), bounds.clone());
        move |e: &mut zgx::input::EventContext| match e.event.clone() {
            InputEvent::PointerDown { x, y, button: PointerButton::Primary } => {
                e.focus();
                e.capture_pointer();
                let b = bounds.get();
                let (lx, ly) = (x - b.x, y - b.y);
                let (vertical, horizontal) = thumbs(&viewer, b.width, b.height);
                let grab = |thumb: Option<Thumb>, along: f32, across: f32, vertical: bool| {
                    let thumb = thumb?;
                    let r = thumb.rect;
                    let (start, length, edge) = if vertical { (r.y, r.height, r.x) } else { (r.x, r.width, r.y) };
                    (across >= edge).then_some((thumb, along, start, length, vertical))
                };
                if let Some((thumb, along, start, length, vertical)) = grab(vertical, ly, lx, true).or_else(|| grab(horizontal, lx, ly, false)) {
                    if along < start || along > start + length {
                        let moved = (along - start - length / 2.) / thumb.travel.max(1.) * thumb.range;
                        if vertical { viewer.scroll_by(0., moved) } else { viewer.scroll_by(moved, 0.) }
                    }
                    let (sx, sy) = viewer.scroll.get();
                    drag = Drag::Thumb { vertical, from: along, scroll: if vertical { sy } else { sx }, thumb };
                    return;
                }
                viewer.selection.set(caret_at(x, y).map(|c| (c, c)));
                drag = Drag::Select;
            }
            InputEvent::PointerMove { x, y } => {
                let b = bounds.get();
                match drag {
                    Drag::Thumb { vertical, from, scroll, thumb } => {
                        let along = if vertical { y - b.y } else { x - b.x };
                        let to = scroll + (along - from) / thumb.travel.max(1.) * thumb.range;
                        let (sx, sy) = viewer.scroll.get();
                        if vertical { viewer.scroll_to(sx, to) } else { viewer.scroll_to(to, sy) }
                    }
                    Drag::Select => {
                        if let (Some((anchor, _)), Some(caret)) = (viewer.selection.get(), caret_at(x, y)) {
                            viewer.selection.set(Some((anchor, caret)));
                        }
                    }
                    Drag::None => {
                        let zoom = viewer.zoom();
                        let (sx, sy) = viewer.scroll.get();
                        let (lx, ly) = (x - b.x + sx, y - b.y + sy);
                        let on_page = viewer
                            .with_layout(|l| {
                                let f = l.frame(l.page_at(ly, zoom), zoom, b.width);
                                lx >= f.x && lx <= f.x + f.w && ly >= f.y && ly <= f.y + f.h
                            })
                            .unwrap_or(false);
                        viewer.over_text.set(on_page && x - b.x < b.width - BAR);
                    }
                }
            }
            InputEvent::PointerUp { .. } => {
                if matches!(drag, Drag::Select) && viewer.selection.get().is_some_and(|(a, b)| a == b) {
                    viewer.selection.set(None);
                }
                drag = Drag::None;
                e.release_pointer();
            }
            InputEvent::Pinch { x, y, delta } => {
                let b = bounds.get();
                viewer.set_zoom(viewer.zoom() * (1. + delta), Some((x - b.x, y - b.y)));
                e.prevent_default();
                e.stop_propagation();
            }
            InputEvent::Scroll { x, y, delta_x, delta_y } => {
                let modifiers = e.pointer_modifiers();
                if modifiers.control {
                    let b = bounds.get();
                    viewer.set_zoom(viewer.zoom() * 1.1_f32.powf(-delta_y / NOTCH), Some((x - b.x, y - b.y)));
                } else if modifiers.shift && delta_x == 0. {
                    viewer.scroll_by(delta_y, 0.);
                } else {
                    viewer.scroll_by(delta_x, delta_y);
                }
                e.prevent_default();
                e.stop_propagation();
            }
            InputEvent::KeyDown { key, modifiers, .. } => {
                let handled = match key {
                    Key::ArrowUp => { viewer.scroll_lines(-1.); true }
                    Key::ArrowDown => { viewer.scroll_lines(1.); true }
                    Key::ArrowLeft => { viewer.scroll_by(-40., 0.); true }
                    Key::ArrowRight => { viewer.scroll_by(40., 0.); true }
                    Key::PageUp => { viewer.scroll_pages(-1.); true }
                    Key::PageDown => { viewer.scroll_pages(1.); true }
                    Key::Character(ref c) if c == " " => { viewer.scroll_pages(if modifiers.shift { -1. } else { 1. }); true }
                    Key::Home => { viewer.scroll_to(0., 0.); true }
                    Key::End => { viewer.scroll_to(0., f32::MAX); true }
                    Key::Escape => { viewer.selection.set(None); true }
                    _ => false,
                };
                if handled {
                    e.prevent_default();
                    e.stop_propagation();
                }
            }
            _ => {}
        }
    };

    let look = {
        let (over_text, themes) = (viewer.over_text.clone(), themes.clone());
        move || {
            Styles::new()
                .cursor(if over_text.get() { Cursor::Text } else { Cursor::Default })
                .bg(color(theme::current(&themes).backdrop))
        }
    };

    let sheets = {
        let viewer = viewer.clone();
        move |page, _: &mut zgx::compose::Context| sheet(&viewer, page)
    };
    let bar = |vertical| div().absolute().rounded(2.).pointer_events(false).reactive_style(thumb_style(viewer, &themes, vertical));

    div()
        .w_full()
        .h_full()
        .overflow_hidden()
        .child(keyed(shown, sheets).absolute().left(0.).top(0.).w_full().h_full().pointer_events(false))
        .child(canvas(marks).canvas_view(marks_view).absolute().left(0.).top(0.).w_full().h_full().pointer_events(false))
        .child(bar(true))
        .child(bar(false))
        .focusable(true)
        .reactive_style(look)
        .on_mount({
            let viewer = viewer.clone();
            move |handle| {
                if let Some(scene) = handle.scene() {
                    viewer.pixel_scale.set(scene.borrow().pixel_scale().max(1.));
                }
                viewer.nodes.borrow_mut().pages = Some(handle);
            }
        })
        .on_event({
            let viewer = viewer.clone();
            let mut events = events;
            move |e| {
                if let Some(handle) = viewer.nodes.borrow().pages.as_ref() {
                    if let Some(r) = handle.window_bounds() {
                        bounds.set(r);
                    }
                    if let Some(scene) = handle.scene() {
                        viewer.pixel_scale.set(scene.borrow().pixel_scale().max(1.));
                    }
                }
                events(e)
            }
        })
}

fn find_keys(viewer: &Viewer) -> impl FnMut(&mut zgx::input::EventContext) + 'static {
    let viewer = viewer.clone();
    move |e| {
        if e.phase == EventPhase::Bubble {
            return;
        }
        let InputEvent::KeyDown { key, modifiers, .. } = &e.event else { return };
        match key {
            Key::Enter => viewer.step_hit(!modifiers.shift),
            Key::Escape => viewer.close_find(),
            _ => return,
        }
        e.prevent_default();
        e.stop_propagation();
    }
}

fn find_bar(viewer: &Viewer) -> View {
    let count = {
        let viewer = viewer.clone();
        text_signal(move || {
            viewer.revision.get();
            viewer.hit.get();
            if viewer.query.with(|q| q.trim().is_empty()) {
                return String::new();
            }
            match viewer.search_progress() {
                (_, 0, false) => "Searching…".into(),
                (_, 0, true) => "No matches".into(),
                (Some(at), total, _) => format!("{at} of {total}"),
                (None, total, _) => format!("{total} matches"),
            }
        })
        .text_size(12.)
        .text_color(theme::muted())
    };
    let input = text_input("Find in document", viewer.query.clone())
        .w(260.)
        .h(28.)
        .px(8.)
        .rounded(4.)
        .border(1.)
        .border_color(theme::hairline())
        .bg(theme::paper())
        .text_size(13.)
        .text_color(theme::ink())
        .on_mount({
            let viewer = viewer.clone();
            move |handle| {
                handle.focus();
                handle.select_all();
                viewer.nodes.borrow_mut().find = Some(handle);
            }
        })
        .on_event(find_keys(viewer));
    let watcher = {
        let viewer = viewer.clone();
        component(move |cx| {
            let (runtime, query, viewer) = (cx.runtime(), viewer.query.clone(), viewer.clone());
            let quiet = runtime.clone();
            cx.retain(runtime.effect(move || {
                query.get();
                quiet.untracked(|| viewer.search());
            }));
            div()
        })
    };
    let (up, down, close) = (viewer.clone(), viewer.clone(), viewer.clone());
    column()
        .w_full()
        .child(watcher)
        .child(
            row()
                .w_full()
                .h(40.)
                .bg(theme::chrome())
                .items_center()
                .px(12.)
                .gap(8.)
                .child(div().text_color(theme::muted()).child(icon(Icon::Search, 16.)))
                .child(input)
                .child(row().min_w(88.).child(count))
                .child(icon_button("Previous match", Icon::ChevronUp, 28., move || up.step_hit(false)))
                .child(icon_button("Next match", Icon::ChevronDown, 28., move || down.step_hit(true)))
                .child(div().grow())
                .child(icon_button("Close find", Icon::Close, 28., move || close.close_find())),
        )
        .child(div().w_full().h(1.).bg(theme::hairline()))
}

fn bottom_bar(viewer: &Viewer) -> View {
    let position = {
        let viewer = viewer.clone();
        text_signal(move || {
            viewer.revision.get();
            viewer.scroll.get();
            let count = viewer.page_count();
            if count == 0 { String::new() } else { format!("Page {} of {}", viewer.current_page() + 1, count) }
        })
        .text_size(12.)
        .text_color(theme::ink())
    };
    let zoom_label = {
        let viewer = viewer.clone();
        text_signal(move || format!("{:.0}%", viewer.zoom() * 100.)).text_size(12.).text_color(theme::ink())
    };
    let (fit, out, inn) = (viewer.clone(), viewer.clone(), viewer.clone());
    column()
        .w_full()
        .child(div().w_full().h(1.).bg(theme::hairline()))
        .child(
            row()
                .w_full()
                .h(36.)
                .bg(theme::chrome())
                .items_center()
                .pl(16.)
                .pr(9.)
                .child(position)
                .child(div().grow())
                .child(
                    row()
                        .items_center()
                        .gap(2.)
                        .child(icon_button("Fit to width", Icon::FitWidth, 28., move || fit.fit_width()))
                        .child(div().w(8.))
                        .child(icon_button("Zoom out", Icon::Minus, 28., move || out.set_zoom(step(out.zoom(), false), None)))
                        .child(row().w(48.).justify_center().child(zoom_label))
                        .child(icon_button("Zoom in", Icon::Plus, 28., move || inn.set_zoom(step(inn.zoom(), true), None))),
                ),
        )
}

pub fn viewer(viewer: &Viewer, themes: Rc<Themes>) -> View {
    let finding = {
        let finding = viewer.finding.clone();
        move || finding.get().then_some(())
    };
    let bar = viewer.clone();
    column()
        .w_full()
        .h_full()
        .child(div().w_full().child_when(finding, move |_, _| find_bar(&bar)))
        .child(div().grow().min_h(0.).w_full().overflow_hidden().child(pages(viewer, themes)))
        .child(bottom_bar(viewer))
}
