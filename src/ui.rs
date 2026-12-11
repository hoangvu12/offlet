use std::path::{Path, PathBuf};
use std::rc::Rc;

use zgx::compose::prelude::*;
use zgx::input::{InputEvent, Key, PointerButton};
use zgx::platform::PlatformService;
use zgx::theme::{Themes, TokenId};

use crate::app::{App, Page, Problem, file_name};
use crate::controls::{button, menu_item};
use crate::docx;
use crate::format::Format;
use crate::icons::{Icon, app_mark, icon};
use crate::pdf;
use crate::pdf::layout::step;
use crate::tabs::Workspace;
use crate::theme;
use crate::xlsx::geometry::cell_name;
use crate::xlsx::entry::{Field, caret_follower, editor_keys, highlight, mode_label};
use crate::xlsx::grid::grid;
use crate::xlsx::keys::ready_key;
use crate::xlsx::sheets::sheet_tabs;
use crate::xlsx::toolbar::toolbar;

const CAPTION_BUTTONS: f32 = 138.;
const DOT_SIZE: f32 = 7.;
const DOT_GAP: f32 = 6.;

fn ghost(label: &str, glyph: Icon, tone: TokenId) -> View {
    button()
        .child(
            row()
                .gap(6.)
                .items_center()
                .text_color(tone)
                .child(icon(glyph, 16.))
                .child(text(label).text_size(13.).text_color(tone)),
        )
        .px(10.)
        .py(6.)
        .rounded(4.)
        .bg(rgba(0))
        .border(0.)
        .hover(|s| s.bg(theme::hover()))
        .active(|s| s.bg(theme::press()))
}

pub fn icon_button(label: &str, glyph: Icon, size: f32, action: impl FnMut() + 'static) -> View {
    button()
        .child(row().items_center().justify_center().w_full().h_full().text_color(theme::muted()).child(icon(glyph, 14.)))
        .w(size)
        .h(size)
        .p(0.)
        .rounded(4.)
        .bg(rgba(0))
        .border(0.)
        .hover(|s| s.bg(theme::hover()))
        .active(|s| s.bg(theme::press()))
        .on_click(action)
        .tooltip(label)
}

fn actions(app: &App) -> View {
    let save_visible = {
        let page = app.page.clone();
        move || matches!(page.get(), Page::Viewer(format) if format.editable()).then_some(())
    };
    let home = {
        let app = app.clone();
        button()
            .child(row().items_center().justify_center().w_full().h_full().child(app_mark(18.)))
            .w(28.)
            .h(28.)
            .p(0.)
            .rounded(4.)
            .bg(rgba(0))
            .border(0.)
            .hover(|s| s.bg(theme::hover()))
            .active(|s| s.bg(theme::press()))
            .on_click(move || app.go_home())
            .accessible_label("Home")
            .tooltip("Home")
    };
    let present_visible = {
        let page = app.page.clone();
        move || (page.get() == Page::Viewer(Format::Pptx)).then_some(())
    };
    let find_visible = {
        let page = app.page.clone();
        move || (page.get() == Page::Viewer(Format::Pdf)).then_some(())
    };
    let app_for_save = app.clone();
    let app_for_present = app.clone();
    let app_for_find = app.clone();
    row()
        .items_center()
        .gap(4.)
        .child(home)
        .child(open_menu(app))
        .child(div().child_when(save_visible, move |_, _| {
            let app = app_for_save.clone();
            ghost("Save", Icon::Save, theme::ink()).on_click(move || app.save())
        }))
        .child(div().child_when(present_visible, move |_, _| {
            let app = app_for_present.clone();
            ghost("Present", Icon::Presentation, theme::ink()).on_click(move || app.present(0)).tooltip("Present from the first slide (F5)")
        }))
        .child(div().child_when(find_visible, move |_, _| {
            let app = app_for_find.clone();
            ghost("Find", Icon::Search, theme::ink()).on_click(move || app.pdf.open_find())
        }))
}

