use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use betteroffice_xlsx::{Op, SheetId, Workbook};
use zgx::compose::NodeHandle;
use zgx::compose::prelude::*;
use zgx::input::{EventPhase, InputEvent, Key, PointerButton};
use zgx::reactive::Signal;

use crate::app::{App, options, visible_sheets};
use crate::controls::{button, menu_item};
use crate::icons::Icon;
use crate::theme;
use crate::ui::icon_button;

const DRAG_START: f32 = 4.;

fn sheet_names(wb: &Workbook) -> Vec<String> {
    (0..wb.sheet_count() as u32).filter_map(|i| wb.sheet(SheetId(i)).ok().map(|s| s.name.clone())).collect()
}

fn unused_name(wb: &Workbook) -> String {
    (wb.sheet_count() + 1..).map(|n| format!("Sheet{n}")).find(|name| wb.sheet_id(name).is_none()).unwrap_or_default()
}

impl App {
    pub fn sheet_name(&self) -> Option<String> {
        let doc = self.doc.borrow();
        doc.as_ref().and_then(|d| d.wb.sheet(self.sheet_id()).ok().map(|s| s.name.clone()))
    }

    pub fn refresh_tabs(&self, keep: Option<String>) {
        let (tabs, target) = {
            let doc = self.doc.borrow();
            let Some(wb) = doc.as_ref().map(|d| &d.wb) else { return };
            let tabs = visible_sheets(wb, &sheet_names(wb));
            let kept = keep.and_then(|name| wb.sheet_id(&name)).map(|s| s.0).filter(|i| tabs.iter().any(|t| t.0 == *i));
            let current = self.sheet.get();
            let nearest = tabs.iter().map(|t| t.0).min_by_key(|i| i.abs_diff(current));
            (tabs, kept.map_or(nearest.map(|i| (i, true)), |i| Some((i, i != current))))
        };
        self.tabs.set(tabs);
        match target {
            Some((index, true)) => self.select_sheet(index),
            _ => self.touch(),
        }
    }

    pub fn add_sheet(&self) {
        let index = self.sheet.get() as usize + 1;
        let Some(name) = self.doc.borrow().as_ref().map(|d| unused_name(&d.wb)) else { return };
        let op = Op::AddSheet { index, name: name.clone() };
        if self.mutate("Couldn't add a sheet", |wb, _| wb.apply_ops(vec![op], options())) {
            self.refresh_tabs(Some(name));
        }
    }

    pub fn delete_sheet(&self, index: u32) {
        let tabs = self.tabs.get();
        if tabs.len() <= 1 {
            self.notice.set(Some("Couldn't delete: a workbook needs one visible sheet".into()));
            return;
        }
        let at = tabs.iter().position(|t| t.0 == index).unwrap_or(0);
        let neighbour = tabs.get(at + 1).or_else(|| at.checked_sub(1).and_then(|i| tabs.get(i))).map(|t| t.1.clone());
        let shown = index == self.sheet.get();
        let keep = if shown { neighbour } else { self.sheet_name() };
        if self.mutate("Couldn't delete the sheet", |wb, _| wb.apply_ops(vec![Op::RemoveSheet { index: index as usize }], options())) {
            self.refresh_tabs(keep);
            if shown {
                self.select_sheet(self.sheet.get());
            }
        }
    }

    pub fn rename_sheet(&self, index: u32, name: &str) {
        let name = name.trim().to_string();
        let unchanged = self.tabs.with(|tabs| tabs.iter().any(|t| t.0 == index && t.1 == name));
        if name.is_empty() || unchanged {
            return;
        }
        let keep = if index == self.sheet.get() { Some(name.clone()) } else { self.sheet_name() };
        let old = self.tabs.with(|tabs| tabs.iter().find(|t| t.0 == index).map(|t| t.1.clone()));
        let op = Op::RenameSheet { sheet: SheetId(index), name: name.clone() };
        if self.mutate("Couldn't rename the sheet", |wb, _| wb.apply_ops(vec![op], options())) {
            if let Some(doc) = self.doc.borrow_mut().as_mut()
                && let Some(view) = old.and_then(|old| doc.views.get(&old).copied())
            {
                doc.views.insert(name, view);
            }
            self.refresh_tabs(keep);
        }
    }

    fn move_sheet(&self, from: u32, slot: usize) {
        let tabs = self.tabs.get();
        let Some(at) = tabs.iter().position(|t| t.0 == from) else { return };
        let to = match slot {
            s if s > at + 1 => tabs[s - 1].0,
            s if s < at => tabs[s].0,
            _ => return,
        };
        let keep = self.sheet_name();
        if self.mutate("Couldn't move the sheet", |wb, _| wb.apply_ops(vec![Op::MoveSheet { from: from as usize, to: to as usize }], options())) {
            self.refresh_tabs(keep);
        }
    }
}

