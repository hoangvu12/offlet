use betteroffice_xlsx::{
    BorderPreset, CellRange, CellRef, NumberFormatMutation, SelectionDirection, StyleProperty,
};
use zgx::input::{Key, Modifiers};

use super::find::Mode;
use super::format::bounded;
use super::grid::{LAST_COL, LAST_ROW, merge_at};
use super::structure::Axis;
use crate::app::{App, Selection, options};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Up,
    Down,
    Left,
    Right,
}

impl Step {
    pub fn of(key: &Key) -> Option<Step> {
        match key {
            Key::ArrowUp => Some(Step::Up),
            Key::ArrowDown => Some(Step::Down),
            Key::ArrowLeft => Some(Step::Left),
            Key::ArrowRight => Some(Step::Right),
            _ => None,
        }
    }

    pub fn moved(self, (row, col): (u32, u32), by: u32) -> (u32, u32) {
        match self {
            Step::Up => (row.saturating_sub(by), col),
            Step::Down => (row.saturating_add(by).min(LAST_ROW), col),
            Step::Left => (row, col.saturating_sub(by)),
            Step::Right => (row, col.saturating_add(by).min(LAST_COL)),
        }
    }

    fn direction(self) -> SelectionDirection {
        match self {
            Step::Up => SelectionDirection::Up,
            Step::Down => SelectionDirection::Down,
            Step::Left => SelectionDirection::Left,
            Step::Right => SelectionDirection::Right,
        }
    }

    fn sheet_edge(self, (row, col): (u32, u32)) -> (u32, u32) {
        match self {
            Step::Up => (0, col),
            Step::Down => (LAST_ROW, col),
            Step::Left => (row, 0),
            Step::Right => (row, LAST_COL),
        }
    }

    fn vertical(self) -> bool {
        matches!(self, Step::Up | Step::Down)
    }
}

fn range(from: (u32, u32), to: (u32, u32)) -> CellRange {
    CellRange::new(CellRef::new(from.0, from.1), CellRef::new(to.0, to.1))
}

impl App {
    pub fn go(&self, to: (u32, u32), extend: bool) {
        self.select(to.0, to.1, extend);
        self.reveal(to.0, to.1);
    }

    pub fn data_edge(&self, from: (u32, u32), step: Step) -> (u32, u32) {
        let doc = self.doc.borrow();
        let edge = doc
            .as_ref()
            .and_then(|d| d.wb.selection_data(self.sheet_id(), CellRef::new(from.0, from.1), Some(step.direction())).ok())
            .and_then(|data| data.edge);
        edge.map_or_else(|| step.sheet_edge(from), |at| (at.row, at.col))
    }

    pub fn arrow_from(&self, from: (u32, u32), step: Step) -> (u32, u32) {
        let doc = self.doc.borrow();
        let Some(wb) = doc.as_ref().map(|d| &d.wb) else { return step.moved(from, 1) };
        let sheet = self.sheet_id();
        let area = merge_at(wb, sheet, CellRef::new(from.0, from.1));
        let far = match step {
            Step::Up | Step::Left => (area.start.row, area.start.col),
            Step::Down | Step::Right => (area.end.row, area.end.col),
        };
        let edge = if step.vertical() { (far.0, from.1) } else { (from.0, far.1) };
        let next = step.moved(edge, 1);
        let landed = merge_at(wb, sheet, CellRef::new(next.0, next.1)).start;
        (landed.row, landed.col)
    }

    fn arrow(&self, step: Step, jump: bool, extend: bool) {
        let s = self.selection.get();
        let from = if extend { s.extent } else { s.cell };
        let to = match (jump, extend) {
            (true, _) => self.data_edge(from, step),
            (false, true) => step.moved(from, 1),
            (false, false) => self.arrow_from(from, step),
        };
        self.go(to, extend);
    }

    fn page(&self, step: Step, extend: bool) {
        let s = self.selection.get();
        let from = if extend { s.extent } else { s.cell };
        let zoom = self.zoom.get();
        let (vw, vh) = self.viewport.get();
        let room = if step.vertical() { vh } else { vw } / zoom;
        let (to, travelled) = {
            let doc = self.doc.borrow();
            let Some(wb) = doc.as_ref().map(|d| &d.wb) else { return };
            let sheet = self.sheet_id();
            let size = |at: (u32, u32)| {
                wb.cell_rect(sheet, CellRef::new(at.0, at.1)).map_or(0., |r| if step.vertical() { r.h } else { r.w })
            };
            let (mut at, mut travelled) = (from, 0.);
            loop {
                let next = step.moved(at, 1);
                let gap = size(if matches!(step, Step::Up | Step::Left) { next } else { at });
                if next == at || (travelled + gap > room && travelled > 0.) {
                    break;
                }
                travelled += gap;
                at = next;
            }
            (at, travelled)
        };
        let signed = if matches!(step, Step::Up | Step::Left) { -travelled } else { travelled };
        if step.vertical() {
            self.scroll_by(0., signed);
        } else {
            self.scroll_by(signed, 0.);
        }
        self.go(to, extend);
    }

