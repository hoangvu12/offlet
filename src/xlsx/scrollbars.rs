use std::cell::RefCell;
use std::rc::Rc;

use zgx::canvas::Path;
use zgx::compose::NodeHandle;
use zgx::compose::prelude::*;
use zgx::input::{InputEvent, PointerButton};
use zgx::reactive::Signal;
use zgx::scene::{Color, Rect};

use super::geometry::{COLUMN_HEADER_HEIGHT as HEAD_H, ROW_HEADER_WIDTH as HEAD_W};
use super::structure::Axis;
use crate::app::App;
use crate::theme;

const STRIP: f32 = 16.;
const THIN: f32 = 6.;
const THICK: f32 = 8.;
const CLEAR_OF_RESIZE_BAND: f32 = 6.;
const END_GAP: f32 = 2.;
const MIN_THUMB: f32 = 24.;
const SHEET_INK: u32 = theme::LIGHT.ink;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Span {
    offset: f32,
    end: f32,
    room: f32,
}

impl Span {
    fn thumb(self, track: f32) -> (f32, f32) {
        let len = (track * self.room / (self.end + self.room)).clamp(MIN_THUMB.min(track), track);
        let start = if self.end > 0. { (track - len) * (self.offset / self.end).clamp(0., 1.) } else { 0. };
        (start, len)
    }

    fn offset_at(self, start: f32, track: f32) -> f32 {
        let travel = track - self.thumb(track).1;
        if travel > 0. { (start / travel).clamp(0., 1.) * self.end } else { 0. }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Grab {
    from: f32,
    span: Span,
}

fn span(app: &App, axis: Axis) -> Option<Span> {
    let doc = app.doc.borrow();
    let panes = app.panes(doc.as_ref()?)?;
    let (room_x, room_y) = app.viewport.get();
    let (pane, room) = match axis {
        Axis::Cols => (&panes.cols, room_x),
        Axis::Rows => (&panes.rows, room_y),
    };
    let room = (room / app.zoom.get() - pane.frozen_extent()).max(0.);
    Some(Span { offset: pane.scroll, end: pane.limit.max(pane.scroll), room })
}

fn scroll_to(app: &App, axis: Axis, to: f32) {
    let (x, y) = app.scroll.get();
    app.scroll.set(match axis {
        Axis::Cols => (to, y),
        Axis::Rows => (x, to),
    });
}

fn along(axis: Axis, (x, y): (f32, f32)) -> f32 {
    match axis {
        Axis::Cols => x,
        Axis::Rows => y,
    }
}

fn shade(alpha: u8) -> Color {
    let Color(r, g, b, _) = theme::color(SHEET_INK);
    Color(r, g, b, alpha)
}

pub fn scrollbars(app: &App) -> [View; 2] {
    let (down, across) = (app.clone(), app.clone());
    [
        component(move |cx| bar(&down, Axis::Rows, cx.state(false), cx.state(None)).absolute().right(0.).top(HEAD_H).bottom(STRIP).w(STRIP)),
        component(move |cx| bar(&across, Axis::Cols, cx.state(false), cx.state(None)).absolute().bottom(0.).left(HEAD_W).right(STRIP).h(STRIP)),
    ]
}

fn bar(app: &App, axis: Axis, hover: Signal<bool>, grab: Signal<Option<Grab>>) -> View {
    let draw = {
        let (app, hover, grab) = (app.clone(), hover.clone(), grab.clone());
        move |(w, h): (f32, f32)| {
            app.revision.get();
            let mut canvas = Canvas::new();
            let Some(s) = span(&app, axis) else { return canvas };
            let track = along(axis, (w, h));
            let (start, len) = s.thumb(track);
            if len >= track {
                return canvas;
            }
            let held = grab.get().is_some();
            let lit = held || hover.get();
            let thick = if lit { THICK } else { THIN };
            let (start, len) = (start + END_GAP, len - 2. * END_GAP);
            let rect = match axis {
                Axis::Rows => Rect::new(w - CLEAR_OF_RESIZE_BAND - thick, start, thick, len),
                Axis::Cols => Rect::new(start, h - CLEAR_OF_RESIZE_BAND - thick, len, thick),
            };
            let alpha = if held { 0x73 } else if lit { 0x5C } else { 0x38 };
            if let Ok(thumb) = Path::rounded_rect(rect, thick / 2.) {
                canvas.fill(thumb, shade(alpha));
            }
            canvas
        }
    };
    let node: Rc<RefCell<Option<NodeHandle>>> = Rc::default();
    let events = {
        let (app, node) = (app.clone(), node.clone());
        move |e: &mut zgx::input::EventContext| {
            let Some(b) = node.borrow().as_ref().and_then(|n| n.window_bounds()) else { return };
            let local = |x: f32, y: f32| along(axis, (x - b.x, y - b.y));
            let track = along(axis, (b.width, b.height));
            match e.event.clone() {
                InputEvent::PointerEnter | InputEvent::PointerMove { .. } if grab.get().is_none() && !hover.get() => {
                    hover.set(true);
                }
                InputEvent::PointerLeave if grab.get().is_none() => {
                    hover.set(false);
                }
                InputEvent::PointerDown { x, y, button: PointerButton::Primary } => {
                    let Some(s) = span(&app, axis) else { return };
                    let at = local(x, y);
                    let (start, len) = s.thumb(track);
                    e.prevent_default();
                    if at < start {
                        scroll_to(&app, axis, (s.offset - s.room).max(0.));
                    } else if at > start + len {
                        scroll_to(&app, axis, (s.offset + s.room).min(s.end));
                    } else {
                        grab.set(Some(Grab { from: at - start, span: s }));
                        e.capture_pointer();
                    }
                }
                InputEvent::PointerMove { x, y } if let Some(g) = grab.get() => {
                    scroll_to(&app, axis, g.span.offset_at(local(x, y) - g.from, track));
                }
                InputEvent::PointerUp { x, y, .. } if let Some(g) = grab.get() => {
                    scroll_to(&app, axis, g.span.offset_at(local(x, y) - g.from, track));
                    grab.set(None);
                    e.release_pointer();
                    hover.set(x >= b.x && y >= b.y && x < b.x + b.width && y < b.y + b.height);
                }
                InputEvent::Scroll { delta_x, delta_y, .. } => {
                    let zoom = app.zoom.get();
                    app.scroll_by(delta_x / zoom, delta_y / zoom);
                }
                _ => {}
            }
        }
    };
    canvas(draw).on_mount(move |handle| *node.borrow_mut() = Some(handle)).on_event(events)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumb_shows_the_share_and_place_of_the_view() {
        let middle = Span { offset: 500., end: 1000., room: 500. };
        assert_eq!(middle.thumb(300.), (100., 100.));
        assert_eq!(middle.offset_at(100., 300.), 500.);
        let at_end = Span { offset: 1000., end: 1000., room: 500. };
        assert_eq!(at_end.thumb(300.), (200., 100.));
    }

    #[test]
    fn thumb_keeps_a_grabbable_length_on_long_sheets() {
        let long = Span { offset: 0., end: 1_000_000., room: 500. };
        assert_eq!(long.thumb(300.).1, MIN_THUMB);
        assert_eq!(long.offset_at(300. - MIN_THUMB, 300.), 1_000_000.);
    }
}
