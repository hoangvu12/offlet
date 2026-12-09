use betteroffice_xlsx::{CellRef, CellValue};
use xlsx_calc::parse_formula;
use zgx::canvas::{Path, Stroke};
use zgx::compose::prelude::*;
use zgx::input::{Key, Modifiers};
use zgx::scene::{Color, Rect};

use super::entry::{Field, Pointer};
use super::formula::{self, Function, call_at, cycle_absolute, insertable, is_formula, reference_at, references, starting_with, typed_name};
use super::geometry::{COLUMN_HEADER_HEIGHT as HEAD_H, ROW_HEADER_WIDTH as HEAD_W, cell_name, column_name};
use super::grid::{LAST_COL, LAST_ROW, cell_box};
use super::keys::Step;
use crate::app::App;
use crate::theme;

const COLORS: [(u8, u8, u8); 8] = [
    (0x1F, 0x6F, 0xD0),
    (0xD1, 0x34, 0x38),
    (0x87, 0x64, 0xB8),
    (0x10, 0x7C, 0x10),
    (0xCA, 0x50, 0x10),
    (0x03, 0x83, 0x87),
    (0xB4, 0x00, 0x9E),
    (0x98, 0x6F, 0x0B),
];
const SHOWN_SUGGESTIONS: usize = 8;
const FORMULA_BAR_INPUT_X: f32 = 157.;

pub fn reference_color(index: usize) -> Color {
    let (r, g, b) = COLORS[index % COLORS.len()];
    Color(r, g, b, 255)
}

fn quoted_sheet(name: &str) -> String {
    let plain = name.starts_with(|c: char| c.is_alphabetic() || c == '_') && name.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.');
    let looks_like_cell = formula::references(&format!("={name}")).len() == 1;
    if plain && !looks_like_cell { name.to_string() } else { format!("'{}'", name.replace('\'', "''")) }
}

fn ordered(a: (u32, u32), b: (u32, u32)) -> ((u32, u32), (u32, u32)) {
    ((a.0.min(b.0), a.1.min(b.1)), (a.0.max(b.0), a.1.max(b.1)))
}

impl App {
    pub fn editing_elsewhere(&self) -> bool {
        self.editing.get() && self.entry.origin.with(|(sheet, _)| *sheet != self.sheet.get())
    }

    pub fn pointer(&self) -> Option<Pointer> {
        self.entry.pointer.get().filter(|p| self.input.with(|text| *text == p.input))
    }

    pub fn can_point(&self, entering: bool) -> bool {
        self.pointer().is_some() || (entering && self.input.with(|text| insertable(text, self.caret())))
    }

    pub fn takes_references(&self) -> bool {
        self.editing.get() && self.can_point(true)
    }

    pub fn return_to_origin(&self) {
        let (sheet, selection) = self.entry.origin.get();
        if sheet != self.sheet.get() {
            self.sheet.set(sheet);
            self.reset_scroll();
            self.touch();
        }
        self.selection.set(selection);
        self.reveal(selection.cell.0, selection.cell.1);
    }

    fn reference_text(&self, sheet: u32, a: (u32, u32), b: (u32, u32)) -> String {
        let ((r0, c0), (r1, c1)) = ordered(a, b);
        let cells = if (r0, r1) == (0, LAST_ROW) {
            format!("{}:{}", column_name(c0), column_name(c1))
        } else if (c0, c1) == (0, LAST_COL) {
            format!("{}:{}", r0 + 1, r1 + 1)
        } else if (r0, c0) == (r1, c1) {
            cell_name(r0, c0)
        } else {
            format!("{}:{}", cell_name(r0, c0), cell_name(r1, c1))
        };
        if sheet == self.entry.origin.get().0 {
            return cells;
        }
        let name = self.tabs.with(|tabs| tabs.iter().find(|t| t.0 == sheet).map(|t| t.1.clone())).unwrap_or_default();
        format!("{}!{cells}", quoted_sheet(&name))
    }

