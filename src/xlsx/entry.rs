use std::ops::Range;

use betteroffice_xlsx::{CellInput, CellRange, CellRef, StylePatch, TextWrapping, translate_formula};
use zgx::compose::NodeHandle;
use zgx::compose::prelude::*;
use zgx::input::{EventPhase, InputEvent, Key, Modifiers};
use zgx::reactive::Signal;
use zgx::reactive::Runtime;

use super::format::bounded;
use super::formula;
use super::keys::{Step, ready_key};
use crate::app::{App, Selection, options};
use crate::theme;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Enter,
    Edit,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pointer {
    pub span: Range<usize>,
    pub sheet: u32,
    pub anchor: (u32, u32),
    pub extent: (u32, u32),
    pub input: String,
}

#[derive(Clone)]
pub struct Entry {
    pub mode: Signal<Mode>,
    pub end: Signal<bool>,
    pub origin: Signal<(u32, Selection)>,
    pub pointer: Signal<Option<Pointer>>,
    pub field: Signal<Field>,
    pub caret: Signal<usize>,
    pub pick: Signal<usize>,
    pub dismissed: Signal<Option<String>>,
}

impl Entry {
    pub fn new(runtime: &Runtime) -> Self {
        Self {
            mode: runtime.signal(Mode::Edit),
            end: runtime.signal(false),
            origin: runtime.signal((0, Selection::default())),
            pointer: runtime.signal(None),
            field: runtime.signal(Field::Cell),
            caret: runtime.signal(0),
            pick: runtime.signal(0),
            dismissed: runtime.signal(None),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Field {
    Cell,
    Bar,
}

fn shifted(text: &str, origin: CellRef, at: CellRef) -> String {
    match text.strip_prefix('=') {
        Some(formula) if origin != at => translate_formula(formula, origin, at).map_or_else(|_| text.to_string(), |moved| format!("={moved}")),
        _ => text.to_string(),
    }
}

impl App {
    pub fn field(&self, field: Field) -> Option<NodeHandle> {
        let nodes = self.nodes.borrow();
        match field {
            Field::Cell => nodes.editor.clone(),
            Field::Bar => nodes.bar.clone(),
        }
    }

    pub fn start_entry(&self, mode: Mode) {
        self.entry.mode.set(mode);
        self.entry.origin.set((self.sheet.get(), self.selection.get()));
        self.entry.pointer.set(None);
        self.entry.dismissed.set(None);
        self.editing.set(true);
    }

    pub fn caret(&self) -> usize {
        self.field(self.entry.field.get()).and_then(|h| h.selection()).map_or_else(|| self.input.with(String::len), |(_, focus)| focus)
    }

    pub fn put_caret(&self, at: usize) {
        if let Some(handle) = self.field(self.entry.field.get()) {
            handle.set_selection(at, at);
        }
        self.entry.caret.set(at);
    }

    pub fn replace_input(&self, span: Range<usize>, with: &str) -> Option<Range<usize>> {
        let mut value = self.input.get();
        if span.end > value.len() || !value.is_char_boundary(span.start) || !value.is_char_boundary(span.end) {
            return None;
        }
        value.replace_range(span.clone(), with);
        self.input.set(value);
        let placed = span.start..span.start + with.len();
        self.put_caret(placed.end);
        Some(placed)
    }

    fn type_text(&self, text: &str) {
        let handle = self.field(self.entry.field.get());
        let (anchor, focus) = handle.and_then(|h| h.selection()).unwrap_or_default();
        self.entry.pointer.set(None);
        self.replace_input(anchor.min(focus)..anchor.max(focus), text);
    }

    fn finish(&self, then: impl FnOnce(&App)) {
        let wraps = self.input.with(|text| text.contains('\n'));
        if !self.commit_edit() {
            return;
        }
        if wraps {
            self.patch_style(StylePatch { text_wrapping: Some(TextWrapping::Wrap), ..Default::default() });
        }
        then(self);
    }

    fn fill_entry(&self) {
        let Some(text) = self.checked_entry() else { return };
        self.return_to_origin();
        let s = self.selection.get();
        let origin = CellRef::new(s.cell.0, s.cell.1);
        let (r0, r1) = s.rows();
        let (c0, c1) = s.cols();
        let edits: Vec<CellInput> = {
            let doc = self.workbook();
            let Some(wb) = doc.as_ref().map(|d| &d.wb) else { return };
            let area = bounded(wb, self.sheet_id(), CellRange::new(CellRef::new(r0, c0), CellRef::new(r1, c1)));
            (area.start.row..=area.end.row)
                .flat_map(|row| (area.start.col..=area.end.col).map(move |col| CellRef::new(row, col)))
                .take(100_000)
                .map(|at| CellInput { cell: at, input: shifted(&text, origin, at) })
                .collect()
        };
        self.editing.set(false);
        self.mutate("Couldn't change those cells", |wb, sheet| wb.edit_cells(sheet, &edits, options()));
        self.focus_grid();
    }

    fn suggestion_key(&self, key: &Key, m: Modifiers) -> bool {
        let count = self.suggestions().len();
        if count == 0 || m.control || m.alt {
            return false;
        }
        let pick = self.entry.pick.get().min(count - 1);
        match key {
            Key::ArrowDown => self.entry.pick.set((pick + 1) % count),
            Key::ArrowUp => self.entry.pick.set((pick + count - 1) % count),
            Key::Tab => {
                self.accept_suggestion(pick);
                return true;
            }
            Key::Escape => self.entry.dismissed.set(Some(self.input.get())),
            _ => return false,
        };
        true
    }

    fn entry_key(&self, key: &Key, m: Modifiers) -> bool {
        if self.suggestion_key(key, m) {
            return true;
        }
        let entering = self.entry.mode.get() == Mode::Enter;
        let arrow = Step::of(key).filter(|_| !m.alt);
        if arrow.is_none() && !matches!(key, Key::Function(4)) {
            self.entry.pointer.set(None);
        }
        match key {
            Key::Enter if m.alt => self.type_text("\n"),
            Key::Enter if m.control => self.fill_entry(),
            Key::Enter => self.finish(|app| app.step_within(true, m.shift)),
            Key::Tab if !m.control && !m.alt => self.finish(|app| app.step_within(false, m.shift)),
            Key::Escape => self.cancel_edit(),
            Key::Function(2) => {
                self.entry.mode.set(if entering { Mode::Edit } else { Mode::Enter });
            }
            Key::Function(4) => self.toggle_absolute(),
            Key::Character(c) if m.control && c == ":" => self.type_text(&self.now_text(true)),
            Key::Character(c) if m.control && c == ";" => self.type_text(&self.now_text(m.shift)),
            Key::PageUp | Key::PageDown if entering && !m.control => {
                let key = key.clone();
                self.finish(move |app| {
                    ready_key(app, &key, m);
                })
            }
            _ if arrow.is_some() && self.can_point(entering) => self.point_key(key, m),
            _ if entering && arrow.is_some() => {
                let key = key.clone();
                self.finish(move |app| {
                    ready_key(app, &key, m);
                })
            }
            _ => return false,
        }
        true
    }
}

pub fn editor_keys(app: &App, field: Field) -> impl FnMut(&mut zgx::input::EventContext) + 'static {
    let app = app.clone();
    move |e| {
        match &e.event {
            InputEvent::Focus => {
                app.entry.field.set(field);
                if !app.editing.get() {
                    app.start_entry(Mode::Edit);
                } else if field == Field::Bar {
                    app.entry.mode.set(Mode::Edit);
                }
                return;
            }
            InputEvent::PointerDown { .. } if app.editing.get() => {
                app.entry.mode.set(Mode::Edit);
                app.entry.pointer.set(None);
                return;
            }
            _ => {}
        }
        if e.phase == EventPhase::Bubble {
            return;
        }
        let InputEvent::KeyDown { key, modifiers, .. } = &e.event else { return };
        if app.entry_key(key, *modifiers) {
            e.prevent_default();
            e.stop_propagation();
        }
    }
}

pub fn caret_follower(app: &App, field: Field) -> impl FnMut(zgx::widgets::Caret) + 'static {
    let app = app.clone();
    move |caret| {
        if app.entry.field.get() == field {
            app.entry.caret.set(caret.focus);
        }
    }
}

pub fn highlight(line: &str, _: u32) -> (zgx::widgets::LineSpans, u32) {
    let spans = formula::references(line).into_iter().map(|r| (r.span, zgx::widgets::SpanStyle::from(super::point::reference_color(r.color)))).collect();
    (spans, 0)
}

pub fn mode_label(app: &App) -> View {
    let app = app.clone();
    text_signal(move || {
        let mode = match (app.editing.get(), app.entry.mode.get(), app.pointer().is_some()) {
            (false, _, _) => "Ready",
            (true, _, true) => "Point",
            (true, Mode::Enter, _) => "Enter",
            (true, Mode::Edit, _) => "Edit",
        };
        if app.entry.end.get() { format!("{mode}   End mode") } else { mode.to_string() }
    })
    .text_size(12.)
    .text_color(theme::muted())
    .px(12.)
}
