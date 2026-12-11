use std::cell::{Cell, Ref, RefCell, RefMut};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use betteroffice_xlsx::{
    CalculationOptions, CellInput, CellRef, MutationResult, SheetId, Workbook, XlsxExportOptions, XlsxExportScope,
    XlsxSheetVisibility,
};
use zgx::platform::PlatformService;
use zgx::compose::NodeHandle;
use zgx::reactive::{Runtime, Signal};
use zgx::task::LatestReceiver;
use zgx::widgets::FocusSnapshot;
use zgx_desktop::{FileDialogOptions, FileDialogs, FileFilter, PromptButtons, PromptLevel, PromptOptions, PromptResponse, TaskSpawner, WindowHandle, WindowInfo};

use crate::docx;
use crate::format::Format;
use crate::markdown;
use crate::pptx::deck::{Deck, read_deck};
use crate::pdf;
use crate::recent::{self, Recent};
use crate::tabs::{Tab, Workspace};
use crate::update;
use crate::xlsx::clipboard::Copied;
use crate::xlsx::csv::{self, CsvFile};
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
    pub wb: Arc<Workbook>,
    pub copied: Option<Copied>,
    pub views: Views,
    pub csv: Option<CsvFile>,
}

impl Doc {
    pub fn wb_mut_after_save(&mut self) -> &mut Workbook {
        while Arc::strong_count(&self.wb) > 1 {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        Arc::get_mut(&mut self.wb).expect("no save holds the workbook")
    }
}

pub enum Document {
    Workbook(Box<Doc>),
    Word(docx::view::Reader),
    WordPages(Rc<RefCell<docx::pages::Pages>>),
    Deck(Deck),
    Pdf,
    Markdown(Rc<RefCell<markdown::view::Markdown>>),
}

impl Document {
    fn format(&self) -> Format {
        match self {
            Document::Workbook(doc) if doc.csv.is_some() => Format::Csv,
            Document::Workbook(_) => Format::Xlsx,
            Document::Word(_) | Document::WordPages(_) => Format::Docx,
            Document::Deck(_) => Format::Pptx,
            Document::Pdf => Format::Pdf,
            Document::Markdown(_) => Format::Markdown,
        }
    }

    fn undo_depth(&self) -> usize {
        match self {
            Document::Workbook(doc) => doc.wb.history_state().undo_depth,
            Document::Markdown(md) => md.borrow().state(),
            Document::WordPages(pages) => pages.borrow().depth(),
            Document::Word(_) | Document::Deck(_) | Document::Pdf => 0,
        }
    }

    fn save(&self, path: PathBuf) -> Result<Writing, String> {
        let depth = self.undo_depth();
        match self {
            Document::Workbook(doc) if let Some(file) = &doc.csv => {
                let (wb, dialect, warned) = (doc.wb.clone(), file.dialect, file.warned.get());
                Ok(write_on_worker(path, move || {
                    let saved = csv::write(wb.model(), dialect)?;
                    let dropped = if warned || saved.lost.is_empty() { Vec::new() } else { vec![format!("{}, because a CSV file holds only the values of one sheet", saved.lost.join(", "))] };
                    Ok(Written { bytes: saved.bytes, depth, dropped })
                }))
            }
            Document::Workbook(doc) => {
                let wb = doc.wb.clone();
                Ok(write_on_worker(path, move || Ok(Written { bytes: wb.save().map_err(|e| e.to_string())?, depth, dropped: Vec::new() })))
            }
            Document::Markdown(md) if md.borrow().source.read_only => Err("this file isn't valid UTF-8, so Offlet can't save it".into()),
            Document::Markdown(md) => {
                let bytes = md.borrow().bytes();
                Ok(write_on_worker(path, move || Ok(Written { bytes, depth, dropped: Vec::new() })))
            }
            Document::WordPages(pages) => Ok(pages.borrow_mut().save(path)),
            Document::Word(_) | Document::Deck(_) | Document::Pdf => Err(format!("Offlet can't save {} files yet", self.format().kind())),
        }
    }

    fn saved(&self, written: &Written) -> Landed {
        match self {
            Document::Markdown(md) => {
                md.borrow_mut().saved(&written.bytes);
                Landed::Current
            }
            Document::WordPages(pages) => pages.borrow_mut().saved(written.depth),
            Document::Workbook(doc) if let Some(file) = &doc.csv => {
                file.warned.set(file.warned.get() || !written.dropped.is_empty());
                Landed::Current
            }
            _ => Landed::Current,
        }
    }