    fn point(&self, anchor: (u32, u32), extent: (u32, u32)) {
        let sheet = self.sheet.get();
        let text = self.reference_text(sheet, anchor, extent);
        let span = self.pointer().map_or_else(
            || {
                let caret = self.caret();
                caret..caret
            },
            |p| p.span,
        );
        if let Some(span) = self.replace_input(span, &text) {
            self.entry.pointer.set(Some(Pointer { span, sheet, anchor, extent, input: self.input.get() }));
            if extent.0 < LAST_ROW && extent.1 < LAST_COL {
                self.reveal(extent.0, extent.1);
            }
        }
    }

    pub fn point_key(&self, key: &Key, m: Modifiers) {
        let Some(step) = Step::of(key) else { return };
        let sheet = self.sheet.get();
        let (anchor, extent) = match self.pointer().filter(|p| p.sheet == sheet) {
            Some(p) => (p.anchor, p.extent),
            None => {
                let at = if self.editing_elsewhere() { self.selection.get().cell } else { self.entry.origin.get().1.cell };
                (at, at)
            }
        };
        let fresh = self.pointer().is_none_or(|p| p.sheet != sheet);
        let travel = |from| if m.control { self.data_edge(from, step) } else { step.moved(from, 1) };
        if m.shift {
            self.point(anchor, travel(extent));
        } else {
            let to = if fresh { travel(anchor) } else { travel(extent) };
            self.point(to, to);
        }
    }

    pub fn point_press(&self, row: Option<u32>, col: Option<u32>, extend: bool) -> bool {
        if !self.takes_references() {
            return false;
        }
        let (anchor, extent) = match (row, col) {
            (Some(r), Some(c)) => ((r, c), (r, c)),
            (None, Some(c)) => ((0, c), (LAST_ROW, c)),
            (Some(r), None) => ((r, 0), (r, LAST_COL)),
            (None, None) => ((0, 0), (LAST_ROW, LAST_COL)),
        };
        let sheet = self.sheet.get();
        match self.pointer().filter(|p| extend && p.sheet == sheet) {
            Some(p) => self.point(p.anchor, extent),
            None => self.point(anchor, extent),
        }
        true
    }

    pub fn point_drag(&self, row: u32, col: u32) -> bool {
        let Some(p) = self.pointer().filter(|p| p.sheet == self.sheet.get()) else { return false };
        let extent = match (p.anchor, p.extent) {
            ((0, _), (LAST_ROW, _)) => (LAST_ROW, col),
            ((_, 0), (_, LAST_COL)) => (row, LAST_COL),
            _ => (row, col),
        };
        if extent != p.extent {
            self.point(p.anchor, extent);
        }
        true
    }

    pub fn toggle_absolute(&self) {
        let text = self.input.get();
        let caret = self.caret();
        let pointer = self.pointer();
        let span = pointer.as_ref().map(|p| p.span.clone()).or_else(|| reference_at(&text, caret));
        let Some(span) = span else { return };
        let Some(reference) = text.get(span.clone()) else { return };
        let cycled = cycle_absolute(reference);
        if let (Some(span), Some(pointer)) = (self.replace_input(span, &cycled), pointer) {
            self.entry.pointer.set(Some(Pointer { span, input: self.input.get(), ..pointer }));
        }
    }