fn tab(workspace: &Workspace, app: &App) -> View {
    let id = app.id;
    let active = {
        let tabs = workspace.tabs.clone();
        move || tabs.with(|tabs| tabs.active().id == id)
    };
    let glyph = {
        let page = app.page.clone();
        move || match page.get() {
            Page::Viewer(format) => format.icon(),
            Page::Start | Page::Loading => Icon::File,
        }
    };
    let name = {
        let (name, page, loading) = (app.file_name.clone(), app.page.clone(), app.loading_name.clone());
        text_signal(move || match page.get() {
            Page::Start => "New tab".to_string(),
            Page::Loading => loading.get(),
            Page::Viewer(_) => name.get(),
        })
        .text_size(13.)
        .text_color(theme::ink())
        .truncate()
        .grow()
        .min_w(0.)
    };
    let dot = {
        let dirty = app.dirty.clone();
        div().w(DOT_SIZE).h(DOT_SIZE).rounded(DOT_SIZE / 2.).bg(theme::unsaved()).reactive_style(move || {
            if dirty.get() { Styles::new().visible() } else { Styles::new().invisible() }
        })
    };
    let (pick, middle, close) = (workspace.clone(), workspace.clone(), workspace.clone());
    button()
        .child(
            row()
                .w_full()
                .h_full()
                .items_center()
                .gap(DOT_GAP)
                .pl(10.)
                .pr(4.)
                .child(div().text_color(theme::muted()).child(switch(glyph, |glyph, _| icon(glyph, 14.))))
                .child(name)
                .child(dot)
                .child(icon_button("Close tab", Icon::Close, 22., move || close.close(id))),
        )
        .w(200.)
        .min_w(72.)
        .flex_shrink(1.)
        .h(32.)
        .p(0.)
        .rounded(6.)
        .border(0.)
        .reactive_style(move || if active() { Styles::new().bg(theme::paper()) } else { Styles::new().bg(rgba(0)) })
        .hover(|s| s.bg(theme::hover()))
        .on_event(move |e| match e.event {
            InputEvent::PointerDown { button: PointerButton::Primary, .. } => pick.switch(id),
            InputEvent::PointerDown { button: PointerButton::Middle, .. } => {
                e.prevent_default();
                middle.close(id);
            }
            _ => {}
        })
}

fn tab_strip(workspace: &Workspace) -> View {
    let ids = {
        let tabs = workspace.tabs.clone();
        move || tabs.with(|tabs| tabs.ids())
    };
    let strip = workspace.clone();
    let add = workspace.clone();
    row()
        .min_w(0.)
        .flex_shrink(1.)
        .items_center()
        .gap(2.)
        .child(
            keyed(ids, move |id, _| strip.tabs.with_untracked(|tabs| tabs.get(id).cloned()).map_or_else(div, |app| tab(&strip, &app)))
                .flex_row()
                .min_w(0.)
                .flex_shrink(1.)
                .items_center()
                .gap(2.),
        )
        .child(icon_button("New tab (Ctrl+T)", Icon::Plus, 28., move || add.new_tab()))
}

fn title_bar(workspace: &Workspace) -> View {
    let active = {
        let tabs = workspace.tabs.clone();
        move || tabs.with(|tabs| tabs.active().id)
    };
    let shown = workspace.clone();
    let update_ready = {
        let update = workspace.update.clone();
        move || update.get()
    };
    let app_for_update = workspace.clone();
    column()
        .w_full()
        .child(
            row()
                .w_full()
                .h(40.)
                .bg(theme::chrome())
                .items_center()
                .gap(8.)
                .pl(7.)
                .pr(CAPTION_BUTTONS)
                .window_drag()
                .child(switch(active, move |_, _| actions(&shown.active())))
                .child(tab_strip(workspace))
                .child(div().grow())
                .child(div().child_when(update_ready, move |version, _| {
                    let workspace = app_for_update.clone();
                    ghost("Restart to update", Icon::Restart, theme::accent()).on_click(move || workspace.restart()).tooltip(format!("Offlet {version} is ready"))
                })),
        )
        .child(div().w_full().h(1.).bg(theme::hairline()))
}

fn banner(app: &App, problem: Problem) -> View {
    let app = app.clone();
    row()
        .w_full()
        .gap(12.)
        .items_start()
        .pt(10.)
        .pb(10.)
        .pl(14.)
        .pr(8.)
        .rounded(6.)
        .bg(theme::danger_soft())
        .border(1.)
        .border_color(theme::danger())
        .child(div().pt(1.).text_color(theme::danger()).child(icon(if problem.locked { Icon::Lock } else { Icon::Alert }, 18.)))
        .child(
            column()
                .grow()
                .min_w(0.)
                .gap(4.)
                .child(text(problem.title).text_size(14.).font_weight(600).text_color(theme::ink()))
                .child(text(problem.body).text_wrap(true).text_size(13.).line_height(18.).text_color(theme::muted())),
        )
        .child(icon_button("Dismiss", Icon::Close, 28., move || {
            app.problem.set(None);
        }))
}

