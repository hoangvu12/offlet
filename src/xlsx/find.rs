use std::cell::RefCell;
use std::rc::Rc;

use betteroffice_xlsx::{
    CellPosition, EditOperation, EditRequest, EditStep, Error, FindRequest, MutationResult, RangeAddress, RangeTarget,
    ReplaceWithin, Workbook,
};
use zgx::compose::NodeHandle;
use zgx::compose::prelude::*;
use zgx::input::{EventPhase, InputEvent, Key};
use zgx::reactive::Signal;
use zgx::widgets::Ui;

use super::geometry::COLUMN_HEADER_HEIGHT;
use crate::app::App;
use crate::controls::button;
use crate::icons::{Icon, icon};
use crate::theme;

const LIMIT: u32 = 10_000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Find,
    Replace,
}

type Hit = (u32, u32, u32);
type Scope = (u64, String, bool, bool, bool);

#[derive(Clone)]
pub struct Find {
    pub mode: Signal<Option<Mode>>,
    query: Signal<String>,
    replacement: Signal<String>,
    match_case: Signal<bool>,
    whole_cell: Signal<bool>,
    all_sheets: Signal<bool>,
    hits: Signal<(Vec<Hit>, bool)>,
    status: Signal<Option<(Scope, String)>>,
    input: Rc<RefCell<Option<NodeHandle>>>,
}

impl Find {
    pub fn new(ui: &Ui) -> Self {
        Self {
            mode: ui.signal(None),
            query: ui.signal(String::new()),
            replacement: ui.signal(String::new()),
            match_case: ui.signal(false),
            whole_cell: ui.signal(false),
            all_sheets: ui.signal(false),
            hits: ui.signal((Vec::new(), false)),
            status: ui.signal(None),
            input: Rc::default(),
        }
    }
}

fn whole_sheet(sheet_id: String) -> RangeTarget {
    RangeTarget { sheet_id, range: RangeAddress::A1 { a1: "A1:XFD1048576".into() } }
}

fn one_cell(sheet_id: String, row: u32, col: u32) -> RangeTarget {
    let at = CellPosition { row, col };
    RangeTarget { sheet_id, range: RangeAddress::RowCol { start: at, end: at } }
}

fn replace_in(wb: &mut Workbook, targets: Vec<RangeTarget>, find: &Find) -> betteroffice_xlsx::Result<(MutationResult, u32)> {
    let steps = targets
        .into_iter()
        .map(|target| {
            EditStep::new(EditOperation::ReplaceText {
                target,
                query: find.query.get(),
                replacement: find.replacement.get(),
                entire_cell: find.whole_cell.get(),
                look_in: Default::default(),
                match_case: find.match_case.get(),
                within: ReplaceWithin::Workbook,
            })
        })
        .collect();
    let request = EditRequest {
        expect_version: wb.version(),
        source: Default::default(),
        history: Default::default(),
        calculation: Default::default(),
        steps,
    };
    match wb.apply_edits(&request)? {
        Ok(done) => {
            let replaced = done.receipts.iter().filter_map(|r| r.replace.as_ref()).map(|s| s.replaced).sum();
            Ok((MutationResult { applied: done.applied, ..Default::default() }, replaced))
        }
        Err(refusal) => Err(Error::InvalidOperation(refusal.failure.message)),
    }
}

impl App {
    pub fn open_find(&self, mode: Mode) {
        if self.editing.get() {
            self.commit_edit(None);
        }
        self.find.mode.set(Some(mode));
        if let Some(input) = self.find.input.borrow().clone() {
            input.focus();
            input.select_all();
        }
    }

    fn close_find(&self) {
        self.find.mode.set(None);
        self.focus_grid();
    }