    pub fn suggestions(&self) -> Vec<&'static Function> {
        if !self.editing.get() {
            return Vec::new();
        }
        let caret = self.entry.caret.get();
        self.input.with(|text| {
            if self.entry.dismissed.with(|d| d.as_deref() == Some(text.as_str())) {
                return Vec::new();
            }
            typed_name(text, caret).map(|name| starting_with(&text[name])).unwrap_or_default()
        })
    }

    pub fn accept_suggestion(&self, index: usize) {
        let Some(chosen) = self.suggestions().get(index).map(|f| f.name) else { return };
        let caret = self.caret();
        let Some(name) = self.input.with(|text| typed_name(text, caret)) else { return };
        self.entry.pick.set(0);
        self.replace_input(name, &format!("{chosen}("));
    }

    pub fn autosum(&self) {
        let (row, col) = self.selection.get().cell;
        let numbers = {
            let doc = self.doc.borrow();
            let Some(cells) = doc.as_ref().and_then(|d| d.wb.sheet(self.sheet_id()).ok()) else { return };
            let number = |r: u32, c: u32| matches!(cells.cell(CellRef::new(r, c)).map(|c| &c.value), Some(CellValue::Number { .. }));
            let run = |mut at: (u32, u32), step: Step| {
                let mut first = None;
                while number(at.0, at.1) {
                    first = Some(at);
                    if step.moved(at, 1) == at {
                        break;
                    }
                    at = step.moved(at, 1);
                }
                first
            };
            match (row.checked_sub(1).and_then(|r| run((r, col), Step::Up).map(|top| (top, (r, col)))), col.checked_sub(1)) {
                (Some(found), _) => Some(found),
                (None, Some(c)) => run((row, c), Step::Left).map(|left| (left, (row, c))),
                (None, None) => None,
            }
        };
        self.begin_edit(Some("=SUM()".into()));
        self.put_caret(5);
        if let Some((from, to)) = numbers {
            self.point(from, to);
        }
    }

    pub fn checked_entry(&self) -> Option<String> {
        let text = self.input.get();
        if !is_formula(&text) {
            return Some(text);
        }
        let Some(source) = text.strip_prefix('=') else {
            let formula = text.trim().parse::<f64>().is_err() && parse_formula(&text).is_ok() && (!references(&text).is_empty() || text.contains('('));
            return Some(if formula { format!("={text}") } else { text });
        };
        let problem = match parse_formula(source) {
            Ok(_) => return Some(text),
            Err(problem) => problem,
        };
        let open = source.matches('(').count().saturating_sub(source.matches(')').count());
        let closed = format!("{source}{}", ")".repeat(open));
        if open > 0 && parse_formula(&closed).is_ok() {
            return Some(format!("={closed}"));
        }
        self.notice.set(Some(format!("There's a problem with this formula: {}. Fix it, or press Esc to cancel.", problem.message)));
        if let Some(handle) = self.field(self.entry.field.get()) {
            handle.focus();
        }
        self.put_caret((problem.pos + 1).min(text.len()));
        None
    }
}

fn range_box(app: &App, start: (u32, u32), end: (u32, u32)) -> Option<Rect> {
    let (x0, y0, _, _) = cell_box(app, start.0, start.1)?;
    let (x1, y1, w1, h1) = cell_box(app, end.0, end.1)?;
    Some(Rect::new(x0, y0, x1 + w1 - x0, y1 + h1 - y0))
}

pub fn reference_marks(app: &App) -> View {
    let app = app.clone();
    canvas(move |(w, h)| {
        let mut canvas = Canvas::new();
        app.revision.get();
        app.scroll.get();
        app.zoom.get();
        let sheet = app.sheet.get();
        let pointer = app.pointer();
        if !app.editing.get() {
            return canvas;
        }
        let shown = app.tabs.with(|tabs| tabs.iter().find(|t| t.0 == sheet).map(|t| t.1.clone())).unwrap_or_default();
        let origin = app.entry.origin.get().0;
        let text = app.input.get();
        canvas.clip(Path::rectangle(Rect::new(HEAD_W, HEAD_H, (w - HEAD_W).max(0.), (h - HEAD_H).max(0.))), zgx::canvas::FillRule::Winding);
        for reference in references(&text) {
            let here = match &reference.sheet {
                Some(name) => name.trim_matches('\'').eq_ignore_ascii_case(&shown),
                None => origin == sheet,
            };
            let Some(area) = here.then(|| range_box(&app, reference.start, reference.end)).flatten() else { continue };
            let Color(r, g, b, _) = reference_color(reference.color);
            let marching = pointer.as_ref().is_some_and(|p| p.span == reference.span);
            canvas.fill(Path::rectangle(area), Color(r, g, b, 28));
            let stroke = Stroke { width: 2., dash: if marching { vec![5., 3.] } else { Vec::new() }, ..Default::default() };
            canvas.stroke(Path::rectangle(Rect::new(area.x + 1., area.y + 1., area.width - 2., area.height - 2.)), Color(r, g, b, 255), stroke);
        }
        canvas.restore();
        canvas
    })
    .absolute()
    .left(0.)
    .top(0.)
    .w_full()
    .h_full()
    .pointer_events(false)
}