fn when(opened: u64) -> String {
    let offset = zgx::local_time::offset() as i64;
    let local = |secs: i64| secs + offset;
    let day = |secs: i64| local(secs).div_euclid(86_400);
    let now = zgx::local_time::now_seconds() - offset;
    let opened = opened as i64;
    let (today, then) = (day(now), day(opened));
    let seconds_of_day = local(opened).rem_euclid(86_400);
    if then == today {
        format!("Today, {:02}:{:02}", seconds_of_day / 3600, seconds_of_day % 3600 / 60)
    } else if then == today - 1 {
        "Yesterday".into()
    } else {
        let (y, m, d) = civil(then);
        const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
        let (this_year, _, _) = civil(today);
        if y == this_year { format!("{d} {}", MONTHS[m - 1]) } else { format!("{d} {} {y}", MONTHS[m - 1]) }
    }
}

fn civil(days: i64) -> (i64, usize, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m as usize, d)
}

fn file_label(path: &Path) -> View {
    let name = path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let folder = path.parent().unwrap_or(path).display().to_string();
    let glyph = Format::of(path).map_or(Icon::File, Format::icon);
    row()
        .grow()
        .min_w(0.)
        .items_center()
        .gap(12.)
        .child(div().text_color(theme::muted()).child(icon(glyph, 18.)))
        .child(
            column()
                .grow()
                .min_w(0.)
                .gap(2.)
                .child(text(name.clone()).text_size(14.).text_color(theme::ink()).truncate().tooltip(name))
                .child(text(folder.clone()).text_size(12.).text_color(theme::muted()).truncate().tooltip(folder)),
        )
}

fn recent_row(app: &App, path: PathBuf, opened: u64) -> View {
    let label = file_label(&path);
    let app = app.clone();
    button()
        .child(row().w_full().items_center().gap(12.).child(label).child(text(when(opened)).text_size(12.).text_color(theme::muted())))
        .w_full()
        .px(12.)
        .py(10.)
        .rounded(6.)
        .bg(rgba(0))
        .border(0.)
        .hover(|s| s.bg(theme::hover()))
        .active(|s| s.bg(theme::press()))
        .on_click(move || app.open(path.clone()))
}

fn open_menu(app: &App) -> View {
    let app = app.clone();
    component(move |cx| {
        let recents = {
            let (list, app) = (app.recents.clone(), app.clone());
            keyed(
                move || list.with(|v| v.iter().map(|r| r.path.clone()).collect::<Vec<_>>()),
                move |path, _| {
                    let app = app.clone();
                    menu_item(file_name(&path)).w_full().child(file_label(&path).py(2.)).on_click(move || app.open(path.clone()))
                },
            )
        };
        let has_recents = {
            let list = app.recents.clone();
            move || (!list.with(|v| v.is_empty())).then_some(())
        };
        let choose = app.clone();
        let trigger = ghost("Open", Icon::FolderOpen, theme::ink()).child(div().text_color(theme::muted()).child(icon(Icon::ChevronDown, 12.)));
        menu("Open", cx.state(false), trigger)
            .w(480.)
            .child(recents)
            .child(div().w_full().child_when(has_recents, |_, _| div().w_full().h(1.).my(4.).bg(theme::hairline())))
            .child(menu_item("Open file…").shortcut("Ctrl+O").on_click(move || choose.choose_file()))
    })
}

