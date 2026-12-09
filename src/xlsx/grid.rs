use std::cell::{Cell, RefCell};
use std::rc::Rc;

use betteroffice_xlsx::{CellRange, CellRef, GridMeta, SheetId, Workbook};
use zgx::canvas::{CanvasText, Path, Stroke, TextAnchor, TextBaseline};
use zgx::compose::prelude::*;
use zgx::cursor::Cursor;
use zgx::reactive::{Runtime, Signal};
use zgx::input::{InputEvent, PointerButton};
use zgx::scene::Rect;
use zgx::text_layout::{FontFamily, FontStyle};
use zgx::theme::Themes;

use super::geometry::{COLUMN_HEADER_HEIGHT as HEAD_H, ROW_HEADER_WIDTH as HEAD_W, column_name, columns, rows, track_at};
use super::entry::{Field, caret_follower, editor_keys, highlight};
use super::find::find_panel;
use super::keys::ready_key;
use super::menus::grid_menu;
use super::paint::measure;
use super::panes::Marks;
use super::point::{formula_help, reference_marks};
use super::resize::{Edge, edge_at};
use super::scrollbars::scrollbars;
use super::structure::Axis;
use crate::app::{App, Selection};
use crate::theme::{self, Palette, color};

pub const LAST_ROW: u32 = 1_048_575;
pub const LAST_COL: u32 = 16_383;

pub fn merge_at(wb: &Workbook, sheet: SheetId, at: CellRef) -> CellRange {
    let alone = CellRange::new(at, at);
    wb.merged_ranges(sheet, alone).ok().and_then(|m| m.into_iter().next()).unwrap_or(alone)
}

pub fn cell_box(app: &App, row: u32, col: u32) -> Option<(f32, f32, f32, f32)> {
    let doc = app.doc.borrow();
    let wb = &doc.as_ref()?.wb;
    let sheet = app.sheet_id();
    let area = merge_at(wb, sheet, CellRef::new(row, col));
    let (first, last) = (wb.cell_rect(sheet, area.start).ok()?, wb.cell_rect(sheet, area.end).ok()?);
    let panes = app.panes(doc.as_ref()?)?;
    let zoom = app.zoom.get();
    let x = panes.cols.on_screen(area.start.col, first.x);
    let y = panes.rows.on_screen(area.start.row, first.y);
    let (w, h) = (last.x + last.w - first.x, last.y + last.h - first.y);
    Some((HEAD_W + x * zoom, HEAD_H + y * zoom, w * zoom, h * zoom))
}

fn ui_text(text: String, x: f32, y: f32, size: f32, color: zgx::scene::Color, bold: bool, anchor: TextAnchor) -> CanvasText {
    CanvasText {
        text: text.into(),
        x,
        y,
        size,
        color,
        font: FontStyle { family: FontFamily::Named("Segoe UI".into()), weight: if bold { 600 } else { 400 }, ..Default::default() },
        anchor,
        baseline: TextBaseline::Top,
        known_size: Default::default(),
        width: f32::INFINITY,
    }
}

fn hairline(canvas: &mut Canvas, from: (f32, f32), to: (f32, f32), c: zgx::scene::Color) {
    if let Ok(line) = Path::line(Point::new(from.0, from.1), Point::new(to.0, to.1)) {
        canvas.stroke(line, c, Stroke { width: 1., ..Default::default() });
    }
}