#[derive(Clone)]
struct Strip {
    tabs: Rc<RefCell<HashMap<u32, NodeHandle>>>,
    view: Rc<RefCell<Option<NodeHandle>>>,
    offset: Signal<f32>,
    slot: Signal<Option<usize>>,
    renaming: Signal<Option<u32>>,
    draft: Signal<String>,
}

impl Strip {
    fn bounds(&self, index: u32) -> Option<zgx::scene::Rect> {
        self.tabs.borrow().get(&index).and_then(NodeHandle::window_bounds)
    }

    fn slot_at(&self, app: &App, x: f32) -> usize {
        let tabs = app.tabs.get();
        tabs.iter().position(|t| self.bounds(t.0).is_some_and(|b| x < b.x + b.width / 2.)).unwrap_or(tabs.len())
    }

    fn reveal(&self, index: u32) {
        let (Some(view), Some(tab)) = (self.view.borrow().as_ref().and_then(NodeHandle::window_bounds), self.bounds(index)) else { return };
        let now = self.offset.with_untracked(|o| *o);
        let shift = if tab.x < view.x { tab.x - view.x } else { (tab.x + tab.width - (view.x + view.width)).max(0.) };
        if shift != 0. {
            self.offset.set((now + shift).max(0.));
        }
    }

    fn start_rename(&self, index: u32, name: &str) {
        self.draft.set(name.to_string());
        self.renaming.set(Some(index));
    }

    fn finish_rename(&self, app: &App, index: u32, keep: bool) {
        if self.renaming.with_untracked(|r| *r != Some(index)) {
            return;
        }
        self.renaming.set(None);
        if keep {
            app.rename_sheet(index, &self.draft.with_untracked(String::clone));
        }
        app.focus_grid();
    }
}

fn rename_input(app: &App, strip: &Strip, index: u32) -> View {
    let (app, strip) = (app.clone(), strip.clone());
    text_input("Sheet name", strip.draft.clone())
        .w(120.)
        .h(24.)
        .px(6.)
        .text_size(13.)
        .rounded(4.)
        .bg(theme::paper())
        .text_color(theme::ink())
        .border(1.)
        .border_color(theme::accent())
        .on_mount(|handle| {
            handle.focus();
            handle.select_all();
        })
        .on_event(move |e| match &e.event {
            InputEvent::Blur => strip.finish_rename(&app, index, true),
            InputEvent::KeyDown { key: Key::Enter | Key::Escape, .. } | InputEvent::KeyUp { key: Key::Enter | Key::Escape, .. }
                if e.phase != EventPhase::Bubble =>
            {
                e.prevent_default();
                e.stop_propagation();
                match e.event {
                    InputEvent::KeyUp { key: Key::Enter, .. } => strip.finish_rename(&app, index, true),
                    InputEvent::KeyUp { .. } => strip.finish_rename(&app, index, false),
                    _ => {}
                }
            }
            _ => {}
        })
}

fn drop_mark(app: &App, strip: &Strip, index: u32, after: bool) -> View {
    let (app, slot) = (app.clone(), strip.slot.clone());
    let mark = div().absolute().top(6.).bottom(8.).w(2.).rounded(1.).bg(theme::accent());
    let mark = if after { mark.right(0.) } else { mark.left(0.) };
    mark.reactive_style(move || {
        let shown = app.tabs.with(|tabs| {
            let at = tabs.iter().position(|t| t.0 == index);
            let want = if after { Some(tabs.len()).filter(|_| at == Some(tabs.len() - 1)) } else { at };
            want.is_some() && slot.get() == want
        });
        if shown { Styles::new().visible() } else { Styles::new().invisible() }
    })
}