    fn search(&self) {
        let find = &self.find;
        let query = find.query.get();
        let (all, match_case, entire_cell) = (find.all_sheets.get(), find.match_case.get(), find.whole_cell.get());
        let sheet = self.sheet.get() as usize;
        self.revision.get();
        if query.is_empty() {
            find.hits.set((Vec::new(), false));
            return;
        }
        let doc = self.doc.borrow();
        let Some(wb) = doc.as_ref().map(|d| &d.wb) else { return };
        let ids = wb.sheet_ids();
        let request = FindRequest {
            text: query,
            sheet_ids: (!all).then(|| ids.get(sheet).cloned().into_iter().collect()),
            range: None,
            look_in: None,
            entire_cell,
            match_case,
            limit: Some(LIMIT),
        };
        let found = match wb.find_text(&request) {
            Ok(Ok(found)) => found,
            _ => {
                find.hits.set((Vec::new(), false));
                return;
            }
        };
        let hits = found
            .matches
            .iter()
            .filter_map(|m| Some((ids.iter().position(|id| *id == m.cell.sheet_id)? as u32, m.cell.row, m.cell.col)))
            .collect();
        find.hits.set((hits, found.truncated));
    }

    fn search_scope(&self) -> Scope {
        let find = &self.find;
        (self.revision.get(), find.query.get(), find.all_sheets.get(), find.match_case.get(), find.whole_cell.get())
    }

    fn here(&self) -> Hit {
        let (row, col) = self.selection.get().cell;
        (self.sheet.get(), row, col)
    }

    fn step_match(&self, forward: bool) {
        let here = self.here();
        let next = self.find.hits.with_untracked(|(hits, _)| {
            let found = if forward { hits.iter().find(|h| **h > here) } else { hits.iter().rev().find(|h| **h < here) };
            found.or(if forward { hits.first() } else { hits.last() }).copied()
        });
        if let Some(hit) = next {
            self.go_to(hit);
        }
    }

    fn go_to(&self, (sheet, row, col): Hit) {
        if sheet != self.sheet.get() {
            self.select_sheet(sheet);
        }
        self.select(row, col, false);
        self.reveal(row, col);
        if let Some(input) = self.find.input.borrow().clone() {
            input.focus();
        }
    }

    fn replace_one(&self) {
        let here = self.here();
        if !self.find.hits.with_untracked(|(hits, _)| hits.contains(&here)) {
            self.step_match(true);
            return;
        }
        let find = self.find.clone();
        self.mutate("Couldn't replace", |wb, _| {
            let id = wb.sheet_ids().get(here.0 as usize).cloned().unwrap_or_default();
            replace_in(wb, vec![one_cell(id, here.1, here.2)], &find).map(|(result, _)| result)
        });
        self.search();
        self.step_match(true);
    }

    fn replace_all(&self) {
        let find = self.find.clone();
        let sheet = self.sheet.get() as usize;
        let mut count = 0;
        self.mutate("Couldn't replace", |wb, _| {
            let ids = wb.sheet_ids();
            let targets = match find.all_sheets.get() {
                true => ids.into_iter().map(whole_sheet).collect(),
                false => ids.into_iter().nth(sheet).map(whole_sheet).into_iter().collect(),
            };
            replace_in(wb, targets, &find).map(|(result, replaced)| {
                count = replaced;
                result
            })
        });
        self.search();
        self.find.status.set(Some((self.search_scope(), format!("Replaced {count}"))));
    }
}

fn find_keys(app: &App, field: Option<Mode>) -> impl FnMut(&mut zgx::input::EventContext) + 'static {
    let app = app.clone();
    move |e| {
        if (e.phase == EventPhase::Bubble) == field.is_some() {
            return;
        }
        let InputEvent::KeyDown { key, modifiers, .. } = &e.event else { return };
        let handled = match (key, field) {
            (Key::Enter, Some(Mode::Find)) => {
                app.step_match(!modifiers.shift);
                true
            }
            (Key::Enter, Some(Mode::Replace)) => {
                app.replace_one();
                true
            }
            (Key::Escape, _) => {
                app.close_find();
                true
            }
            (Key::Character(c), _) if modifiers.control && c.eq_ignore_ascii_case("f") => {
                app.open_find(Mode::Find);
                true
            }
            (Key::Character(c), _) if modifiers.control && c.eq_ignore_ascii_case("h") => {
                app.open_find(Mode::Replace);
                true
            }
            _ => false,
        };
        if handled {
            e.prevent_default();
            e.stop_propagation();
        }
    }
}

fn field(label: &str, value: Signal<String>) -> View {
    text_input(label, value)
        .placeholder(label)
        .grow()
        .min_w(0.)
        .h(28.)
        .px(8.)
        .rounded(4.)
        .bg(theme::paper())
        .text_size(13.)
        .text_color(theme::ink())
        .border(1.)
        .border_color(theme::hairline())
}

