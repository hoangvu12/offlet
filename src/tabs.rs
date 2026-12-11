use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use zgx::reactive::{Runtime, Signal};
use zgx_desktop::{ApplicationEvent, FileDialogs, TaskSpawner, WindowHandle, WindowInfo};

use crate::app::{App, Problem};
use crate::recent::{self, Recent};

pub trait Tab {
    fn id(&self) -> u64;
    fn path(&self) -> Option<PathBuf>;
    fn is_blank(&self) -> bool;
    fn needs_saving(&self) -> bool;
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Placement {
    Switch(u64),
    Reuse(u64),
    New,
}

const LAST_TAB_DIGIT: usize = 9;

pub struct TabList<T> {
    tabs: Vec<T>,
    active: usize,
}

impl<T> Default for TabList<T> {
    fn default() -> Self {
        Self { tabs: Vec::new(), active: 0 }
    }
}

impl<T: Tab> TabList<T> {

    pub fn ids(&self) -> Vec<u64> {
        self.tabs.iter().map(Tab::id).collect()
    }

    pub fn active(&self) -> &T {
        &self.tabs[self.active]
    }

    pub fn get(&self, id: u64) -> Option<&T> {
        self.tabs.iter().find(|tab| tab.id() == id)
    }

    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.tabs.iter()
    }

    pub fn place(&self, path: &Path) -> Placement {
        if let Some(open) = self.tabs.iter().find(|tab| tab.path().is_some_and(|p| same_file(&p, path))) {
            return Placement::Switch(open.id());
        }
        if self.active().is_blank() {
            return Placement::Reuse(self.active().id());
        }
        Placement::New
    }

    pub fn push(&mut self, tab: T) {
        self.tabs.push(tab);
        self.active = self.tabs.len() - 1;
    }

    pub fn activate(&mut self, id: u64) -> bool {
        let Some(at) = self.tabs.iter().position(|tab| tab.id() == id) else { return false };
        let changed = at != self.active;
        self.active = at;
        changed
    }

    pub fn stepped(&self, by: isize) -> u64 {
        let at = (self.active as isize + by).rem_euclid(self.tabs.len() as isize);
        self.tabs[at as usize].id()
    }

    pub fn for_shortcut_digit(&self, digit: usize) -> Option<u64> {
        let at = if digit == LAST_TAB_DIGIT { self.tabs.len() - 1 } else { digit.checked_sub(1)? };
        self.tabs.get(at).map(Tab::id)
    }

    pub fn remove(&mut self, id: u64, blank: impl FnOnce() -> T) -> Option<T> {
        let at = self.tabs.iter().position(|tab| tab.id() == id)?;
        let removed = self.tabs.remove(at);
        if self.tabs.is_empty() {
            self.tabs.push(blank());
        }
        if at < self.active || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        Some(removed)
    }

    pub fn first_unsaved(&self) -> Option<u64> {
        self.tabs.iter().find(|tab| tab.needs_saving()).map(Tab::id)
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    a == b || std::fs::canonicalize(a).is_ok_and(|a| std::fs::canonicalize(b).is_ok_and(|b| a == b))
}

#[derive(Clone)]
pub struct Workspace {
    pub tabs: Signal<TabList<App>>,
    runtime: Runtime,
    next_id: Rc<Cell<u64>>,
    pub recents: Signal<Vec<Recent>>,
    pub update: Signal<Option<String>>,
    pub window: WindowHandle,
    pub window_info: WindowInfo,
    pub dialogs: FileDialogs,
    pub tasks: TaskSpawner,
}

impl Workspace {
    pub fn new(runtime: &Runtime, window: WindowHandle, window_info: WindowInfo, dialogs: FileDialogs, tasks: TaskSpawner) -> Self {
        let workspace = Self {
            tabs: runtime.signal(TabList::default()),
            runtime: runtime.clone(),
            next_id: Rc::new(Cell::new(0)),
            recents: runtime.signal(recent::load()),
            update: runtime.signal(None),
            window,
            window_info,
            dialogs,
            tasks,
        };
        let first = workspace.blank();
        workspace.tabs.mutate(|tabs| {
            tabs.push(first);
            true
        });
        workspace
    }

    fn blank(&self) -> App {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        App::new(self, &self.runtime, id)
    }

    pub fn active(&self) -> App {
        self.tabs.with(|tabs| tabs.active().clone())
    }

    fn tab(&self, id: u64) -> Option<App> {
        self.tabs.with_untracked(|tabs| tabs.get(id).cloned())
    }

    pub fn open(&self, path: PathBuf) {
        match self.tabs.with_untracked(|tabs| tabs.place(&path)) {
            Placement::Switch(id) => self.switch(id),
            Placement::Reuse(id) => {
                if let Some(app) = self.tab(id) {
                    app.open_unprompted(path);
                }
            }
            Placement::New => {
                let app = self.blank();
                self.add(app.clone());
                app.open_unprompted(path);
            }
        }
    }

