use betteroffice_xlsx::{CellInput, CellRange, CellRef, StylePatch, TextWrapping, translate_formula};
use zgx::compose::NodeHandle;
use zgx::compose::prelude::*;
use zgx::input::{EventPhase, InputEvent, Key, Modifiers};
use zgx::reactive::Signal;
use zgx::widgets::Ui;

use super::format::bounded;
use super::keys::{Step, ready_key};
use crate::app::{App, options};
use crate::theme;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Enter,
    Edit,
}

#[derive(Clone)]
pub struct Entry {
    pub mode: Signal<Mode>,
    pub end: Signal<bool>,
}

impl Entry {
    pub fn new(ui: &Ui) -> Self {
        Self { mode: ui.signal(Mode::Edit), end: ui.signal(false) }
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
    fn field(&self, field: Field) -> Option<NodeHandle> {
        let nodes = self.nodes.borrow();
        match field {
            Field::Cell => nodes.editor.clone(),
            Field::Bar => nodes.bar.clone(),
        }
    }

    pub fn type_text(&self, field: Field, text: &str) {
        let Some(handle) = self.field(field) else { return };
        let (anchor, focus) = handle.selection().unwrap_or_default();
        let (from, to) = (anchor.min(focus), anchor.max(focus));
        let mut value = self.input.get();
        if to > value.len() || !value.is_char_boundary(from) || !value.is_char_boundary(to) {
            return;
        }
        value.replace_range(from..to, text);
        self.input.set(value);
        handle.set_selection(from + text.len(), from + text.len());
    }

    fn finish(&self, then: impl FnOnce(&App)) {
        let wraps = self.input.with(|text| text.contains('\n'));
        self.commit_edit();
        if wraps {
            self.patch_style(StylePatch { text_wrapping: Some(TextWrapping::Wrap), ..Default::default() });
        }
        then(self);
    }

    fn fill_entry(&self) {
        let text = self.input.get();
        let s = self.selection.get();
        let origin = CellRef::new(s.cell.0, s.cell.1);
        let (r0, r1) = s.rows();
        let (c0, c1) = s.cols();
        let edits: Vec<CellInput> = {
            let doc = self.doc.borrow();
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

    fn entry_key(&self, field: Field, key: &Key, m: Modifiers) -> bool {
        let entering = self.entry.mode.get() == Mode::Enter;
        match key {
            Key::Enter if m.alt => self.type_text(field, "\n"),
            Key::Enter if m.control => self.fill_entry(),
            Key::Enter => self.finish(|app| app.step_within(true, m.shift)),
            Key::Tab if !m.control && !m.alt => self.finish(|app| app.step_within(false, m.shift)),
            Key::Escape => self.cancel_edit(),
            Key::Function(2) => {
                self.entry.mode.set(if entering { Mode::Edit } else { Mode::Enter });
            }
            Key::Character(c) if m.control && c == ":" => self.type_text(field, &self.now_text(true)),
            Key::Character(c) if m.control && c == ";" => self.type_text(field, &self.now_text(m.shift)),
            Key::PageUp | Key::PageDown if entering && !m.control => {
                let key = key.clone();
                self.finish(move |app| {
                    ready_key(app, &key, m);
                })
            }
            _ if entering && !m.alt && Step::of(key).is_some() => {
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
            InputEvent::Focus if field == Field::Bar || !app.editing.get() => {
                app.entry.mode.set(Mode::Edit);
                app.editing.set(true);
                return;
            }
            InputEvent::PointerDown { .. } if app.editing.get() => {
                app.entry.mode.set(Mode::Edit);
                return;
            }
            _ => {}
        }
        if e.phase == EventPhase::Bubble {
            return;
        }
        let InputEvent::KeyDown { key, modifiers, .. } = &e.event else { return };
        if app.entry_key(field, key, *modifiers) {
            e.prevent_default();
            e.stop_propagation();
        }
    }
}

pub fn mode_label(app: &App) -> View {
    let (editing, mode, end) = (app.editing.clone(), app.entry.mode.clone(), app.entry.end.clone());
    text_signal(move || {
        let mode = match (editing.get(), mode.get()) {
            (false, _) => "Ready",
            (true, Mode::Enter) => "Enter",
            (true, Mode::Edit) => "Edit",
        };
        if end.get() { format!("{mode}   End mode") } else { mode.to_string() }
    })
    .text_size(12.)
    .text_color(theme::muted())
    .px(12.)
}
