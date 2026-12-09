use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use betteroffice_xlsx::{
    CalculationOptions, CellInput, CellRef, MutationResult, SheetId, Workbook, XlsxExportOptions, XlsxExportScope,
    XlsxSheetVisibility,
};
use zgx::platform::PlatformService;
use zgx::compose::NodeHandle;
use zgx::reactive::Signal;
use zgx::widgets::Ui;
use zgx_desktop::{FileDialogOptions, FileDialogs, FileFilter, PromptButtons, PromptLevel, PromptOptions, PromptResponse, TaskSpawner, WindowHandle, WindowInfo};

use crate::docx;
use crate::format::Format;
use crate::pptx::deck::{Deck, read_deck};
use crate::pdf;
use crate::recent::{self, Recent};
use crate::update;
use crate::xlsx::clipboard::Copied;
use crate::xlsx::entry::{self, Entry};
use crate::xlsx::find::Find;
use crate::xlsx::panes::{Views, views};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Page {
    Start,
    Loading,
    Viewer(Format),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    pub title: String,
    pub body: String,
    pub locked: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Selection {
    pub cell: (u32, u32),
    pub anchor: (u32, u32),
    pub extent: (u32, u32),
}

impl Selection {
    pub fn at(row: u32, col: u32) -> Self {
        Self::range((row, col), (row, col))
    }

    pub fn range(anchor: (u32, u32), extent: (u32, u32)) -> Self {
        Self { cell: anchor, anchor, extent }
    }

    pub fn rows(&self) -> (u32, u32) {
        (self.anchor.0.min(self.extent.0), self.anchor.0.max(self.extent.0))
    }

    pub fn cols(&self) -> (u32, u32) {
        (self.anchor.1.min(self.extent.1), self.anchor.1.max(self.extent.1))
    }

    pub fn is_single(&self) -> bool {
        self.anchor == self.extent
    }
}

pub struct Doc {
    pub wb: Workbook,
    pub path: PathBuf,
    pub copied: Option<Copied>,
    pub views: Views,
    saved_at: Option<usize>,
}

#[derive(Default)]
pub struct Nodes {
    pub grid: Option<NodeHandle>,
    pub editor: Option<NodeHandle>,
    pub bar: Option<NodeHandle>,
    pub stage: Option<NodeHandle>,
    pub thumbs: Vec<NodeHandle>,
    pub platform: Option<Rc<PlatformService>>,
}

#[derive(Clone)]
pub struct App {
    pub page: Signal<Page>,
    pub loading_name: Signal<String>,
    pub problem: Signal<Option<Problem>>,
    pub notice: Signal<Option<String>>,
    pub recents: Signal<Vec<Recent>>,
    pub doc: Rc<RefCell<Option<Doc>>>,
    pub reader: Rc<RefCell<Option<docx::view::Reader>>>,
    pub revision: Signal<u64>,
    pub file_name: Signal<String>,
    pub dirty: Signal<bool>,
    pub sheet: Signal<u32>,
    pub tabs: Signal<Vec<(u32, String)>>,
    pub selection: Signal<Selection>,
    pub scroll: Signal<(f32, f32)>,
    pub zoom: Signal<f32>,
    pub find: Find,
    pub editing: Signal<bool>,
    pub entry: Entry,
    pub input: Signal<String>,
    pub viewport: Rc<Cell<(f32, f32)>>,
    pub nodes: Rc<RefCell<Nodes>>,
    pub deck: Rc<RefCell<Option<Deck>>>,
    pub slide: Signal<usize>,
    pub slide_count: Signal<usize>,
    pub presenting: Signal<bool>,
    pub show_ended: Signal<bool>,
    pub pdf: pdf::Viewer,
    pub update: Signal<Option<String>>,
    load_generation: Rc<Cell<u64>>,
    back: Rc<Cell<Page>>,
    pub window_info: WindowInfo,
    pub window: WindowHandle,
    dialogs: FileDialogs,
    pub tasks: TaskSpawner,
}

pub fn options() -> CalculationOptions {
    CalculationOptions::default()
}

pub fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

fn unsupported(name: &str, path: &Path) -> Problem {
    let opens = "Offlet opens .xlsx, .docx, .pptx and .pdf files.";
    let body = match Format::older_kind_of(path) {
        Some(format) => format!("{opens} Save it as .{} in the app that made it, then open it here.", format.extension()),
        None => opens.into(),
    };
    Problem { title: format!("{name} isn't a file Offlet can open"), body, locked: false }
}

fn read_workbook(bytes: &[u8], name: &str) -> Result<(Workbook, Views), Problem> {
    let wb = Workbook::open_recalculated(bytes, options()).map_err(|e| open_problem(name, &e))?;
    Ok((wb, views(bytes)))
}

fn open_problem(name: &str, error: &betteroffice_xlsx::Error) -> Problem {
    if let betteroffice_xlsx::Error::Package(_) = error {
        return Problem {
            title: format!("{name} couldn't be opened"),
            body: "It may be password-protected or damaged. Offlet can't open protected files yet; remove the password in the app that set it, then try again.".into(),
            locked: true,
        };
    }
    Problem { title: format!("{name} couldn't be opened"), body: error.to_string(), locked: false }
}

impl App {
    pub fn new(ui: &Ui, window: WindowHandle, window_info: WindowInfo, dialogs: FileDialogs, tasks: TaskSpawner) -> Self {
        Self {
            page: ui.signal(Page::Start),
            loading_name: ui.signal(String::new()),
            problem: ui.signal(None),
            notice: ui.signal(None),
            recents: ui.signal(recent::load()),
            doc: Rc::new(RefCell::new(None)),
            reader: Rc::new(RefCell::new(None)),
            revision: ui.signal(0),
            file_name: ui.signal(String::new()),
            dirty: ui.signal(false),
            sheet: ui.signal(0),
            tabs: ui.signal(Vec::new()),
            selection: ui.signal(Selection::default()),
            scroll: ui.signal((0., 0.)),
            zoom: ui.signal(1.),
            find: Find::new(ui),
            editing: ui.signal(false),
            entry: Entry::new(ui),
            input: ui.signal(String::new()),
            viewport: Rc::new(Cell::new((0., 0.))),
            nodes: Rc::new(RefCell::new(Nodes::default())),
            deck: Rc::new(RefCell::new(None)),
            slide: ui.signal(0),
            slide_count: ui.signal(0),
            presenting: ui.signal(false),
            show_ended: ui.signal(false),
            pdf: pdf::Viewer::new(ui, tasks.clone()),
            update: ui.signal(None),
            load_generation: Rc::new(Cell::new(0)),
            back: Rc::new(Cell::new(Page::Start)),
            window_info,
            window,
            dialogs,
            tasks,
        }
    }

    pub fn sheet_id(&self) -> SheetId {
        SheetId(self.sheet.get())
    }

    pub fn touch(&self) {
        self.revision.set(self.revision.get().wrapping_add(1));
    }

    pub fn show_title(&self) {
        let name = self.file_name.get();
        let title = if name.is_empty() { "Offlet".to_string() } else { format!("{name} - Offlet") };
        self.window.set_title(title);
    }

    pub fn choose_file(&self) {
        let (app, dialogs) = (self.clone(), self.dialogs.clone());
        self.tasks.spawn(async move {
            let options = Format::ALL.into_iter().fold(
                FileDialogOptions::new("Open").filter(FileFilter::new("Office files", Format::ALL.map(Format::extension))),
                |options, format| options.filter(FileFilter::new(format.kind(), [format.extension()])),
            );
            if let Ok(Some(path)) = dialogs.open_file(options).await {
                app.open(path);
            }
        });
    }

    pub fn open(&self, path: PathBuf) {
        if self.dirty.get() {
            self.after_saving_or_discarding(move |app| app.open_unprompted(path));
        } else {
            self.open_unprompted(path);
        }
    }

    fn open_unprompted(&self, path: PathBuf) {
        let name = file_name(&path);
        match Format::of(&path) {
            Some(Format::Xlsx) => self.load(path, read_workbook, App::show),
            Some(Format::Pptx) => self.load(path, read_deck, App::show_deck),
            Some(Format::Pdf) => self.load(path, pdf::read, App::show_pdf),
            Some(Format::Docx) => self.load(path, docx::view::read, docx::view::show),
            None => self.fail(unsupported(&name, &path)),
        }
    }

    fn load<T: Send + 'static>(&self, path: PathBuf, read: fn(&[u8], &str) -> Result<T, Problem>, show: fn(&App, T, PathBuf)) {
        let name = file_name(&path);
        self.problem.set(None);
        self.loading_name.set(name.clone());
        if self.page.get() != Page::Loading {
            self.back.set(self.page.get());
        }
        self.page.set(Page::Loading);
        let generation = self.load_generation.get() + 1;
        self.load_generation.set(generation);

        let (sender, mut receiver) = zgx::task::latest::<Result<T, Problem>>();
        let read_path = path.clone();
        std::thread::spawn(move || {
            let result = match std::fs::read(&read_path) {
                Ok(bytes) => read(&bytes, &name),
                Err(e) => Err(Problem { title: format!("{name} couldn't be read"), body: e.to_string(), locked: false }),
            };
            sender.send(result);
        });
        let app = self.clone();
        self.tasks.spawn(async move {
            let Some(result) = receiver.recv().await else { return };
            if app.load_generation.get() != generation {
                return;
            }
            match result {
                Ok(content) => show(&app, content, path),
                Err(problem) => app.fail(problem),
            }
        });
    }

    fn fail(&self, problem: Problem) {
        if self.page.get() == Page::Loading {
            self.cancel_loading();
        }
        self.problem.set(Some(problem));
    }

    pub fn cancel_loading(&self) {
        self.load_generation.set(self.load_generation.get() + 1);
        self.page.set(self.back.get());
    }

    fn show(&self, (wb, views): (Workbook, Views), path: PathBuf) {
        let active = wb.active_sheet();
        let info = wb.sheet_info_for(active).ok();
        self.tabs.set(info.as_ref().map(|i| visible_sheets(&wb, &i.sheet_names)).unwrap_or_default());
        self.file_name.set(file_name(&path));
        self.recents.set(recent::remember(&path));
        *self.reader.borrow_mut() = None;
        *self.doc.borrow_mut() = Some(Doc { wb, path, copied: None, views, saved_at: Some(0) });
        self.sheet.set(active.0);
        self.reset_scroll();
        self.selection.set(Selection::at(0, 0));
        self.editing.set(false);
        self.dirty.set(false);
        self.notice.set(None);
        self.touch();
        self.load_input();
        self.show_title();
        self.page.set(Page::Viewer(Format::Xlsx));
        self.focus_grid();
    }

    fn show_pdf(&self, opened: pdf::Opened, path: PathBuf) {
        *self.doc.borrow_mut() = None;
        *self.reader.borrow_mut() = None;
        self.dirty.set(false);
        self.file_name.set(file_name(&path));
        self.recents.set(recent::remember(&path));
        self.show_title();
        self.pdf.show(opened);
        self.page.set(Page::Viewer(Format::Pdf));
        self.pdf.focus_pages();
    }

    pub fn copy_pdf_selection(&self) {
        let platform = self.nodes.borrow().platform.clone();
        if let (Some(text), Some(platform)) = (self.pdf.selected_text(), platform) {
            platform.0.set_clipboard_text(text);
        }
    }

    pub fn focus_grid(&self) {
        if let Some(grid) = self.nodes.borrow().grid.clone() {
            grid.focus();
        }
    }

    pub fn load_input(&self) {
        let (row, col) = self.selection.get().cell;
        let text = self.doc.borrow().as_ref().and_then(|d| d.wb.cell(self.sheet_id(), CellRef::new(row, col)).ok()).map_or_else(String::new, |cell| {
            if cell.is_formula && !cell.input.starts_with('=') { format!("={}", cell.input) } else { cell.input }
        });
        self.input.set(text);
    }

    pub fn step_sheet(&self, by: i32) {
        let next = self.tabs.with(|tabs| {
            let at = tabs.iter().position(|(index, _)| *index == self.sheet.get())?;
            let count = tabs.len() as i32;
            Some(tabs[(at as i32 + by).rem_euclid(count) as usize].0)
        });
        if let Some(index) = next {
            self.select_sheet(index);
        }
    }

    pub fn select_sheet(&self, index: u32) {
        let keep = self.takes_references();
        if self.editing.get() && !keep && !self.commit_edit() {
            return;
        }
        self.sheet.set(index);
        self.reset_scroll();
        if keep {
            let (origin, selection) = self.entry.origin.get();
            self.selection.set(if index == origin { selection } else { Selection::at(0, 0) });
            self.touch();
            let caret = self.caret();
            if let Some(bar) = self.nodes.borrow().bar.clone() {
                bar.focus();
                bar.set_selection(caret, caret);
            }
            return;
        }
        self.selection.set(Selection::at(0, 0));
        self.load_input();
        self.touch();
        self.focus_grid();
    }

    pub fn begin_edit(&self, replace_with: Option<String>) {
        let mode = if replace_with.is_some() { entry::Mode::Enter } else { entry::Mode::Edit };
        match replace_with {
            Some(text) => {
                self.input.set(text);
            }
            None => self.load_input(),
        }
        self.start_entry(mode);
        self.entry.field.set(entry::Field::Cell);
        let editor = self.nodes.borrow().editor.clone();
        if let Some(editor) = editor {
            editor.focus();
            let end = self.input.with(|s| s.len());
            editor.set_selection(end, end);
        }
    }

    pub fn cancel_edit(&self) {
        self.editing.set(false);
        self.notice.set(None);
        self.entry.pointer.set(None);
        self.return_to_origin();
        self.load_input();
        self.focus_grid();
    }

    pub fn commit_edit(&self) -> bool {
        let Some(text) = self.checked_entry() else { return false };
        self.entry.pointer.set(None);
        self.return_to_origin();
        let (row, col) = self.selection.get().cell;
        let outcome = self.doc.borrow_mut().as_mut().map(|d| d.wb.edit_cell(SheetId(self.sheet.get()), CellRef::new(row, col), &text, options()));
        self.editing.set(false);
        match outcome {
            Some(Ok(result)) if result.applied => {
                self.track_changes(false);
                self.notice.set(None);
                self.touch();
            }
            Some(Ok(_)) => {}
            Some(Err(e)) => {
                self.notice.set(Some(format!("Couldn't change that cell: {e}")));
            }
            None => {}
        }
        self.load_input();
        self.focus_grid();
        true
    }

    pub fn select(&self, row: u32, col: u32, extend: bool) {
        let mut selection = self.selection.get();
        selection.extent = (row, col);
        if !extend {
            selection.cell = (row, col);
            selection.anchor = (row, col);
        }
        self.selection.set(selection);
        self.load_input();
    }

    pub fn reveal(&self, row: u32, col: u32) {
        let doc = self.doc.borrow();
        let Some(doc) = doc.as_ref() else { return };
        let (Ok(rect), Some(panes)) = (doc.wb.cell_rect(self.sheet_id(), CellRef::new(row, col)), self.panes(doc)) else { return };
        self.scroll.set((panes.cols.revealed(col, rect.x, rect.w), panes.rows.revealed(row, rect.y, rect.h)));
    }

    pub fn scroll_by(&self, dx: f32, dy: f32) {
        let (x, y) = self.scroll.get();
        let (lx, ly) = self.doc.borrow().as_ref().and_then(|doc| self.panes(doc)).map_or((0., 0.), |p| (p.cols.limit, p.rows.limit));
        self.scroll.set(((x + dx).clamp(0., lx.max(x)), (y + dy).clamp(0., ly.max(y))));
    }

    pub fn set_zoom(&self, zoom: f32) {
        self.zoom.set((zoom * 10.).round().clamp(5., 40.) / 10.);
    }

    pub fn undo(&self, redo: bool) {
        let keep = self.sheet_name();
        let result = self.doc.borrow_mut().as_mut().map(|d| if redo { d.wb.redo(options()) } else { d.wb.undo(options()) });
        if let Some(Ok(r)) = result
            && r.applied
        {
            self.track_changes(true);
            self.refresh_tabs(keep);
            self.load_input();
        }
    }

    pub fn clear_selection(&self) {
        let selection = self.selection.get();
        let (r0, r1) = selection.rows();
        let (c0, c1) = selection.cols();
        let edits: Vec<CellInput> = (r0..=r1)
            .flat_map(|row| (c0..=c1).map(move |col| CellInput { cell: CellRef::new(row, col), input: String::new() }))
            .take(100_000)
            .collect();
        self.apply_inputs(&edits);
    }

    fn apply_inputs(&self, edits: &[CellInput]) {
        self.mutate("Couldn't change those cells", |wb, sheet| wb.edit_cells(sheet, edits, options()));
    }

    pub fn mutate(&self, failure: &str, change: impl FnOnce(&mut Workbook, SheetId) -> betteroffice_xlsx::Result<MutationResult>) -> bool {
        let sheet = self.sheet_id();
        let result = self.doc.borrow_mut().as_mut().map(|d| change(&mut d.wb, sheet));
        match result {
            Some(Ok(r)) if r.applied => {
                self.track_changes(false);
                self.notice.set(None);
                self.touch();
                self.load_input();
                true
            }
            Some(Err(e)) => {
                self.notice.set(Some(format!("{failure}: {e}")));
                false
            }
            _ => false,
        }
    }

    fn track_changes(&self, stepped_through_history: bool) {
        let dirty = self.doc.borrow_mut().as_mut().is_some_and(|doc| {
            let depth = doc.wb.history_state().undo_depth;
            if !stepped_through_history && doc.saved_at.is_some_and(|saved| depth <= saved) {
                doc.saved_at = None;
            }
            doc.saved_at != Some(depth)
        });
        self.dirty.set(dirty);
    }

    fn mark_saved(&self) {
        if let Some(doc) = self.doc.borrow_mut().as_mut() {
            doc.saved_at = Some(doc.wb.history_state().undo_depth);
        }
        self.dirty.set(false);
    }

    fn write(&self, path: &Path) -> Result<(), String> {
        let bytes = {
            let doc = self.doc.borrow();
            let doc = doc.as_ref().ok_or("No workbook is open")?;
            doc.wb.save().map_err(|e| e.to_string())?
        };
        let temp = path.with_extension("xlsx.offlet-saving");
        std::fs::write(&temp, &bytes).map_err(|e| e.to_string())?;
        std::fs::rename(&temp, path).map_err(|e| {
            let _ = std::fs::remove_file(&temp);
            e.to_string()
        })
    }

    pub fn save(&self) {
        if self.editing.get() {
            self.commit_edit();
        }
        let Some(path) = self.doc.borrow().as_ref().map(|d| d.path.clone()) else { return };
        match self.write(&path) {
            Ok(()) => {
                self.mark_saved();
                self.notice.set(None);
            }
            Err(e) => {
                self.notice.set(Some(format!("Couldn't save: {e}")));
            }
        }
    }

    pub fn save_as(&self) {
        if self.editing.get() {
            self.commit_edit();
        }
        let Some(current) = self.doc.borrow().as_ref().map(|d| d.path.clone()) else { return };
        let (app, dialogs) = (self.clone(), self.dialogs.clone());
        self.tasks.spawn(async move {
            let mut options = FileDialogOptions::new("Save as").filter(FileFilter::new("Excel workbook", ["xlsx"])).file_name(file_name(&current));
            if let Some(dir) = current.parent() {
                options = options.directory(dir.to_path_buf());
            }
            let Ok(Some(mut path)) = dialogs.save_file(options).await else { return };
            if path.extension().is_none() {
                path.set_extension("xlsx");
            }
            match app.write(&path) {
                Ok(()) => {
                    if let Some(doc) = app.doc.borrow_mut().as_mut() {
                        doc.path = path.clone();
                    }
                    app.file_name.set(file_name(&path));
                    app.recents.set(recent::remember(&path));
                    app.mark_saved();
                    app.notice.set(None);
                    app.show_title();
                }
                Err(e) => {
                    app.notice.set(Some(format!("Couldn't save: {e}")));
                }
            }
        });
    }

    pub fn ask_before_close(&self) -> bool {
        if !self.dirty.get() {
            return true;
        }
        self.after_saving_or_discarding(|app| app.window.close());
        false
    }

    fn after_saving_or_discarding(&self, then: impl FnOnce(&App) + 'static) {
        let (app, dialogs) = (self.clone(), self.dialogs.clone());
        self.tasks.spawn(async move {
            let question = PromptOptions::new("Offlet", format!("Save changes to {}?", app.file_name.get()))
                .buttons(PromptButtons::YesNoCancel)
                .level(PromptLevel::Warning);
            match dialogs.prompt(question).await {
                Ok(PromptResponse::Yes) => {
                    app.save();
                    if !app.dirty.get() {
                        then(&app);
                    }
                }
                Ok(PromptResponse::No) => then(&app),
                _ => {}
            }
        });
    }

    pub fn go_home(&self) {
        if self.dirty.get() {
            self.after_saving_or_discarding(App::close_file);
        } else {
            self.close_file();
        }
    }

    fn close_file(&self) {
        self.load_generation.set(self.load_generation.get() + 1);
        *self.doc.borrow_mut() = None;
        *self.reader.borrow_mut() = None;
        *self.deck.borrow_mut() = None;
        self.editing.set(false);
        self.dirty.set(false);
        self.problem.set(None);
        self.notice.set(None);
        self.file_name.set(String::new());
        self.show_title();
        self.page.set(Page::Start);
    }

    pub fn check_for_update(&self) {
        if !update::ENABLED {
            return;
        }
        let (sender, mut receiver) = zgx::task::latest::<String>();
        std::thread::spawn(move || {
            if let Ok(Some(version)) = update::install_newer() {
                sender.send(version);
            }
        });
        let app = self.clone();
        self.tasks.spawn(async move {
            if let Some(version) = receiver.recv().await {
                app.update.set(Some(version));
            }
        });
    }

    pub fn restart(&self) {
        if self.dirty.get() {
            self.after_saving_or_discarding(App::relaunch);
        } else {
            self.relaunch();
        }
    }

    fn relaunch(&self) {
        let open_file = match self.page.get() {
            Page::Viewer(_) => self.recents.with(|list| list.first().map(|r| r.path.clone())),
            _ => None,
        };
        let launched = std::env::current_exe().and_then(|exe| std::process::Command::new(exe).args(open_file).spawn());
        match launched {
            Ok(_) => self.window.close(),
            Err(e) => {
                self.problem.set(Some(Problem { title: "Offlet couldn't restart".into(), body: e.to_string(), locked: false }));
            }
        }
    }
}

pub fn visible_sheets(wb: &Workbook, names: &[String]) -> Vec<(u32, String)> {
    let options = XlsxExportOptions {
        scope: Some((0..names.len() as u32).map(|sheet| XlsxExportScope { sheet, range: Some("A1".into()) }).collect()),
        include_hidden_sheets: Some(true),
        include_defined_names: Some(false),
        ..Default::default()
    };
    let hidden: Vec<bool> = match wb.export_structured(&options) {
        Ok(Ok(export)) if export.content.sheets.len() == names.len() => export
            .content
            .sheets
            .iter()
            .map(|sheet| matches!(sheet.visibility, XlsxSheetVisibility::Hidden | XlsxSheetVisibility::VeryHidden))
            .collect(),
        _ => vec![false; names.len()],
    };
    (0..names.len() as u32).zip(names.iter().cloned()).filter(|(i, _)| !hidden[*i as usize]).collect()
}