    fn changed_on_disk(&self, path: &Path) -> bool {
        match self {
            Document::Markdown(md) => markdown::doc::changed_on_disk(path, &md.borrow().source),
            _ => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Landed {
    Current,
    EditsPending,
}

pub struct Written {
    pub bytes: Vec<u8>,
    pub depth: usize,
    pub dropped: Vec<String>,
}

pub type Writing = LatestReceiver<Result<Written, String>>;

type AfterSave = Box<dyn FnOnce(&App)>;

pub fn write_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut temp = path.as_os_str().to_owned();
    temp.push(".offlet-saving");
    let temp = PathBuf::from(temp);
    std::fs::write(&temp, bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&temp, path).map_err(|e| {
        let _ = std::fs::remove_file(&temp);
        e.to_string()
    })
}

fn write_on_worker(path: PathBuf, write: impl FnOnce() -> Result<Written, String> + Send + 'static) -> Writing {
    let (sender, receiver) = zgx::task::latest();
    std::thread::spawn(move || {
        sender.send(write().and_then(|written| write_file(&path, &written.bytes).map(|()| written)));
    });
    receiver
}

struct Opened {
    path: PathBuf,
    document: Document,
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
    pub pane: Option<NodeHandle>,
    pub focus: Option<FocusSnapshot>,
}

#[derive(Clone)]
pub struct App {
    pub id: u64,
    workspace: Workspace,
    pub page: Signal<Page>,
    pub loading_name: Signal<String>,
    loading_path: Rc<RefCell<Option<PathBuf>>>,
    pub problem: Signal<Option<Problem>>,
    pub notice: Signal<Option<String>>,
    pub recents: Signal<Vec<Recent>>,
    file: Rc<RefCell<Option<Opened>>>,
    pub revision: Signal<u64>,
    pub file_name: Signal<String>,
    pub dirty: Signal<bool>,
    pub saving: Signal<bool>,
    after_save: Rc<RefCell<Vec<AfterSave>>>,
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
    let opens = "Offlet opens .xlsx, .csv, .docx, .pptx, .pdf and .md files.";
    let body = match Format::older_kind_of(path) {
        Some(format) => format!("{opens} Save it as .{} in the app that made it, then open it here.", format.extension()),
        None => opens.into(),
    };
    Problem { title: format!("{name} isn't a file Offlet can open"), body, locked: false }
}

fn read_workbook(bytes: &[u8], name: &str) -> Result<(Workbook, Views, Option<CsvFile>), Problem> {
    let wb = Workbook::open_recalculated(bytes, options()).map_err(|e| open_problem(name, &e))?;
    Ok((wb, views(bytes), None))
}

fn read_csv(bytes: &[u8], name: &str) -> Result<(Workbook, Views, Option<CsvFile>), Problem> {
    let tab_by_default = name.to_ascii_lowercase().ends_with(".tsv");
    let (wb, dialect) = csv::read(bytes, tab_by_default).map_err(|body| Problem { title: format!("{name} couldn't be opened"), body, locked: false })?;
    Ok((wb, Views::new(), Some(CsvFile { dialect, warned: Default::default() })))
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
    pub fn new(workspace: &Workspace, runtime: &Runtime, id: u64) -> Self {
        Self {
            id,
            workspace: workspace.clone(),
            page: runtime.signal(Page::Start),
            loading_name: runtime.signal(String::new()),
            loading_path: Rc::default(),
            problem: runtime.signal(None),
            notice: runtime.signal(None),
            recents: workspace.recents.clone(),
            file: Rc::new(RefCell::new(None)),
            revision: runtime.signal(0),
            file_name: runtime.signal(String::new()),
            dirty: runtime.signal(false),
            saving: runtime.signal(false),
            after_save: Rc::default(),
            sheet: runtime.signal(0),
            tabs: runtime.signal(Vec::new()),
            selection: runtime.signal(Selection::default()),
            scroll: runtime.signal((0., 0.)),
            zoom: runtime.signal(1.),
            find: Find::new(runtime),
            editing: runtime.signal(false),
            entry: Entry::new(runtime),
            input: runtime.signal(String::new()),
            viewport: Rc::new(Cell::new((0., 0.))),
            nodes: Rc::new(RefCell::new(Nodes::default())),
            slide: runtime.signal(0),
            slide_count: runtime.signal(0),
            presenting: runtime.signal(false),
            show_ended: runtime.signal(false),
            pdf: pdf::Viewer::new(runtime, workspace.tasks.clone()),
            update: workspace.update.clone(),
            load_generation: Rc::new(Cell::new(0)),
            back: Rc::new(Cell::new(Page::Start)),
            window_info: workspace.window_info.clone(),
            window: workspace.window.clone(),
            dialogs: workspace.dialogs.clone(),
            tasks: workspace.tasks.clone(),
        }
    }

    pub fn install(&self, path: PathBuf, document: Document) {
        self.file_name.set(file_name(&path));
        self.recents.set(recent::remember(&path));
        let saved_at = Some(document.undo_depth());
        *self.file.borrow_mut() = Some(Opened { path, document, saved_at });
        self.dirty.set(false);
        self.show_title();
    }

    fn document(&self) -> Option<Ref<'_, Document>> {
        Ref::filter_map(self.file.borrow(), |file| file.as_ref().map(|f| &f.document)).ok()
    }

    fn document_mut(&self) -> Option<RefMut<'_, Document>> {
        RefMut::filter_map(self.file.borrow_mut(), |file| file.as_mut().map(|f| &mut f.document)).ok()
    }

