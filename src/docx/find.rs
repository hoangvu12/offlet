use std::cell::RefCell;
use std::rc::Rc;

use zgx::compose::prelude::*;
use zgx::compose::{Context, NodeHandle};
use zgx::input::{EventContext, EventPhase, InputEvent, Key};
use zgx::reactive::Signal;

use super::engine::find::Query;
use super::pages::{self, Pages, bump, refocus};
use crate::app::App;
use crate::controls::{field, step_button, text_button};
use crate::icons::Icon;
use crate::theme;
use crate::xlsx::find::Mode;

#[derive(Clone)]
pub struct Search {
    mode: Signal<Option<Mode>>,
    text: Signal<String>,
    replacement: Signal<String>,
    match_case: Signal<bool>,
    whole_word: Signal<bool>,
    input: Rc<RefCell<Option<NodeHandle>>>,
}

impl Search {
    pub fn new(cx: &Context) -> Self {
        Self {
            mode: cx.state(None),
            text: cx.state(String::new()),
            replacement: cx.state(String::new()),
            match_case: cx.state(false),
            whole_word: cx.state(false),
            input: Rc::default(),
        }
    }

    pub fn query(&self) -> Query {
        if self.mode.get().is_none() {
            return Query::default();
        }
        Query { text: self.text.get(), match_case: self.match_case.get(), whole_word: self.whole_word.get() }
    }

    pub fn open(&self, mode: Mode) {
        self.mode.set(Some(mode));
        if let Some(input) = self.input.borrow().clone() {
            input.focus();
            input.select_all();
        }
    }
}

type Proxy = Rc<RefCell<Option<NodeHandle>>>;

#[derive(Clone)]
struct Bar {
    app: App,
    pages: Rc<RefCell<Pages>>,
    search: Search,
    moved: Signal<u64>,
    proxy: Proxy,
}

impl Bar {
    fn step(&self, forward: bool) {
        self.pages.borrow_mut().step_match(forward);
        pages::reveal_caret(&self.app, &self.pages.borrow());
        bump(&self.moved);
    }

    fn replace(&self, all: bool) {
        let query = self.search.query();
        self.pages.borrow_mut().replace(query, self.search.replacement.get(), all);
        pages::reveal_caret(&self.app, &self.pages.borrow());
        bump(&self.moved);
    }

    fn close(&self) {
        self.search.mode.set(None);
        refocus(&self.proxy);
    }

    fn keys(&self, field: Option<Mode>) -> impl FnMut(&mut EventContext) + 'static {
        let bar = self.clone();
        move |e| {
            if (e.phase == EventPhase::Bubble) == field.is_some() {
                return;
            }
            let handled = match (&e.event, field) {
                (InputEvent::PointerDown { .. }, None) => true,
                (InputEvent::KeyDown { key: Key::Enter, modifiers, .. }, Some(Mode::Find)) => {
                    bar.step(!modifiers.shift);
                    true
                }
                (InputEvent::KeyDown { key: Key::Enter, .. }, Some(Mode::Replace)) => {
                    bar.replace(false);
                    true
                }
                (InputEvent::KeyDown { key: Key::Escape, .. }, _) => {
                    bar.close();
                    true
                }
                (InputEvent::KeyDown { key: Key::Character(c), modifiers, .. }, _) if modifiers.control && c.eq_ignore_ascii_case("h") => {
                    bar.search.open(Mode::Replace);
                    true
                }
                (InputEvent::KeyDown { key: Key::Character(c), modifiers, .. }, _) if modifiers.control && c.eq_ignore_ascii_case("f") => {
                    bar.search.open(Mode::Find);
                    true
                }
                _ => false,
            };
            if handled {
                e.stop_propagation();
                if !matches!(e.event, InputEvent::PointerDown { .. }) {
                    e.prevent_default();
                }
            }
        }
    }

    fn count(&self) -> View {
        let bar = self.clone();
        text_signal(move || {
            bar.moved.get();
            bar.app.revision.get();
            if bar.search.text.with(String::is_empty) {
                return String::new();
            }
            match bar.pages.borrow().matches() {
                (_, 0) => "No results".to_owned(),
                (Some(at), total) => format!("{} of {total}", at + 1),
                (None, 1) => "1 result".to_owned(),
                (None, total) => format!("{total} results"),
            }
        })
        .text_size(12.)
        .text_color(theme::muted())
    }

    fn view(&self, mode: Mode) -> View {
        let input = self.search.input.clone();
        let query = field("Find", self.search.text.clone()).on_event(self.keys(Some(Mode::Find))).on_mount(move |handle| {
            handle.focus();
            handle.select_all();
            *input.borrow_mut() = Some(handle);
        });
        let (previous, next, close) = (self.clone(), self.clone(), self.clone());
        let find_row = row()
            .w_full()
            .items_center()
            .gap(4.)
            .child(query)
            .child(div().w(72.).child(self.count()))
            .child(step_button("Previous (Shift+Enter)", Icon::ChevronUp, move || previous.step(false)))
            .child(step_button("Next (Enter)", Icon::ChevronDown, move || next.step(true)))
            .child(step_button("Close (Esc)", Icon::Close, move || close.close()));
        let options = row()
            .gap(16.)
            .child(checkbox("Match case", self.search.match_case.clone()))
            .child(checkbox("Whole word", self.search.whole_word.clone()));
        let mut body = column().w(400.).p(8.).gap(8.).child(find_row);
        if mode == Mode::Replace {
            let (one, all) = (self.clone(), self.clone());
            body = body.child(
                row()
                    .w_full()
                    .items_center()
                    .gap(4.)
                    .child(field("Replace with", self.search.replacement.clone()).on_event(self.keys(Some(Mode::Replace))))
                    .child(text_button("Replace", move || one.replace(false)))
                    .child(text_button("Replace all", move || all.replace(true))),
            );
        }
        body.child(options).on_event(self.keys(None)).rounded(6.).bg(theme::chrome()).border(1.).border_color(theme::hairline())
    }
}

pub fn panel(app: &App, pages: &Rc<RefCell<Pages>>, search: &Search, moved: &Signal<u64>, proxy: &Proxy) -> View {
    let bar = Bar { app: app.clone(), pages: pages.clone(), search: search.clone(), moved: moved.clone(), proxy: proxy.clone() };
    let mode = search.mode.clone();
    div().absolute().top(8.).right(24.).child_when(move || mode.get(), move |mode, _| bar.view(mode))
}