fn step_button(label: &str, glyph: Icon, act: impl Fn() + 'static) -> View {
    button()
        .child(row().items_center().justify_center().w_full().h_full().text_color(theme::ink()).child(icon(glyph, 16.)))
        .w(28.)
        .h(28.)
        .p(0.)
        .rounded(4.)
        .bg(rgba(0))
        .border(0.)
        .hover(|s| s.bg(theme::hover()))
        .active(|s| s.bg(theme::press()))
        .on_click(act)
        .tooltip(label)
}

fn text_button(label: &str, act: impl Fn() + 'static) -> View {
    button()
        .child(text(label).text_size(13.).text_color(theme::ink()))
        .h(28.)
        .px(10.)
        .rounded(4.)
        .bg(theme::paper())
        .border(1.)
        .border_color(theme::hairline())
        .hover(|s| s.bg(theme::hover()))
        .active(|s| s.bg(theme::press()))
        .on_click(act)
}

fn count_label(app: &App) -> View {
    let (find, app) = (app.find.clone(), app.clone());
    text_signal(move || {
        if let Some((scope, status)) = find.status.get()
            && scope == app.search_scope()
        {
            return status;
        }
        let here = app.here();
        find.hits.with(|(hits, truncated)| {
            let total = if *truncated { format!("{}+", hits.len()) } else { hits.len().to_string() };
            match (hits.len(), hits.iter().position(|h| *h == here)) {
                (0, _) if find.query.with(|q| q.is_empty()) => String::new(),
                (0, _) => "No results".into(),
                (_, Some(at)) => format!("{} of {total}", at + 1),
                (1, None) => "1 result".into(),
                (_, None) => format!("{total} results"),
            }
        })
    })
    .text_size(12.)
    .text_color(theme::muted())
}

fn panel(app: &App, mode: Mode) -> View {
    let find = app.find.clone();
    let query = field("Find", find.query.clone()).on_event(find_keys(app, Some(Mode::Find))).on_mount({
        let input = find.input.clone();
        move |handle| {
            handle.focus();
            handle.select_all();
            *input.borrow_mut() = Some(handle);
        }
    });
    let (prev, next, close) = (app.clone(), app.clone(), app.clone());
    let find_row = row()
        .w_full()
        .items_center()
        .gap(4.)
        .child(query)
        .child(div().w(72.).child(count_label(app)))
        .child(step_button("Previous (Shift+Enter)", Icon::ChevronUp, move || prev.step_match(false)))
        .child(step_button("Next (Enter)", Icon::ChevronDown, move || next.step_match(true)))
        .child(step_button("Close (Esc)", Icon::Close, move || close.close_find()));
    let options = row()
        .gap(16.)
        .child(checkbox("Match case", find.match_case.clone()))
        .child(checkbox("Whole cell", find.whole_cell.clone()))
        .child(checkbox("All sheets", find.all_sheets.clone()));
    let mut body = column().w(400.).p(8.).gap(8.).child(find_row);
    if mode == Mode::Replace {
        let (one, all) = (app.clone(), app.clone());
        body = body.child(
            row()
                .w_full()
                .items_center()
                .gap(4.)
                .child(field("Replace with", find.replacement.clone()).on_event(find_keys(app, Some(Mode::Replace))))
                .child(text_button("Replace", move || one.replace_one()))
                .child(text_button("Replace all", move || all.replace_all())),
        );
    }
    body.child(options).on_event(find_keys(app, None)).rounded(6.).bg(theme::chrome()).border(1.).border_color(theme::hairline())
}

pub fn find_panel(app: &App) -> View {
    let app = app.clone();
    component(move |cx| {
        let effect = {
            let app = app.clone();
            cx.runtime().effect(move || {
                if app.find.mode.get().is_some() {
                    app.search();
                }
            })
        };
        cx.retain(effect);
        let mode = app.find.mode.clone();
        div().absolute().top(COLUMN_HEADER_HEIGHT + 8.).right(24.).child_when(move || mode.get(), move |mode, _| panel(&app, mode))
    })
}