fn headers(canvas: &mut Canvas, texts: &mut Vec<CanvasText>, grid: &GridMeta, size: (f32, f32), p: &Palette, rows_on: (u32, u32), cols_on: (u32, u32)) {
    let (w, h) = size;
    canvas.fill(Path::rectangle(Rect::new(HEAD_W, 0., w - HEAD_W, HEAD_H)), color(p.header_cell));
    canvas.fill(Path::rectangle(Rect::new(0., HEAD_H, HEAD_W, h - HEAD_H)), color(p.header_cell));
    let frozen_x = HEAD_W + grid.divider_x.unwrap_or(0.);
    for (strip_from, strip_to, pinned) in [(HEAD_W, frozen_x, true), (frozen_x, w, false)] {
        for t in columns(grid).filter(|t| (t.index < grid.frozen_cols.unwrap_or(0)) == pinned) {
            let x = HEAD_W + t.start;
            let (left, right) = (x.max(strip_from), (x + t.size).min(strip_to));
            if right <= left {
                continue;
            }
            let on = t.index >= cols_on.0 && t.index <= cols_on.1;
            if on {
                canvas.fill(Path::rectangle(Rect::new(left, 0., right - left, HEAD_H)), color(p.header_cell_active));
            }
            let label = ui_text(column_name(t.index), (left + right) / 2., 4., 12., color(if on { p.accent } else { p.muted }), on, TextAnchor::Center);
            if measure(&label.text, label.size, &label.font) <= right - left {
                texts.push(label);
            }
            let edge = x + t.size - 0.5;
            if edge >= strip_from && edge <= strip_to {
                hairline(canvas, (edge, 0.), (edge, HEAD_H), color(p.hairline));
            }
        }
    }
    let frozen_y = HEAD_H + grid.divider_y.unwrap_or(0.);
    for (strip_from, strip_to, pinned) in [(HEAD_H, frozen_y, true), (frozen_y, h, false)] {
        for t in rows(grid).filter(|t| (t.index < grid.frozen_rows.unwrap_or(0)) == pinned) {
            let y = HEAD_H + t.start;
            let (top, bottom) = (y.max(strip_from), (y + t.size).min(strip_to));
            if bottom <= top {
                continue;
            }
            let on = t.index >= rows_on.0 && t.index <= rows_on.1;
            if on {
                canvas.fill(Path::rectangle(Rect::new(0., top, HEAD_W, bottom - top)), color(p.header_cell_active));
            }
            if bottom - top > 10. {
                let fg = color(if on { p.accent } else { p.muted });
                texts.push(ui_text((t.index + 1).to_string(), HEAD_W / 2., (top + bottom - 16.) / 2., 12., fg, on, TextAnchor::Center));
            }
            let edge = y + t.size - 0.5;
            if edge >= strip_from && edge <= strip_to {
                hairline(canvas, (0., edge), (HEAD_W, edge), color(p.hairline));
            }
        }
    }
    canvas.fill(Path::rectangle(Rect::new(0., 0., HEAD_W, HEAD_H)), color(p.header_cell));
    hairline(canvas, (0., HEAD_H - 0.5), (w, HEAD_H - 0.5), color(p.hairline));
    hairline(canvas, (HEAD_W - 0.5, 0.), (HEAD_W - 0.5, h), color(p.hairline));
}

fn pick(app: &App, row: Option<u32>, col: Option<u32>, extend: bool) {
    match (row, col) {
        (Some(r), Some(c)) if extend => app.select(r, c, true),
        (Some(r), Some(c)) => {
            let anchor = app.doc.borrow().as_ref().map_or(CellRef::new(r, c), |d| merge_at(&d.wb, app.sheet_id(), CellRef::new(r, c)).start);
            app.select(anchor.row, anchor.col, false);
        }
        (None, Some(c)) => {
            app.select(0, c, extend);
            app.selection.mutate(|s| {
                s.anchor.0 = 0;
                s.extent = (LAST_ROW, c);
                true
            });
        }
        (Some(r), None) => {
            app.select(r, 0, extend);
            app.selection.mutate(|s| {
                s.anchor.1 = 0;
                s.extent = (r, LAST_COL);
                true
            });
        }
        (None, None) => {
            app.selection.set(Selection::range((0, 0), (LAST_ROW, LAST_COL)));
        }
    }
}

fn selected(s: Selection, row: Option<u32>, col: Option<u32>) -> bool {
    let (r0, r1) = s.rows();
    let (c0, c1) = s.cols();
    let within = |at: Option<u32>, (lo, hi): (u32, u32), last: u32| match at {
        Some(at) => (lo..=hi).contains(&at),
        None => (lo, hi) == (0, last),
    };
    within(row, (r0, r1), LAST_ROW) && within(col, (c0, c1), LAST_COL)
}

fn guide(resizing: Signal<Option<Edge>>) -> View {
    div().absolute().bg(theme::accent()).reactive_style(move || match resizing.get() {
        Some(Edge { axis: Axis::Cols, end, .. }) => Styles::new().left(end - 1.).top(0.).w(1.).h_full().visible(),
        Some(Edge { axis: Axis::Rows, end, .. }) => Styles::new().left(0.).top(end - 1.).w_full().h(1.).visible(),
        None => Styles::new().left(0.).top(0.).w(0.).h(0.).invisible(),
    })
}

fn cursor(axis: Axis) -> Cursor {
    match axis {
        Axis::Cols => Cursor::ColResize,
        Axis::Rows => Cursor::RowResize,
    }
}

pub fn grid(app: &App, themes: Rc<Themes>) -> View {
    let app = app.clone();
    component(move |cx| {
        let snapped = cx.state(None);
        let follow = cx.runtime().effect({
            let (app, snapped) = (app.clone(), snapped.clone());
            move || {
                snapped.set(app.snapped_scroll());
            }
        });
        cx.retain(follow);
        sheet_grid(&app, themes.clone(), (cx.runtime(), snapped), cx.state(None), cx.state(None))
    })
}