    fn first_unfrozen(&self) -> (u32, u32) {
        let doc = self.doc.borrow();
        let Some(doc) = doc.as_ref() else { return (0, 0) };
        let view = self.sheet_view(doc);
        let info = doc.wb.sheet_info_for(self.sheet_id()).ok();
        let (rows, cols) = info.map_or((0, 0), |i| (i.frozen_rows, i.frozen_cols));
        (if rows > 0 { view.row + rows } else { 0 }, if cols > 0 { view.col + cols } else { 0 })
    }

    fn row_end(&self, from: (u32, u32)) -> (u32, u32) {
        let doc = self.doc.borrow();
        let edge = doc
            .as_ref()
            .and_then(|d| d.wb.selection_data(self.sheet_id(), CellRef::new(from.0, from.1), Some(SelectionDirection::RowEnd)).ok())
            .and_then(|data| data.edge);
        edge.map_or(from, |at| (at.row, at.col))
    }

    fn last_used(&self) -> (u32, u32) {
        let doc = self.doc.borrow();
        let used = doc.as_ref().and_then(|d| d.wb.sheet(self.sheet_id()).ok()).and_then(|s| s.used_range());
        used.map_or((0, 0), |u| (u.end.row, u.end.col))
    }

    pub fn step_within(&self, down: bool, back: bool) {
        let s = self.selection.get();
        if s.is_single() {
            let step = match (down, back) {
                (true, false) => Step::Down,
                (true, true) => Step::Up,
                (false, false) => Step::Right,
                (false, true) => Step::Left,
            };
            self.go(self.arrow_from(s.cell, step), false);
            return;
        }
        let (r0, r1) = s.rows();
        let (c0, c1) = s.cols();
        let (r, c) = s.cell;
        let next = match (down, back) {
            (true, false) if r < r1 => (r + 1, c),
            (true, false) if c < c1 => (r0, c + 1),
            (true, false) => (r0, c0),
            (true, true) if r > r0 => (r - 1, c),
            (true, true) if c > c0 => (r1, c - 1),
            (true, true) => (r1, c1),
            (false, false) if c < c1 => (r, c + 1),
            (false, false) if r < r1 => (r + 1, c0),
            (false, false) => (r0, c0),
            (false, true) if c > c0 => (r, c - 1),
            (false, true) if r > r0 => (r - 1, c1),
            (false, true) => (r1, c1),
        };
        self.selection.set(Selection { cell: next, ..s });
        self.load_input();
        self.reveal(next.0, next.1);
    }

    fn select_all(&self) {
        let s = self.selection.get();
        let region = {
            let doc = self.doc.borrow();
            doc.as_ref()
                .and_then(|d| d.wb.selection_data(self.sheet_id(), CellRef::new(s.cell.0, s.cell.1), None).ok())
                .and_then(|data| data.region)
        };
        let whole = Selection { anchor: (0, 0), extent: (LAST_ROW, LAST_COL), ..s };
        let next = match region.map(|r| Selection { anchor: (r.top, r.left), extent: (r.bottom, r.right), ..s }) {
            Some(region) if (region.rows(), region.cols()) != (s.rows(), s.cols()) => region,
            _ => whole,
        };
        self.selection.set(next);
    }

    fn select_region(&self) {
        let s = self.selection.get();
        let doc = self.doc.borrow();
        let region = doc
            .as_ref()
            .and_then(|d| d.wb.selection_data(self.sheet_id(), CellRef::new(s.cell.0, s.cell.1), None).ok())
            .and_then(|data| data.region);
        drop(doc);
        if let Some(r) = region {
            self.selection.set(Selection { anchor: (r.top, r.left), extent: (r.bottom, r.right), ..s });
        }
    }

    fn whole(&self, axis: Axis) {
        self.selection.mutate(|s| {
            match axis {
                Axis::Rows => {
                    s.anchor.1 = 0;
                    s.extent.1 = LAST_COL;
                }
                Axis::Cols => {
                    s.anchor.0 = 0;
                    s.extent.0 = LAST_ROW;
                }
            }
            true
        });
    }

    pub fn fill(&self, axis: Axis) {
        let s = self.selection.get();
        let (r0, r1) = s.rows();
        let (c0, c1) = s.cols();
        let (source, destination) = match axis {
            Axis::Rows if r0 == r1 && r0 == 0 => return,
            Axis::Cols if c0 == c1 && c0 == 0 => return,
            Axis::Rows if r0 == r1 => (range((r0 - 1, c0), (r0 - 1, c1)), range((r0 - 1, c0), (r1, c1))),
            Axis::Cols if c0 == c1 => (range((r0, c0 - 1), (r1, c0 - 1)), range((r0, c0 - 1), (r1, c1))),
            Axis::Rows => (range((r0, c0), (r0, c1)), range((r0, c0), (r1, c1))),
            Axis::Cols => (range((r0, c0), (r1, c0)), range((r0, c0), (r1, c1))),
        };
        self.mutate("Couldn't fill", |wb, sheet| {
            let source = bounded(wb, sheet, source);
            let destination = bounded(wb, sheet, destination);
            wb.fill_range(sheet, source, destination, options())
        });
    }