    pub fn workbook(&self) -> Option<Ref<'_, Doc>> {
        Ref::filter_map(self.document()?, |d| if let Document::Workbook(doc) = d { Some(&**doc) } else { None }).ok()
    }

    pub fn workbook_mut(&self) -> Option<RefMut<'_, Doc>> {
        RefMut::filter_map(self.document_mut()?, |d| if let Document::Workbook(doc) = d { Some(&mut **doc) } else { None }).ok()
    }

    pub fn reader(&self) -> Option<Ref<'_, docx::view::Reader>> {
        Ref::filter_map(self.document()?, |d| if let Document::Word(reader) = d { Some(reader) } else { None }).ok()
    }

    pub fn word_pages(&self) -> Option<Rc<RefCell<docx::pages::Pages>>> {
        match &*self.document()? {
            Document::WordPages(pages) => Some(pages.clone()),
            _ => None,
        }
    }

    pub fn reader_mut(&self) -> Option<RefMut<'_, docx::view::Reader>> {
        RefMut::filter_map(self.document_mut()?, |d| if let Document::Word(reader) = d { Some(reader) } else { None }).ok()
    }

    pub fn deck(&self) -> Option<Ref<'_, Deck>> {
        Ref::filter_map(self.document()?, |d| if let Document::Deck(deck) = d { Some(deck) } else { None }).ok()
    }

    pub fn markdown(&self) -> Option<Rc<RefCell<markdown::view::Markdown>>> {
        match &*self.document()? {
            Document::Markdown(md) => Some(md.clone()),
            _ => None,
        }
    }

    pub fn file_path(&self) -> Option<PathBuf> {
        self.file.borrow().as_ref().map(|file| file.path.clone())
    }

    pub fn dialogs(&self) -> FileDialogs {
        self.dialogs.clone()
    }

    pub fn edited(&self, stepped_through_history: bool) {
        self.track_changes(stepped_through_history);
    }

    pub fn sheet_id(&self) -> SheetId {
        SheetId(self.sheet.get())
    }

    pub fn touch(&self) {
        self.revision.set(self.revision.get().wrapping_add(1));
    }

    pub fn show_title(&self) {
        if self.workspace.tabs.with_untracked(|tabs| tabs.active().id) != self.id {
            return;
        }
        let name = self.file_name.get();
        let title = if name.is_empty() { "Offlet".to_string() } else { format!("{name} - Offlet") };
        self.window.set_title(title);
    }

    pub fn choose_file(&self) {
        let (app, dialogs) = (self.clone(), self.dialogs.clone());
        self.tasks.spawn(async move {
            let options = Format::ALL.into_iter().fold(
                FileDialogOptions::new("Open").filter(FileFilter::new("Office files", Format::ALL.iter().flat_map(|f| f.extensions().iter().copied()))),
                |options, format| options.filter(FileFilter::new(format.kind(), format.extensions().iter().copied())),
            );
            if let Ok(Some(path)) = dialogs.open_file(options).await {
                app.open(path);
            }
        });
    }

    pub fn open(&self, path: PathBuf) {
        self.workspace.open(path);
    }

    pub fn open_unprompted(&self, path: PathBuf) {
        let name = file_name(&path);
        match Format::of(&path) {
            Some(Format::Xlsx) => self.load(path, read_workbook, App::show),
            Some(Format::Csv) => self.load(path, read_csv, App::show),
            Some(Format::Pptx) => self.load(path, read_deck, App::show_deck),
            Some(Format::Pdf) => self.load(path, pdf::read, App::show_pdf),
            Some(Format::Docx) => self.load(path, docx::view::read, docx::view::show),
            Some(Format::Markdown) => self.load(path, markdown::doc::read, markdown::view::show),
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
        *self.loading_path.borrow_mut() = Some(path.clone());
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
            app.loading_path.borrow_mut().take();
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
        self.loading_path.borrow_mut().take();
        self.load_generation.set(self.load_generation.get() + 1);
        self.page.set(self.back.get());
    }

    fn show(&self, (wb, views, csv): (Workbook, Views, Option<CsvFile>), path: PathBuf) {
        let active = wb.active_sheet();
        let info = wb.sheet_info_for(active).ok();
        self.tabs.set(info.as_ref().map(|i| visible_sheets(&wb, &i.sheet_names)).unwrap_or_default());
        self.install(path, Document::Workbook(Box::new(Doc { wb: Arc::new(wb), copied: None, views, csv })));
        self.sheet.set(active.0);
        self.reset_scroll();
        self.selection.set(Selection::at(0, 0));
        self.editing.set(false);
        self.notice.set(None);
        self.touch();
        self.load_input();
        self.page.set(Page::Viewer(Format::Xlsx));
        self.focus_grid();
    }

    fn show_pdf(&self, opened: pdf::Opened, path: PathBuf) {
        self.install(path, Document::Pdf);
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
        let text = self.workbook().as_ref().and_then(|d| d.wb.cell(self.sheet_id(), CellRef::new(row, col)).ok()).map_or_else(String::new, |cell| {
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
        let outcome = self.workbook_mut().as_mut().map(|d| d.wb_mut_after_save().edit_cell(SheetId(self.sheet.get()), CellRef::new(row, col), &text, options()));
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
        let doc = self.workbook();
        let Some(doc) = doc.as_ref() else { return };
        let (Ok(rect), Some(panes)) = (doc.wb.cell_rect(self.sheet_id(), CellRef::new(row, col)), self.panes(doc)) else { return };
        self.scroll.set((panes.cols.revealed(col, rect.x, rect.w), panes.rows.revealed(row, rect.y, rect.h)));
    }

    pub fn scroll_by(&self, dx: f32, dy: f32) {
        let (x, y) = self.scroll.get();
        let (lx, ly) = self.workbook().as_ref().and_then(|doc| self.panes(doc)).map_or((0., 0.), |p| (p.cols.limit, p.rows.limit));
        self.scroll.set(((x + dx).clamp(0., lx.max(x)), (y + dy).clamp(0., ly.max(y))));
    }

    pub fn set_zoom(&self, zoom: f32) {
        self.zoom.set((zoom * 10.).round().clamp(5., 40.) / 10.);
    }

    pub fn undo(&self, redo: bool) {
        let keep = self.sheet_name();
        let result = self.workbook_mut().as_mut().map(|d| if redo { d.wb_mut_after_save().redo(options()) } else { d.wb_mut_after_save().undo(options()) });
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
        let result = self.workbook_mut().as_mut().map(|d| change(d.wb_mut_after_save(), sheet));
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
        let dirty = self.file.borrow_mut().as_mut().is_some_and(|file| {
            let depth = file.document.undo_depth();
            if !stepped_through_history && file.saved_at.is_some_and(|saved| depth <= saved) {
                file.saved_at = None;
            }
            file.saved_at != Some(depth)
        });
        self.dirty.set(dirty);
    }

    fn mark_saved(&self, depth: usize, landed: Landed) {
        let dirty = self.file.borrow_mut().as_mut().is_some_and(|file| {
            file.saved_at = Some(depth);
            landed == Landed::EditsPending || file.document.undo_depth() != depth
        });
        self.dirty.set(dirty);
    }

    fn when_saved(&self, then: impl FnOnce(&App) + 'static) {
        self.after_save.borrow_mut().push(Box::new(then));
    }

    pub fn save(&self) {
        self.save_then(|_| {});
    }

    fn save_then(&self, then: impl FnOnce(&App) + 'static) {
        if self.editing.get() {
            self.commit_edit();
        }
        if self.saving.get() {
            self.when_saved(move |app| if app.dirty.get() { app.save_then(then) } else { then(app) });
            return;
        }
        let Some(path) = self.file.borrow().as_ref().map(|f| f.path.clone()) else { return };
        if self.document().is_some_and(|document| document.changed_on_disk(&path)) {
            self.overwrite_or_reload(path, then);
            return;
        }
        self.save_to(path, move |app| if !app.dirty.get() { then(app) });
    }

    fn overwrite_or_reload(&self, path: PathBuf, then: impl FnOnce(&App) + 'static) {
        let (app, dialogs) = (self.clone(), self.dialogs.clone());
        self.tasks.spawn(async move {
            let question = PromptOptions::new(
                "Offlet",
                format!("Another program changed {} after Offlet opened it.

Yes saves your version over it. No reloads it from disk and drops your changes.", app.file_name.get()),
            )
            .buttons(PromptButtons::YesNoCancel)
            .level(PromptLevel::Warning);
            match dialogs.prompt(question).await {
                Ok(PromptResponse::Yes) => app.save_to(path, move |app| if !app.dirty.get() { then(app) }),
                Ok(PromptResponse::No) => {
                    app.dirty.set(false);
                    app.open_unprompted(path);
                }
                _ => {}
            }
        });
    }

    fn save_to(&self, path: PathBuf, done: impl FnOnce(&App) + 'static) {
        if self.saving.get() {
            self.when_saved(move |app| app.save_to(path, done));
            return;
        }
        let mut writing = match self.document().ok_or_else(|| "No file is open".to_owned()).and_then(|document| document.save(path)) {
            Ok(writing) => writing,
            Err(e) => {
                self.notice.set(Some(format!("Couldn't save: {e}")));
                return;
            }
        };
        self.saving.set(true);
        let generation = self.load_generation.get();
        let app = self.clone();
        self.tasks.spawn(async move {
            let result = writing.recv().await.unwrap_or_else(|| Err("the save stopped before it finished".into()));
            app.saving.set(false);
            if app.load_generation.get() == generation {
                match result {
                    Ok(written) => {
                        let landed = app.document().map_or(Landed::Current, |document| document.saved(&written));
                        app.mark_saved(written.depth, landed);
                        app.notice.set((!written.dropped.is_empty()).then(|| format!("Saved, but Offlet couldn't keep: {}", written.dropped.join("; "))));
                        done(&app);
                    }
                    Err(e) => {
                        app.notice.set(Some(format!("Couldn't save: {e}")));
                    }
                }
            }
            let waiting = std::mem::take(&mut *app.after_save.borrow_mut());
            for then in waiting {
                then(&app);
            }
        });
    }

    pub fn save_as(&self) {
        if self.editing.get() {
            self.commit_edit();
        }
        let Some((current, format)) = self.file.borrow().as_ref().map(|f| (f.path.clone(), f.document.format())) else { return };
        let (app, dialogs) = (self.clone(), self.dialogs.clone());
        self.tasks.spawn(async move {
            let mut options = FileDialogOptions::new("Save as").filter(FileFilter::new(format.kind(), format.extensions().iter().copied())).file_name(file_name(&current));
            if let Some(dir) = current.parent() {
                options = options.directory(dir.to_path_buf());
            }
            let Ok(Some(mut path)) = dialogs.save_file(options).await else { return };
            if path.extension().is_none() {
                path.set_extension(format.extension());
            }
            app.save_to(path.clone(), move |app| {
                if let Some(file) = app.file.borrow_mut().as_mut() {
                    file.path = path.clone();
                }
                app.file_name.set(file_name(&path));
                app.recents.set(recent::remember(&path));
                app.show_title();
            });
        });
    }

    pub fn after_saving_or_discarding(&self, then: impl FnOnce(&App) + 'static) {
        if self.saving.get() {
            self.when_saved(move |app| if app.dirty.get() { app.after_saving_or_discarding(then) } else { then(app) });
            return;
        }
        let (app, dialogs) = (self.clone(), self.dialogs.clone());
        self.tasks.spawn(async move {
            let question = PromptOptions::new("Offlet", format!("Save changes to {}?", app.file_name.get()))
                .buttons(PromptButtons::YesNoCancel)
                .level(PromptLevel::Warning);
            match dialogs.prompt(question).await {
                Ok(PromptResponse::Yes) => app.save_then(then),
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
        *self.file.borrow_mut() = None;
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
}

impl Tab for App {
    fn id(&self) -> u64 {
        self.id
    }

    fn path(&self) -> Option<PathBuf> {
        self.loading_path.borrow().clone().or_else(|| self.file_path())
    }

    fn is_blank(&self) -> bool {
        self.page.with_untracked(|page| *page == Page::Start) && self.file.borrow().is_none()
    }

    fn needs_saving(&self) -> bool {
        self.dirty.with_untracked(|dirty| *dirty) || self.saving.with_untracked(|saving| *saving)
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