fn sheet_grid(app: &App, themes: Rc<Themes>, (runtime, snapped): (Runtime, Signal<Option<(f32, f32)>>), hover: Signal<Option<Axis>>, resizing: Signal<Option<Edge>>) -> View {
    let shown: Rc<RefCell<Option<GridMeta>>> = Rc::default();
    let bounds: Rc<Cell<Rect>> = Rc::new(Cell::new(Rect::new(0., 0., 0., 0.)));
    let dragging = Rc::new(Cell::new(false));
    let grab: Rc<Cell<Option<(Edge, f32)>>> = Rc::default();

    let draw = {
        let (app, shown) = (app.clone(), shown.clone());
        move |(w, h): (f32, f32)| {
            app.revision.get();
            app.sheet.get();
            let zoom = app.zoom.get();
            app.selection.get();
            app.editing.get();
            snapped.get();
            let palette = theme::current(&themes);
            app.viewport.set((w - HEAD_W, h - HEAD_H));

            let mut canvas = Canvas::new();
            canvas.fill(Path::rectangle(Rect::new(0., 0., w, h)), rgb(0xFFFFFF));
            let doc = app.doc.borrow();
            let Some(doc) = doc.as_ref() else { return canvas };
            let s = app.selection.get();
            let marks = Marks {
                rows: s.rows(),
                cols: s.cols(),
                range: !s.is_single(),
                active: (!app.editing.get()).then(|| merge_at(&doc.wb, app.sheet_id(), CellRef::new(s.cell.0, s.cell.1))),
                color: color(palette.accent),
            };
            let mut texts = Vec::new();
            let Some(grid) = runtime.untracked(|| app.panes(doc)).and_then(|panes| panes.draw(&mut canvas, &mut texts, (w, h), zoom, &marks)) else { return canvas };
            headers(&mut canvas, &mut texts, &grid, (w, h), &palette, s.rows(), s.cols());
            for text in texts {
                canvas.text(text);
            }
            *shown.borrow_mut() = Some(grid);
            canvas
        }
    };

    let hit = {
        let (shown, bounds) = (shown.clone(), bounds.clone());
        move |x: f32, y: f32| -> Option<(Option<u32>, Option<u32>)> {
            let b = bounds.get();
            let (lx, ly) = (x - b.x, y - b.y);
            let grid = shown.borrow();
            let grid = grid.as_ref()?;
            let row = (ly >= HEAD_H).then(|| track_at(rows(grid), ly - HEAD_H).map(|t| t.index)).flatten();
            let col = (lx >= HEAD_W).then(|| track_at(columns(grid), lx - HEAD_W).map(|t| t.index)).flatten();
            Some((row, col))
        }
    };

    let edge = {
        let (shown, bounds) = (shown.clone(), bounds.clone());
        move |x: f32, y: f32| {
            let b = bounds.get();
            shown.borrow().as_ref().and_then(|grid| edge_at(grid, x - b.x, y - b.y))
        }
    };

    let menu = {
        let (app, hit) = (app.clone(), hit.clone());
        move |at: &zgx::compose::ContextMenuEvent| {
            let Some((row, col)) = hit(at.x, at.y) else { return Vec::new() };
            if app.editing.get() {
                app.commit_edit();
            }
            if !selected(app.selection.get(), row, col) {
                pick(&app, row, col, false);
            }
            grid_menu(&app, row, col)
        }
    };

    let events = {
        let (app, hover, resizing) = (app.clone(), hover.clone(), resizing.clone());
        move |e: &mut zgx::input::EventContext| match e.event.clone() {
            InputEvent::PointerDown { x, y, button: PointerButton::Primary } if let Some(found) = edge(x, y) => {
                if app.editing.get() {
                    app.commit_edit();
                }
                e.prevent_default();
                if e.click_count() == 2 {
                    app.resize(found, true);
                    return;
                }
                grab.set(Some((found, if found.axis == Axis::Cols { x } else { y })));
                resizing.set(Some(found));
                e.focus();
                e.capture_pointer();
            }
            InputEvent::PointerMove { x, y } if let Some((from, start)) = grab.get() => {
                let at = if from.axis == Axis::Cols { x } else { y };
                resizing.set(Some(from.dragged(at - start)));
            }
            InputEvent::PointerUp { .. } if let Some((from, _)) = grab.take() => {
                e.release_pointer();
                if let Some(to) = resizing.get().filter(|to| *to != from) {
                    app.resize(to, false);
                }
                resizing.set(None);
            }
            InputEvent::PointerMove { x, y } if !dragging.get() => {
                let over = edge(x, y).map(|found| found.axis);
                if hover.get() != over {
                    hover.set(over);
                }
            }
            InputEvent::PointerLeave if hover.get().is_some() => {
                hover.set(None);
            }
            InputEvent::PointerDown { x, y, button: PointerButton::Primary } => {
                let Some((row, col)) = hit(x, y) else { return };
                if app.point_press(row, col, e.pointer_modifiers().shift) {
                    e.prevent_default();
                    e.capture_pointer();
                    dragging.set(true);
                    return;
                }
                if app.editing.get() && !app.commit_edit() {
                    e.prevent_default();
                    return;
                }
                pick(&app, row, col, e.pointer_modifiers().shift);
                if row.is_some() && col.is_some() && e.click_count() == 2 {
                    e.prevent_default();
                    app.begin_edit(None);
                    return;
                }
                e.focus();
                e.capture_pointer();
                dragging.set(true);
            }
            InputEvent::PointerMove { x, y } if dragging.get() => {
                if let Some((Some(r), Some(c))) = hit(x, y)
                    && !app.point_drag(r, c)
                {
                    let s = app.selection.get();
                    if s.extent != (r, c) {
                        app.selection.set(Selection { extent: (r, c), ..s });
                    }
                }
            }
            InputEvent::PointerUp { .. } => {
                dragging.set(false);
                e.release_pointer();
            }
            InputEvent::Scroll { delta_x, delta_y, .. } => {
                let zoom = app.zoom.get();
                if e.pointer_modifiers().control {
                    app.set_zoom(zoom * if delta_y < 0. { 1.1 } else { 1. / 1.1 });
                } else if e.pointer_modifiers().shift && delta_x == 0. {
                    app.scroll_by(delta_y / zoom, 0.);
                } else {
                    app.scroll_by(delta_x / zoom, delta_y / zoom);
                }
            }
            InputEvent::KeyDown { key, modifiers, .. } => {
                if ready_key(&app, &key, modifiers) {
                    e.prevent_default();
                    e.stop_propagation();
                }
            }
            InputEvent::Text(text) if !text.chars().any(char::is_control) => {
                app.begin_edit(Some(text));
                e.stop_propagation();
            }
            _ => {}
        }
    };

    let guide_line = guide(resizing.clone());
    let canvas_view = canvas(draw)
        .w_full()
        .h_full()
        .focusable(true)
        .context_menu(menu)
        .reactive_style(move || match resizing.get().map(|found| found.axis).or(hover.get()) {
            Some(axis) => Styles::new().cursor(cursor(axis)),
            None => Styles::new(),
        })
        .on_mount({
            let app = app.clone();
            move |handle| {
                handle.focus();
                app.nodes.borrow_mut().grid = Some(handle)
            }
        })
        .on_event({
            let app = app.clone();
            move |e| {
                if let Some(r) = app.nodes.borrow().grid.as_ref().and_then(|h| h.window_bounds()) {
                    bounds.set(r);
                }
                events(e)
            }
        });

    div().relative().w_full().h_full().overflow_hidden().child(canvas_view).child(reference_marks(app)).children(scrollbars(app)).child(guide_line).child(editor(app)).child(formula_help(app)).child(find_panel(app))
}