fn start(app: &App) -> View {
    let problem = {
        let problem = app.problem.clone();
        move || problem.get()
    };
    let banner_app = app.clone();
    let open_app = app.clone();
    let recent_app = app.clone();
    let recents = move || {
        let (list, row_app) = (recent_app.recents.clone(), recent_app.clone());
        let keys = list.clone();
        keyed(
            move || keys.with(|v| v.iter().map(|r| r.path.clone()).collect::<Vec<_>>()),
            move |path, _| {
                let opened = list.with(|v| v.iter().find(|r| r.path == path).map_or(0, |r| r.opened));
                recent_row(&row_app, path, opened)
            },
        )
    };
    let has_recents = {
        let list = app.recents.clone();
        move || (!list.with(|v| v.is_empty())).then_some(())
    };
    let drop_zone = column()
        .w_full()
        .items_center()
        .gap(12.)
        .py(36.)
        .px(24.)
        .rounded(8.)
        .border(1.)
        .border_color(theme::hairline())
        .child(div().text_color(theme::muted()).child(icon(Icon::FileUp, 28.)))
        .child(
            column()
                .items_center()
                .gap(4.)
                .child(text("Drop a file here").text_size(15.).text_color(theme::ink()))
                .child(text("Excel, Word, PowerPoint, PDF or Markdown").text_size(13.).text_color(theme::muted())),
        )
        .child(
            button()
                .child(
                    row()
                        .gap(8.)
                        .items_center()
                        .child(text("Open file…").text_size(14.).font_weight(600).text_color(theme::on_accent()))
                        .child(text("Ctrl+O").text_size(12.).text_color(theme::on_accent()).opacity(0.8)),
                )
                .px(16.)
                .py(8.)
                .rounded(4.)
                .border(0.)
                .bg(theme::accent())
                .on_click(move || open_app.choose_file()),
        );
    column()
        .w_full()
        .h_full()
        .bg(theme::paper())
        .items_center()
        .justify_center()
        .child(
            column()
                .w(520.)
                .gap(28.)
                .child(
                    column()
                        .w_full()
                        .child(div().w_full().child_when(problem, move |p, _| div().w_full().pb(28.).child(banner(&banner_app, p))))
                        .child(drop_zone),
                )
                .child_when(has_recents, move |_, _| {
                    column()
                        .w_full()
                        .gap(4.)
                        .child(div().px(12.).pb(4.).child(text("Recent").text_size(12.).font_weight(600).text_color(theme::muted())))
                        .child(column().w_full().child(recents()))
                }),
        )
}

fn loading(app: &App) -> View {
    let name = app.loading_name.clone();
    let cancel_app = app.clone();
    column().w_full().h_full().bg(theme::paper()).items_center().justify_center().child(
        row()
            .w(360.)
            .items_center()
            .gap(12.)
            .child(text_signal(move || format!("Opening {}", name.get())).text_size(14.).font_weight(600).text_color(theme::ink()).grow().truncate())
            .child(ghost_text("Cancel").on_click(move || cancel_app.cancel_loading())),
    )
}

fn ghost_text(label: &str) -> View {
    button()
        .child(text(label).text_size(13.).text_color(theme::ink()))
        .px(10.)
        .py(6.)
        .rounded(4.)
        .bg(rgba(0))
        .border(0.)
        .hover(|s| s.bg(theme::hover()))
        .active(|s| s.bg(theme::press()))
}

fn formula_bar(app: &App) -> View {
    let name = {
        let selection = app.selection.clone();
        text_signal(move || {
            let s = selection.get();
            let (r0, r1) = s.rows();
            let (c0, c1) = s.cols();
            if s.is_single() { cell_name(s.cell.0, s.cell.1) } else { format!("{}:{}", cell_name(r0, c0), cell_name(r1, c1)) }
        })
        .text_size(13.)
        .font_weight(600)
        .text_color(theme::ink())
        .truncate()
    };
    let editing = {
        let editing = app.editing.clone();
        move || editing.get()
    };
    let fx_app = app.clone();
    let fx = div().w(72.).h_full().focus_on_press(false).child(switch(editing, move |on, _| {
        if on {
            let (cancel, confirm) = (fx_app.clone(), fx_app.clone());
            row()
                .w_full()
                .h_full()
                .items_center()
                .justify_center()
                .gap(2.)
                .child(icon_button("Cancel edit", Icon::Close, 24., move || cancel.cancel_edit()))
                .child(icon_button("Confirm edit", Icon::Check, 24., move || {
                    confirm.commit_edit();
                }).text_color(theme::accent()))
        } else {
            row().w_full().h_full().items_center().justify_center().child(text("fx").text_size(13.).text_color(theme::muted()))
        }
    }));
    let bar = app.nodes.clone();
    let input = text_area("Cell contents", app.input.clone())
        .grow()
        .h_full()
        .px(4.)
        .pt(6.)
        .bg(rgba(0))
        .border(0.)
        .font_family("Calibri")
        .text_size(14.67)
        .text_color(theme::ink())
        .on_mount(move |handle| bar.borrow_mut().bar = Some(handle))
        .span_highlighter(highlight)
        .on_caret(caret_follower(app, Field::Bar))
        .on_event(editor_keys(app, Field::Bar));
    column()
        .w_full()
        .child(
            row()
                .w_full()
                .h(32.)
                .bg(theme::paper())
                .items_center()
                .child(row().w(84.).h_full().items_center().px(12.).focus_on_press(false).child(name))
                .child(div().w(1.).h_full().bg(theme::hairline()))
                .child(fx)
                .child(input),
        )
        .child(div().w_full().h(1.).bg(theme::hairline()))
}