    pub fn now_text(&self, time: bool) -> String {
        let serial = zgx::local_time::now_seconds() as f64 / 86_400. + 25_569.;
        let (value, code) = if time { (serial.fract(), "h:mm AM/PM") } else { (serial.floor(), "m/d/yyyy") };
        let date_system = self.doc.borrow().as_ref().map(|d| d.wb.model().date_system).unwrap_or_default();
        xlsx_model::numfmt::format_value(&betteroffice_xlsx::CellValue::Number { value }, code, date_system).text
    }
}

pub fn ready_key(app: &App, key: &Key, m: Modifiers) -> bool {
    let (shift, control, alt) = (m.shift, m.control, m.alt);
    let ending = app.entry.end.get();
    if ending && *key != Key::End {
        app.entry.end.set(false);
    }
    if let Some(step) = Step::of(key) {
        if alt {
            return false;
        }
        app.arrow(step, control || ending, shift);
        return true;
    }
    let s = app.selection.get();
    let from = if shift { s.extent } else { s.cell };
    let character = match key {
        Key::Character(c) => c.to_lowercase(),
        _ => String::new(),
    };
    match (key, character.as_str()) {
        (Key::End, _) if control => app.go(app.last_used(), shift),
        (Key::End, _) => {
            app.entry.end.set(!ending);
        }
        (Key::Home, _) if ending => app.go(app.last_used(), shift),
        (Key::Home, _) if control => app.go(app.first_unfrozen(), shift),
        (Key::Home, _) => app.go((from.0, app.first_unfrozen().1), shift),
        (Key::Enter, _) if ending => app.go(app.row_end(from), shift),
        (Key::PageUp, _) if !control => app.page(if alt { Step::Left } else { Step::Up }, shift),
        (Key::PageDown, _) if !control => app.page(if alt { Step::Right } else { Step::Down }, shift),
        (Key::Tab, _) if !control && !alt => app.step_within(false, shift),
        (Key::Enter, _) if !control && !alt => app.step_within(true, shift),
        (Key::Space, _) if control && shift => app.select_all(),
        (Key::Space, _) if shift => app.whole(Axis::Rows),
        (Key::Space, _) if control => app.whole(Axis::Cols),
        (Key::Function(2), _) => app.begin_edit(None),
        (Key::Function(11), _) if shift => app.add_sheet(),
        (Key::Delete, _) => app.clear_selection(),
        (Key::Backspace, _) if control => app.reveal(s.cell.0, s.cell.1),
        (Key::Backspace, _) => app.begin_edit(Some(String::new())),
        (_, "=") if alt && !control => app.autosum(),
        _ if !control => return false,
        (_, "a") => app.select_all(),
        (_, "*" | "8") if shift => app.select_region(),
        (_, "d") => app.fill(Axis::Rows),
        (_, "r") => app.fill(Axis::Cols),
        (_, ":") => app.begin_edit(Some(app.now_text(true))),
        (_, ";") => app.begin_edit(Some(app.now_text(shift))),
        (_, "~" | "`") if shift => app.set_number_format(NumberFormatMutation::Automatic),
        (_, "$" | "4") if shift => app.set_number_format(NumberFormatMutation::Currency),
        (_, "%" | "5") if shift => app.set_number_format(NumberFormatMutation::Percent),
        (_, "#" | "3") if shift => app.set_number_format(NumberFormatMutation::Date),
        (_, "!" | "1") if shift => app.set_number_format(NumberFormatMutation::Number),
        (_, "&" | "7") if shift => app.set_borders(BorderPreset::Outer),
        (_, "_" | "-") if shift => app.set_borders(BorderPreset::None),
        (_, "b") => app.toggle(StyleProperty::Bold),
        (_, "i") => app.toggle(StyleProperty::Italic),
        (_, "u") => app.toggle_underline(),
        (_, "5") => app.toggle(StyleProperty::Strikethrough),
        (_, "f") => app.open_find(Mode::Find),
        (_, "h") => app.open_find(Mode::Replace),
        (_, "+") if !alt => app.insert(app.whole_axis().unwrap_or(Axis::Rows), false),
        (_, "=") if shift && !alt =>app.insert(app.whole_axis().unwrap_or(Axis::Rows), false),
        (_, "-") if !alt => app.delete(app.whole_axis().unwrap_or(Axis::Rows)),
        _ => return false,
    }
    true
}