fn editor(app: &App) -> View {
    let place = {
        let app = app.clone();
        move || {
            app.revision.get();
            app.scroll.get();
            app.zoom.get();
            app.sheet.get();
            let editing = app.editing.get() && !app.editing_elsewhere();
            let (row, col) = app.selection.get().cell;
            match cell_box(&app, row, col).filter(|_| editing) {
                Some((x, y, w, h)) => {
                    let (room, _) = app.viewport.get();
                    let text = app.input.with(|t| t.lines().map(|line| line.chars().count()).max().unwrap_or(0)) as f32 * 9. * app.zoom.get() + 16.;
                    let w = (w + 1.).max(text.min(room + HEAD_W - x));
                    Styles::new().left(x - 1.).top(y - 1.).w(w).h(h + 1.).visible()
                }
                None => Styles::new().left(-10_000.).top(0.).w(10.).h(10.).invisible(),
            }
        }
    };
    let text_size = {
        let app = app.clone();
        move || Styles::new().text_size(14.67 * app.zoom.get())
    };
    text_area("Cell editor", app.input.clone())
        .absolute()
        .px(3.)
        .bg(rgb(0xFFFFFF))
        .text_color(rgb(0x000000))
        .font_family("Calibri")
        .border(2.)
        .border_color(theme::accent())
        .rounded(0.)
        .reactive_style(move || {
            let mut style = place();
            style.merge(&text_size());
            style
        })
        .on_mount({
            let app = app.clone();
            move |handle| app.nodes.borrow_mut().editor = Some(handle)
        })
        .span_highlighter(highlight)
        .on_caret(caret_follower(app, Field::Cell))
        .on_event(editor_keys(app, Field::Cell))
}