fn bottom_bar(app: &App) -> View {
    let notice = {
        let notice = app.notice.clone();
        move || notice.get()
    };
    column()
        .w_full()
        .focus_on_press(false)
        .child(div().w_full().h(1.).bg(theme::hairline()))
        .child(
            row()
                .w_full()
                .h(36.)
                .bg(theme::chrome())
                .items_center()
                .pr(9.)
                .child(sheet_tabs(app))
                .child_when(notice, |message, _| text(message).text_size(12.).text_color(theme::danger()).truncate().px(16.))
                .child(mode_label(app))
                .child(zoom_controls(app)),
        )
}

pub fn zoom_controls(app: &App) -> View {
    let zoom_label = {
        let zoom = app.zoom.clone();
        text_signal(move || format!("{:.0}%", zoom.get() * 100.)).text_size(12.).text_color(theme::ink())
    };
    let (out, inn) = (app.clone(), app.clone());
    row()
        .items_center()
        .gap(2.)
        .child(icon_button("Zoom out", Icon::Minus, 28., move || out.set_zoom(out.zoom.get() - 0.1)))
        .child(row().w(48.).justify_center().child(zoom_label))
        .child(icon_button("Zoom in", Icon::Plus, 28., move || inn.set_zoom(inn.zoom.get() + 0.1)))
}

fn viewer(app: &App, themes: Rc<Themes>) -> View {
    column()
        .w_full()
        .h_full()
        .child(div().w_full().focus_on_press(false).child(toolbar(app)))
        .child(formula_bar(app))
        .child(div().grow().min_h(0.).w_full().child(grid(app, themes)))
        .child(bottom_bar(app))
}

fn tab_keys(workspace: &Workspace, key: &Key, character: &str, shift: bool) -> bool {
    match (key, character) {
        (Key::Tab, _) => workspace.step(if shift { -1 } else { 1 }),
        (_, "t") => workspace.new_tab(),
        (_, "w") => workspace.close(workspace.active().id),
        (_, n) if n.len() == 1 && ("1"..="9").contains(&n) => workspace.pick(n.parse().unwrap_or(1)),
        _ => return false,
    }
    true
}

fn shortcuts(workspace: &Workspace) -> impl FnMut(&mut zgx::input::EventContext) + 'static {
    let workspace = workspace.clone();
    move |e| {
        if let InputEvent::FilesDrop { paths, .. } = &e.event {
            for path in paths.iter() {
                workspace.open(path.clone());
            }
            return;
        }
        let InputEvent::KeyDown { key, modifiers, .. } = &e.event else { return };
        let app = workspace.active();
        let slides = app.page.get() == Page::Viewer(Format::Pptx);
        if slides && crate::pptx::view::keys(&app, key, modifiers) {
            e.prevent_default();
            e.stop_propagation();
            return;
        }
        let viewer = app.page.get() == Page::Viewer(Format::Xlsx);
        if viewer && e.target == e.current_target && !app.editing.get() {
            app.focus_grid();
            if ready_key(&app, key, *modifiers) {
                e.prevent_default();
                e.stop_propagation();
                return;
            }
        }
        if !modifiers.control {
            return;
        }
        let pdf = app.page.get() == Page::Viewer(Format::Pdf);
        let document = matches!(app.page.get(), Page::Viewer(Format::Docx | Format::Markdown));
        let editable = matches!(app.page.get(), Page::Viewer(format) if format.editable());
        let editing = app.editing.get();
        let character = match key {
            Key::Character(c) => c.to_lowercase(),
            _ => String::new(),
        };
        if !modifiers.alt && tab_keys(&workspace, key, &character, modifiers.shift) {
            e.prevent_default();
            e.stop_propagation();
            return;
        }
        let handled = match (key, character.as_str()) {
            (_, "o") => { app.choose_file(); true }
            (_, "f") if pdf => { app.pdf.open_find(); true }
            (_, "c") if pdf && app.pdf.selection.get().is_some() => { app.copy_pdf_selection(); true }
            (_, "=" | "+") if pdf => { app.pdf.set_zoom(step(app.pdf.zoom(), true), None); true }
            (_, "-") if pdf => { app.pdf.set_zoom(step(app.pdf.zoom(), false), None); true }
            (_, "0") if pdf => { app.pdf.set_zoom(1., None); true }
            (_, "s") if editable && modifiers.shift => { app.save_as(); true }
            (_, "s") if editable => { app.save(); true }
            (_, "z") if viewer && !editing => { app.undo(false); true }
            (_, "y") if viewer && !editing => { app.undo(true); true }
            (_, "c") if viewer && !editing => { app.copy(); true }
            (_, "x") if viewer && !editing => { app.copy(); app.clear_selection(); true }
            (_, "v") if viewer && !editing => { app.paste(); true }
            (_, "=" | "+") if (viewer && modifiers.alt) || slides || document => { app.set_zoom(app.zoom.get() + 0.1); true }
            (_, "-") if (viewer && modifiers.alt) || slides || document => { app.set_zoom(app.zoom.get() - 0.1); true }
            (_, "0") if viewer || slides || document => { app.set_zoom(1.); true }
            (Key::PageDown, _) if viewer => { app.step_sheet(1); true }
            (Key::PageUp, _) if viewer => { app.step_sheet(-1); true }
            _ => false,
        };
        if handled {
            e.prevent_default();
            e.stop_propagation();
        }
    }
}

