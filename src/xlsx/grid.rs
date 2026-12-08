use std::cell::{Cell, RefCell};
use std::rc::Rc;

use betteroffice_xlsx::{CellRange, CellRef, GridMeta, SheetId, StyleProperty, Viewport, Workbook};
use zgx::canvas::{CanvasText, Path, Stroke, TextAnchor, TextBaseline};
use zgx::compose::prelude::*;
use zgx::cursor::Cursor;
use zgx::reactive::Signal;
use zgx::input::{EventPhase, InputEvent, Key, PointerButton};
use zgx::scene::Rect;
use zgx::text_layout::{FontFamily, FontStyle};
use zgx::theme::Themes;

use super::geometry::{COLUMN_HEADER_HEIGHT as HEAD_H, ROW_HEADER_WIDTH as HEAD_W, column_name, columns, rows, track_at};
use super::find::{Mode, find_panel};
use super::paint::paint;
use super::menus::grid_menu;
use super::resize::{Edge, edge_at};
use super::structure::Axis;
use crate::app::{App, Selection};
use crate::theme::{self, Palette, color};

pub const LAST_ROW: u32 = 1_048_575;
pub const LAST_COL: u32 = 16_383;

fn merge_at(wb: &Workbook, sheet: SheetId, at: CellRef) -> CellRange {
    let alone = CellRange::new(at, at);
    wb.merged_ranges(sheet, alone).ok().and_then(|m| m.into_iter().next()).unwrap_or(alone)
}