fn below_editor(app: &App) -> Styles {
    app.revision.get();
    app.scroll.get();
    app.zoom.get();
    app.sheet.get();
    let (row, col) = app.selection.get().cell;
    let at = match app.entry.field.get() {
        Field::Bar => Some((FORMULA_BAR_INPUT_X, 2.)),
        Field::Cell => cell_box(app, row, col).filter(|_| !app.editing_elsewhere()).map(|(x, y, _, h)| (x - 1., y + h + 2.)),
    };
    match at.filter(|_| app.editing.get()) {
        Some((x, y)) => Styles::new().left(x).top(y).visible(),
        None => Styles::new().left(-10_000.).top(0.).invisible(),
    }
}

fn panel() -> View {
    column().absolute().rounded(4.).bg(theme::paper()).border(1.).border_color(theme::hairline()).py(4.)
}

fn suggestion_list(app: &App) -> View {
    let (place, list) = (app.clone(), app.clone());
    let shown = move || {
        let names: Vec<&'static str> = list.suggestions().iter().map(|f| f.name).collect();
        let pick = list.entry.pick.get().min(names.len().saturating_sub(1));
        (!names.is_empty()).then_some((names, pick))
    };
    let app = app.clone();
    div().child_when(shown, move |(names, pick), _| {
        let first = (pick + 1).saturating_sub(SHOWN_SUGGESTIONS);
        let rows = names.iter().enumerate().skip(first).take(SHOWN_SUGGESTIONS).map(|(index, name)| {
            let app = app.clone();
            let row = row().px(8.).py(3.).child(text(*name).text_size(12.).text_color(theme::ink())).cursor(Cursor::Pointer).on_click(move || {
                app.accept_suggestion(index);
                if let Some(handle) = app.field(app.entry.field.get()) {
                    handle.focus();
                }
            });
            if index == pick { row.bg(theme::accent_soft()) } else { row }
        });
        let about = formula::function(names[pick]).map_or("", |f| f.about);
        panel()
            .w(260.)
            .focus_on_press(false)
            .children(rows)
            .child(div().w_full().h(1.).my(4.).bg(theme::hairline()))
            .child(text(about).text_wrap(true).text_size(11.).line_height(15.).text_color(theme::muted()).px(8.).pb(2.))
            .child(text("Tab to insert").text_size(11.).text_color(theme::muted()).px(8.))
    })
    .absolute()
    .reactive_style(move || below_editor(&place))
}

fn argument_hint(app: &App) -> View {
    let (place, hint) = (app.clone(), app.clone());
    let shown = move || {
        if !hint.editing.get() || !hint.suggestions().is_empty() {
            return None;
        }
        let caret = hint.entry.caret.get();
        hint.input.with(|text| call_at(text, caret)).map(|(f, argument)| (f.name, argument))
    };
    div().child_when(shown, |(name, argument), _| {
        let args: Vec<&str> = formula::function(name).map_or("", |f| f.args).split(", ").filter(|a| !a.is_empty()).collect();
        let current = argument.min(args.len().saturating_sub(1));
        let mut line = row().items_center().px(8.).py(2.).child(text(format!("{name}(")).text_size(12.).text_color(theme::ink()));
        for (index, arg) in args.iter().enumerate() {
            if index > 0 {
                line = line.child(text(", ").text_size(12.).text_color(theme::ink()));
            }
            let piece = text(*arg).text_size(12.).text_color(theme::ink());
            line = line.child(if index == current { piece.font_weight(700) } else { piece });
        }
        panel().child(line.child(text(")").text_size(12.).text_color(theme::ink())))
    })
    .absolute()
    .reactive_style(move || below_editor(&place))
}

pub fn formula_help(app: &App) -> View {
    div().absolute().left(0.).top(0.).w(0.).h(0.).child(argument_hint(app)).child(suggestion_list(app))
}