    pub fn new_tab(&self) {
        self.add(self.blank());
    }

    fn add(&self, app: App) {
        let old = self.active();
        old.leave();
        self.tabs.mutate(|tabs| {
            tabs.push(app);
            true
        });
        self.active().show_title();
    }

    pub fn switch(&self, id: u64) {
        let old = self.active();
        if old.id == id {
            return;
        }
        old.leave();
        self.tabs.mutate(|tabs| tabs.activate(id));
        self.entered();
    }

    fn entered(&self) {
        let app = self.active();
        app.show_title();
        app.enter();
    }

    pub fn step(&self, by: isize) {
        self.switch(self.tabs.with_untracked(|tabs| tabs.stepped(by)));
    }

    pub fn pick(&self, n: usize) {
        if let Some(id) = self.tabs.with_untracked(|tabs| tabs.for_shortcut_digit(n)) {
            self.switch(id);
        }
    }

    pub fn close(&self, id: u64) {
        let Some(app) = self.tab(id) else { return };
        if app.needs_saving() {
            self.switch(id);
            let workspace = self.clone();
            app.after_saving_or_discarding(move |app| workspace.remove(app.id));
        } else {
            self.remove(id);
        }
    }

    fn remove(&self, id: u64) {
        let was_active = self.active().id == id;
        let blank = self.blank();
        let removed = self.tabs.with_untracked(|tabs| tabs.get(id).cloned());
        if let Some(app) = &removed {
            app.cancel_loading();
        }
        self.tabs.mutate(|tabs| tabs.remove(id, || blank).is_some());
        if was_active {
            self.entered();
        }
    }

    pub fn ask_before_close(&self) -> bool {
        if self.tabs.with_untracked(TabList::first_unsaved).is_none() {
            return true;
        }
        self.save_or_discard_each(|workspace| workspace.window.close());
        false
    }

    fn save_or_discard_each(&self, then: impl FnOnce(&Workspace) + 'static) {
        let Some(id) = self.tabs.with_untracked(TabList::first_unsaved) else {
            then(self);
            return;
        };
        let Some(app) = self.tab(id) else { return };
        self.switch(id);
        let workspace = self.clone();
        app.after_saving_or_discarding(move |app| {
            workspace.remove(app.id);
            workspace.save_or_discard_each(then);
        });
    }

    pub fn launched(&self, event: ApplicationEvent) {
        if let ApplicationEvent::OpenUrls(urls) = event {
            for path in urls.iter().filter_map(|url| path_of_url(url)) {
                self.open(path);
            }
        }
        self.window.set_minimized(false);
        self.window.request_focus();
    }

    pub fn restart(&self) {
        let paths: Vec<PathBuf> = self.tabs.with_untracked(|tabs| tabs.iter().filter_map(|app| app.file_path()).collect());
        self.save_or_discard_each(move |workspace| {
            let launched = std::env::current_exe()
                .and_then(|exe| std::process::Command::new(exe).arg("--after").arg(std::process::id().to_string()).args(paths).spawn());
            match launched {
                Ok(_) => workspace.window.close(),
                Err(e) => {
                    workspace.active().problem.set(Some(Problem { title: "Offlet couldn't restart".into(), body: e.to_string(), locked: false }));
                }
            }
        });
    }
}

impl App {
    fn leave(&self) {
        let mut nodes = self.nodes.borrow_mut();
        let Some(pane) = nodes.pane.clone() else { return };
        nodes.focus = pane.focus_snapshot();
        drop(nodes);
        pane.blur();
    }

    fn enter(&self) {
        let nodes = self.nodes.borrow();
        let (Some(pane), focus) = (nodes.pane.clone(), nodes.focus) else { return };
        let shown = pane.clone();
        pane.after_layout(move || {
            if !focus.is_some_and(|focus| shown.restore_focus(&focus)) {
                shown.focus();
            }
        });
    }
}

#[cfg(windows)]
pub fn path_of_url(url: &str) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::UI::Shell::PathCreateFromUrlW;

    let url: Vec<u16> = url.encode_utf16().chain(Some(0)).collect();
    let mut path = vec![0u16; 32 * 1024];
    let mut length = path.len() as u32;
    let result = unsafe { PathCreateFromUrlW(url.as_ptr(), path.as_mut_ptr(), &mut length, 0) };
    (result == 0).then(|| PathBuf::from(std::ffi::OsString::from_wide(&path[..length as usize])))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake {
        id: u64,
        path: Option<PathBuf>,
        dirty: bool,
    }