pub fn cell_box(app: &App, row: u32, col: u32) -> Option<(f32, f32, f32, f32)> {
    let doc = app.doc.borrow();
    let wb = &doc.as_ref()?.wb;
    let sheet = app.sheet_id();
    let area = merge_at(wb, sheet, CellRef::new(row, col));
    let (first, last) = (wb.cell_rect(sheet, area.start).ok()?, wb.cell_rect(sheet, area.end).ok()?);
    let info = wb.sheet_info_for(sheet).ok()?;
    let (sx, sy) = app.scroll.get();
    let zoom = app.zoom.get();
    let x = if area.start.col < info.frozen_cols { first.x } else { first.x - sx };
    let y = if area.start.row < info.frozen_rows { first.y } else { first.y - sy };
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

fn headers(canvas: &mut Canvas, grid: &GridMeta, size: (f32, f32), p: &Palette, rows_on: (u32, u32), cols_on: (u32, u32)) {
    let (w, h) = size;
    canvas.fill(Path::rectangle(Rect::new(HEAD_W, 0., w - HEAD_W, HEAD_H)), color(p.header_cell));
    canvas.fill(Path::rectangle(Rect::new(0., HEAD_H, HEAD_W, h - HEAD_H)), color(p.header_cell));
    let frozen_x = HEAD_W + grid.divider_x.unwrap_or(0.);
    for t in columns(grid) {
        let x = HEAD_W + t.start;
        let left = if t.index < grid.frozen_cols.unwrap_or(0) { x.max(HEAD_W) } else { x.max(frozen_x) };
        let right = (x + t.size).min(w);
        if right <= left {
            continue;
        }
        let on = t.index >= cols_on.0 && t.index <= cols_on.1;
        if on {
            canvas.fill(Path::rectangle(Rect::new(left, 0., right - left, HEAD_H)), color(p.header_cell_active));
        }
        if right - left > 14. {
            let fg = color(if on { p.accent } else { p.muted });
            canvas.text(ui_text(column_name(t.index), (left + right) / 2., 4., 12., fg, on, TextAnchor::Center));
        }
        hairline(canvas, (x + t.size - 0.5, 0.), (x + t.size - 0.5, HEAD_H), color(p.hairline));
    }
    let frozen_y = HEAD_H + grid.divider_y.unwrap_or(0.);
    for t in rows(grid) {
        let y = HEAD_H + t.start;
        let top = if t.index < grid.frozen_rows.unwrap_or(0) { y.max(HEAD_H) } else { y.max(frozen_y) };
        let bottom = (y + t.size).min(h);
        if bottom <= top {
            continue;
        }
        let on = t.index >= rows_on.0 && t.index <= rows_on.1;
        if on {
            canvas.fill(Path::rectangle(Rect::new(0., top, HEAD_W, bottom - top)), color(p.header_cell_active));
        }
        if bottom - top > 10. {
            let fg = color(if on { p.accent } else { p.muted });
            canvas.text(ui_text((t.index + 1).to_string(), HEAD_W / 2., (top + bottom - 16.) / 2., 12., fg, on, TextAnchor::Center));
        }
        hairline(canvas, (0., y + t.size - 0.5), (HEAD_W, y + t.size - 0.5), color(p.hairline));
    }
    canvas.fill(Path::rectangle(Rect::new(0., 0., HEAD_W, HEAD_H)), color(p.header_cell));
    hairline(canvas, (0., HEAD_H - 0.5), (w, HEAD_H - 0.5), color(p.hairline));
    hairline(canvas, (HEAD_W - 0.5, 0.), (HEAD_W - 0.5, h), color(p.hairline));
}

fn cut(r: (f32, f32, f32, f32), w: f32, h: f32) -> Option<Rect> {
    let (x0, y0) = (r.0.max(HEAD_W), r.1.max(HEAD_H));
    let (x1, y1) = ((r.0 + r.2).min(w), (r.1 + r.3).min(h));
    (x1 > x0 && y1 > y0).then(|| Rect::new(x0, y0, x1 - x0, y1 - y0))
}

fn selection(canvas: &mut Canvas, app: &App, size: (f32, f32), p: &Palette) {
    let (w, h) = size;
    let s = app.selection.get();
    let (r0, r1) = s.rows();
    let (c0, c1) = s.cols();
    let accent = color(p.accent);
    if !s.is_single()
        && let (Some(a), Some(b)) = (cell_box(app, r0, c0), cell_box(app, r1.min(r0 + 2000), c1.min(c0 + 500)))
    {
        let range = (a.0, a.1, b.0 + b.2 - a.0, b.1 + b.3 - a.1);
        if let Some(r) = cut(range, w, h) {
            let zgx::scene::Color(cr, cg, cb, _) = accent;
            canvas.fill(Path::rectangle(r), zgx::scene::Color(cr, cg, cb, 31));
            canvas.stroke(Path::rectangle(r), accent, Stroke { width: 1., ..Default::default() });
        }
    }
    if app.editing.get() {
        return;
    }
    if let Some(cell) = cell_box(app, s.cell.0, s.cell.1)
        && let Some(r) = cut((cell.0 - 1., cell.1 - 1., cell.2 + 1., cell.3 + 1.), w, h)
    {
        canvas.stroke(Path::rectangle(r), accent, Stroke { width: 2., ..Default::default() });
    }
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
                if !extend {
                    s.cell = (0, c);
                }
                s.extent = (LAST_ROW, c);
                true
            });
        }
        (Some(r), None) => {
            app.select(r, 0, extend);
            app.selection.mutate(|s| {
                if !extend {
                    s.cell = (r, 0);
                }
                s.extent = (r, LAST_COL);
                true
            });
        }
        (None, None) => {
            app.selection.set(Selection { cell: (0, 0), extent: (LAST_ROW, LAST_COL) });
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

fn guide(canvas: &mut Canvas, edge: Edge, size: (f32, f32), p: &Palette) {
    let (from, to) = match edge.axis {
        Axis::Cols => ((edge.end - 0.5, 0.), (edge.end - 0.5, size.1)),
        Axis::Rows => ((0., edge.end - 0.5), (size.0, edge.end - 0.5)),
    };
    hairline(canvas, from, to, color(p.accent));
}

fn cursor(axis: Axis) -> Cursor {
    match axis {
        Axis::Cols => Cursor::ColResize,
        Axis::Rows => Cursor::RowResize,
    }
}

pub fn grid(app: &App, themes: Rc<Themes>) -> View {
    let app = app.clone();
    component(move |cx| sheet_grid(&app, themes.clone(), cx.state(None), cx.state(None)))
}

fn sheet_grid(app: &App, themes: Rc<Themes>, hover: Signal<Option<Axis>>, resizing: Signal<Option<Edge>>) -> View {
    let shown: Rc<RefCell<Option<GridMeta>>> = Rc::default();
    let bounds: Rc<Cell<Rect>> = Rc::new(Cell::new(Rect::new(0., 0., 0., 0.)));
    let dragging = Rc::new(Cell::new(false));
    let grab: Rc<Cell<Option<(Edge, f32)>>> = Rc::default();

    let draw = {
        let (app, shown, resizing) = (app.clone(), shown.clone(), resizing.clone());
        move |(w, h): (f32, f32)| {
            app.revision.get();
            let sheet = app.sheet.get();
            let (sx, sy) = app.scroll.get();
            let zoom = app.zoom.get();
            app.selection.get();
            app.editing.get();
            let palette = theme::current(&themes);
            app.viewport.set((w - HEAD_W, h - HEAD_H));

            let mut canvas = Canvas::new();
            canvas.fill(Path::rectangle(Rect::new(0., 0., w, h)), rgb(0xFFFFFF));
            let doc = app.doc.borrow();
            let Some(doc) = doc.as_ref() else { return canvas };
            let viewport = Viewport { x: sx, y: sy, width: (w - HEAD_W) / zoom, height: (h - HEAD_H) / zoom };
            let Ok(mut list) = doc.wb.display_list_for(SheetId(sheet), &viewport) else { return canvas };
            if zoom != 1. {
                list = xlsx_render::scaled(list, zoom);
            }
            paint(&mut canvas, &list.commands, HEAD_W, HEAD_H);
            selection(&mut canvas, &app, (w, h), &palette);
            let s = app.selection.get();
            headers(&mut canvas, &list.grid, (w, h), &palette, s.rows(), s.cols());
            if let Some(edge) = resizing.get() {
                guide(&mut canvas, edge, (w, h), &palette);
            }
            *shown.borrow_mut() = Some(list.grid);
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
                app.commit_edit(None);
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
                    app.commit_edit(None);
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
                if app.editing.get() {
                    app.commit_edit(None);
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
                if let Some((Some(r), Some(c))) = hit(x, y) {
                    let s = app.selection.get();
                    if s.extent != (r, c) {
                        app.selection.set(Selection { cell: s.cell, extent: (r, c) });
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
                let shift = modifiers.shift;
                let page = (app.viewport.get().1 / (20. * app.zoom.get())).max(1.) as i32;
                let handled = match key {
                    Key::ArrowUp => { app.move_by(-1, 0, shift); true }
                    Key::ArrowDown => { app.move_by(1, 0, shift); true }
                    Key::ArrowLeft => { app.move_by(0, -1, shift); true }
                    Key::ArrowRight => { app.move_by(0, 1, shift); true }
                    Key::PageUp if !modifiers.control => { app.move_by(-page, 0, shift); true }
                    Key::PageDown if !modifiers.control => { app.move_by(page, 0, shift); true }
                    Key::Tab => { app.move_by(0, if shift { -1 } else { 1 }, false); true }
                    Key::Enter => { app.move_by(if shift { -1 } else { 1 }, 0, false); true }
                    Key::Home => {
                        let s = app.selection.get();
                        let (row, _) = if shift { s.extent } else { s.cell };
                        let row = if modifiers.control { 0 } else { row };
                        app.select(row, 0, shift);
                        app.reveal(row, 0);
                        true
                    }
                    Key::Character(ref c) if modifiers.control => match c.to_lowercase().as_str() {
                        "b" => { app.toggle(StyleProperty::Bold); true }
                        "i" => { app.toggle(StyleProperty::Italic); true }
                        "u" => { app.toggle_underline(); true }
                        "5" => { app.toggle(StyleProperty::Strikethrough); true }
                        "f" => { app.open_find(Mode::Find); true }
                        "h" => { app.open_find(Mode::Replace); true }
                        "+" => { app.insert(app.whole_axis().unwrap_or(Axis::Rows), false); true }
                        "=" if shift => { app.insert(app.whole_axis().unwrap_or(Axis::Rows), false); true }
                        "-" => { app.delete(app.whole_axis().unwrap_or(Axis::Rows)); true }
                        _ => false,
                    },
                    Key::Function(2) => { app.begin_edit(None); true }
                    Key::Delete | Key::Backspace => {
                        if key == Key::Backspace && app.selection.get().is_single() {
                            app.begin_edit(Some(String::new()));
                        } else {
                            app.clear_selection();
                        }
                        true
                    }
                    _ => false,
                };
                if handled {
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
            move |handle| app.nodes.borrow_mut().grid = Some(handle)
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

    div().relative().w_full().h_full().overflow_hidden().child(canvas_view).child(editor(app)).child(find_panel(app))
}

pub fn editor_keys(app: &App) -> impl FnMut(&mut zgx::input::EventContext) + 'static {
    let app = app.clone();
    move |e| {
        if let InputEvent::Focus = e.event {
            if !app.editing.get() {
                app.editing.set(true);
            }
            return;
        }
        if e.phase == EventPhase::Bubble {
            return;
        }
        let InputEvent::KeyDown { key, modifiers, .. } = &e.event else { return };
        let action = match key {
            Key::Enter => Some(Some((if modifiers.shift { -1 } else { 1 }, 0))),
            Key::Tab => Some(Some((0, if modifiers.shift { -1 } else { 1 }))),
            Key::Escape => Some(None),
            _ => None,
        };
        if let Some(step) = action {
            e.prevent_default();
            e.stop_propagation();
            match step {
                Some(step) => app.commit_edit(Some(step)),
                None => app.cancel_edit(),
            }
        }
    }
}

fn editor(app: &App) -> View {
    let place = {
        let app = app.clone();
        move || {
            app.revision.get();
            app.scroll.get();
            app.zoom.get();
            let editing = app.editing.get();
            let (row, col) = app.selection.get().cell;
            match cell_box(&app, row, col).filter(|_| editing) {
                Some((x, y, w, h)) => Styles::new().left(x - 1.).top(y - 1.).w(w + 1.).h(h + 1.).visible(),
                None => Styles::new().left(-10_000.).top(0.).w(10.).h(10.).invisible(),
            }
        }
    };
    let text_size = {
        let app = app.clone();
        move || Styles::new().text_size(14.67 * app.zoom.get())
    };
    text_input("Cell editor", app.input.clone())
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
        .on_event(editor_keys(app))
}