fn sheet_tab(app: &App, strip: &Strip, index: u32, name: String) -> View {
    let active = {
        let sheet = app.sheet.clone();
        move || sheet.get() == index
    };
    let (weight, bar, fill) = (active.clone(), active.clone(), active);
    let editing = {
        let renaming = strip.renaming.clone();
        move || renaming.get() == Some(index)
    };
    let label = {
        let (editing, name) = (editing.clone(), name.clone());
        move || (!editing()).then(|| name.clone())
    };
    let input = {
        let (app, strip) = (app.clone(), strip.clone());
        move |_: (), _: &mut _| rename_input(&app, &strip, index)
    };
    let press: Rc<Cell<Option<f32>>> = Rc::default();
    let events = {
        let (app, strip, name) = (app.clone(), strip.clone(), name.clone());
        move |e: &mut zgx::input::EventContext| match e.event.clone() {
            InputEvent::PointerDown { x, button: PointerButton::Primary, .. } if strip.renaming.get() != Some(index) => {
                if e.click_count() == 2 {
                    e.prevent_default();
                    strip.start_rename(index, &name);
                    return;
                }
                if app.sheet.get() != index {
                    app.select_sheet(index);
                }
                press.set(Some(x));
                e.capture_pointer();
            }
            InputEvent::PointerMove { x, .. } if let Some(start) = press.get() => {
                if strip.slot.get().is_some() || (x - start).abs() > DRAG_START {
                    let slot = strip.slot_at(&app, x);
                    if strip.slot.get() != Some(slot) {
                        strip.slot.set(Some(slot));
                    }
                }
            }
            InputEvent::PointerUp { .. } if press.take().is_some() => {
                e.release_pointer();
                if let Some(slot) = strip.slot.get() {
                    strip.slot.set(None);
                    app.move_sheet(index, slot);
                }
            }
            _ => {}
        }
    };
    let menu = {
        let (app, strip, name) = (app.clone(), strip.clone(), name.clone());
        move |_: &zgx::compose::ContextMenuEvent| {
            if app.sheet.get() != index {
                app.select_sheet(index);
            }
            let (add, rename, delete) = (app.clone(), (strip.clone(), name.clone()), app.clone());
            vec![
                menu_item("Insert sheet").on_click(move || add.add_sheet()),
                menu_item("Rename").on_click(move || rename.0.start_rename(index, &rename.1)),
                menu_item("Delete").on_click(move || delete.delete_sheet(index)),
            ]
        }
    };
    let handles = strip.tabs.clone();
    button()
        .child(
            column()
                .relative()
                .h_full()
                .child(
                    row()
                        .grow()
                        .items_center()
                        .px(14.)
                        .child_when(label, move |name, _| {
                            let weight = weight.clone();
                            text(name).text_size(13.).reactive_style(move || {
                                if weight() {
                                    Styles::new().font_weight(600).text_color(theme::ink())
                                } else {
                                    Styles::new().font_weight(400).text_color(theme::muted())
                                }
                            })
                        })
                        .child_when(move || editing().then_some(()), input),
                )
                .child(div().w_full().h(2.).reactive_style(move || if bar() { Styles::new().bg(theme::accent()) } else { Styles::new().bg(rgba(0)) }))
                .child(drop_mark(app, strip, index, false))
                .child(drop_mark(app, strip, index, true)),
        )
        .h_full()
        .p(0.)
        .rounded(0.)
        .border(0.)
        .reactive_style(move || if fill() { Styles::new().bg(theme::paper()) } else { Styles::new().bg(rgba(0)) })
        .hover(|s| s.bg(theme::hover()))
        .context_menu(menu)
        .on_mount(move |handle| {
            handles.borrow_mut().insert(index, handle);
        })
        .on_event(events)
}

pub fn sheet_tabs(app: &App) -> View {
    let app = app.clone();
    component(move |cx| {
        let strip = Strip {
            tabs: Rc::default(),
            view: Rc::default(),
            offset: cx.state(0_f32),
            slot: cx.state(None),
            renaming: cx.state(None),
            draft: cx.state(String::new()),
        };
        let effect = {
            let (app, strip) = (app.clone(), strip.clone());
            cx.runtime().effect(move || strip.reveal(app.sheet.get()))
        };
        cx.retain(effect);
        let tabs = {
            let (tabs, app, strip) = (app.tabs.clone(), app.clone(), strip.clone());
            keyed(move || tabs.get(), move |(index, name), _| sheet_tab(&app, &strip, index, name))
        };
        let (wheel, view, add) = (strip.offset.clone(), strip.view.clone(), app.clone());
        let add = div().pl(4.).child(icon_button("Add sheet", Icon::Plus, 28., move || add.add_sheet()));
        scroll_x(strip.offset.clone())
            .h_full()
            .grow()
            .min_w(0.)
            .child(row().h_full().items_center().child(tabs.flex_row().h_full()).child(add))
            .on_mount(move |handle| *view.borrow_mut() = Some(handle))
            .on_event(move |e| {
                if let InputEvent::Scroll { delta_x, delta_y, .. } = e.event
                    && delta_x == 0.
                {
                    wheel.set((wheel.get() + delta_y).max(0.));
                }
            })
    })
}