    impl Tab for Fake {
        fn id(&self) -> u64 {
            self.id
        }
        fn path(&self) -> Option<PathBuf> {
            self.path.clone()
        }
        fn is_blank(&self) -> bool {
            self.path.is_none()
        }
        fn needs_saving(&self) -> bool {
            self.dirty
        }
    }

    fn list(tabs: Vec<Fake>) -> TabList<Fake> {
        let mut list = TabList::default();
        for tab in tabs {
            list.push(tab);
        }
        list
    }

    fn blank(id: u64) -> Fake {
        Fake { id, path: None, dirty: false }
    }

    fn file(id: u64, path: &str) -> Fake {
        Fake { id, path: Some(PathBuf::from(path)), dirty: false }
    }

    #[test]
    fn a_file_opens_in_the_blank_start_tab_then_in_new_tabs() {
        let mut tabs = list(vec![blank(0)]);
        assert_eq!(tabs.place(Path::new("a.xlsx")), Placement::Reuse(0));
        tabs = list(vec![file(0, "a.xlsx")]);
        assert_eq!(tabs.place(Path::new("b.docx")), Placement::New);
    }

    #[test]
    fn opening_a_file_that_is_open_switches_to_its_tab() {
        let mut tabs = list(vec![file(0, "a.xlsx")]);
        tabs.push(file(1, "b.docx"));
        tabs.push(blank(2));
        assert_eq!(tabs.place(Path::new("a.xlsx")), Placement::Switch(0));
    }

    #[test]
    fn the_same_file_by_another_path_is_still_the_open_one() {
        let dir = std::env::temp_dir().join(format!("offlet-tabs-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let file_path = dir.join("a.md");
        std::fs::write(&file_path, "# a").unwrap();
        let mut tabs = list(vec![Fake { id: 0, path: Some(file_path), dirty: false }]);
        tabs.push(blank(1));
        assert_eq!(tabs.place(&dir.join("sub").join("..").join("a.md")), Placement::Switch(0));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn switching_steps_around_and_picks_by_number() {
        let mut tabs = list(vec![file(0, "a")]);
        tabs.push(file(1, "b"));
        tabs.push(file(2, "c"));
        assert_eq!(tabs.active().id, 2);
        assert_eq!(tabs.stepped(1), 0);
        assert_eq!(tabs.stepped(-1), 1);
        assert_eq!(tabs.for_shortcut_digit(1), Some(0));
        assert_eq!(tabs.for_shortcut_digit(9), Some(2));
        assert_eq!(tabs.for_shortcut_digit(5), None);
        assert!(tabs.activate(0));
        assert_eq!(tabs.active().id, 0);
        assert!(!tabs.activate(7));
    }

    #[test]
    fn closing_the_active_tab_shows_its_neighbour() {
        let mut tabs = list(vec![file(0, "a")]);
        tabs.push(file(1, "b"));
        tabs.push(file(2, "c"));
        tabs.activate(1);
        tabs.remove(1, || blank(9));
        assert_eq!(tabs.ids(), vec![0, 2]);
        assert_eq!(tabs.active().id, 2);
        tabs.remove(2, || blank(9));
        assert_eq!(tabs.active().id, 0);
    }

    #[test]
    fn closing_another_tab_keeps_the_active_one() {
        let mut tabs = list(vec![file(0, "a")]);
        tabs.push(file(1, "b"));
        tabs.push(file(2, "c"));
        tabs.push(file(3, "d"));
        tabs.activate(2);
        tabs.remove(0, || blank(9));
        assert_eq!(tabs.active().id, 2);
        tabs.remove(3, || blank(9));
        assert_eq!(tabs.active().id, 2);
    }

    #[test]
    fn closing_the_last_tab_leaves_a_start_page() {
        let mut tabs = list(vec![file(0, "a")]);
        tabs.remove(0, || blank(9));
        assert_eq!(tabs.ids(), vec![9]);
        assert!(tabs.active().is_blank());
    }

    #[test]
    fn closing_the_window_asks_about_each_unsaved_tab_in_order() {
        let mut tabs = list(vec![file(0, "a")]);
        tabs.push(Fake { id: 1, path: Some("b".into()), dirty: true });
        tabs.push(Fake { id: 2, path: Some("c".into()), dirty: true });
        assert_eq!(tabs.first_unsaved(), Some(1));
        tabs.remove(1, || blank(9));
        assert_eq!(tabs.first_unsaved(), Some(2));
        tabs.remove(2, || blank(9));
        assert_eq!(tabs.first_unsaved(), None);
    }

    #[cfg(windows)]
    #[test]
    fn a_launch_url_names_the_file_it_came_from() {
        assert_eq!(path_of_url("file:///C:/My%20Files/q%231.xlsx"), Some(PathBuf::from(r"C:\My Files\q#1.xlsx")));
        assert_eq!(path_of_url("https://example.com/a.xlsx"), None);
    }
}