fn pane(workspace: &Workspace, app: &App, themes: Rc<Themes>) -> View {
    let id = app.id;
    let page = {
        let page = app.page.clone();
        move || page.get()
    };
    let shown = {
        let tabs = workspace.tabs.clone();
        move || tabs.with(|tabs| tabs.active().id == id)
    };
    let body_app = app.clone();
    let banner_app = app.clone();
    let viewer_problem = {
        let (problem, page) = (app.problem.clone(), app.page.clone());
        move || problem.get().filter(|_| matches!(page.get(), Page::Viewer(_)))
    };
    let platform_nodes = app.nodes.clone();
    let pane_nodes = app.nodes.clone();
    column()
        .w_full()
        .h_full()
        .reactive_style(move || if shown() { Styles::new().flex() } else { Styles::new().hidden() })
        .on_mount(move |handle| pane_nodes.borrow_mut().pane = Some(handle))
        .child(component(move |cx| {
            platform_nodes.borrow_mut().platform = cx.try_service::<PlatformService>();
            div()
        }))
        .child(div().w_full().child_when(viewer_problem, move |p, _| div().w_full().p(8.).bg(theme::chrome()).child(banner(&banner_app, p))))
        .child(div().grow().min_h(0.).w_full().child(switch(page, move |page, _| match page {
            Page::Start => start(&body_app),
            Page::Loading => loading(&body_app),
            Page::Viewer(Format::Xlsx | Format::Csv) => viewer(&body_app, themes.clone()),
            Page::Viewer(Format::Pptx) => crate::pptx::view::viewer(&body_app, themes.clone()),
            Page::Viewer(Format::Pdf) => pdf::view::viewer(&body_app.pdf, themes.clone()),
            Page::Viewer(Format::Docx) => docx::view::viewer(&body_app, themes.clone()),
            Page::Viewer(Format::Markdown) => crate::markdown::view::viewer(&body_app, themes.clone()),
        })))
}

pub fn root(workspace: &Workspace, themes: Rc<Themes>) -> View {
    let not_presenting = {
        let tabs = workspace.tabs.clone();
        move || (!tabs.with(|tabs| tabs.active().presenting.get())).then_some(())
    };
    let ids = {
        let tabs = workspace.tabs.clone();
        move || tabs.with(|tabs| tabs.ids())
    };
    let bar_workspace = workspace.clone();
    let panes = workspace.clone();
    column()
        .w_full()
        .h_full()
        .bg(theme::paper())
        .font_family("Segoe UI")
        .takes_unfocused_keys()
        .on_event(shortcuts(workspace))
        .child(div().w_full().focus_on_press(false).child_when(not_presenting, move |_, _| title_bar(&bar_workspace)))
        .child(
            keyed(ids, move |id, _| panes.tabs.with_untracked(|tabs| tabs.get(id).cloned()).map_or_else(div, |app| pane(&panes, &app, themes.clone())))
                .grow()
                .min_h(0.)
                .w_full(),
        )
}
