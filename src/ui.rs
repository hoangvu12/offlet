use std::path::PathBuf;
use std::rc::Rc;

use zgx::compose::prelude::*;
use zgx::input::{InputEvent, Key};
use zgx::platform::PlatformService;
use zgx::theme::Themes;

use crate::app::{App, Page, Problem};
use crate::docx;
use crate::format::Format;
use crate::icons::{Icon, icon};
use crate::pdf;
use crate::pdf::layout::step;
use crate::theme;
use crate::xlsx::geometry::cell_name;
use crate::xlsx::grid::{editor_keys, grid};
use crate::xlsx::toolbar::toolbar;

const CAPTION_BUTTONS: f32 = 138.;

fn ghost(label: &str, glyph: Icon) -> View {
    button()
        .child(
            row()
                .gap(6.)
                .items_center()
                .text_color(theme::ink())
                .child(icon(glyph, 16.))
                .child(text(label).text_size(13.).text_color(theme::ink())),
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

fn title_bar(app: &App) -> View {
    let save_visible = {
        let page = app.page.clone();
        move || (page.get() == Page::Viewer(Format::Xlsx)).then_some(())
    };
    let open = {
        let app = app.clone();
        ghost("Open", Icon::FolderOpen).on_click(move || app.choose_file())
    };
    let title = {
        let (name, page) = (app.file_name.clone(), app.page.clone());
        let loading = app.loading_name.clone();
        text_signal(move || match page.get() {
            Page::Start => "Offlet".to_string(),
            Page::Loading => loading.get(),
            Page::Viewer(_) => name.get(),
        })
        .text_size(13.)
        .text_color(theme::ink())
        .truncate()
    };
    let dot = {
        let dirty = app.dirty.clone();
        div().w(7.).h(7.).rounded(4.).bg(theme::unsaved()).reactive_style(move || {
            if dirty.get() { Styles::new().visible() } else { Styles::new().invisible() }
        })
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
    column()
        .w_full()
        .child(
            row()
                .w_full()
                .h(40.)
                .bg(theme::chrome())
                .items_center()
                .pl(12.)
                .pr(CAPTION_BUTTONS)
                .gap(4.)
                .window_drag()
                .child(div().text_color(theme::ink()).child(icon(Icon::Sheet, 16.)))
                .child(div().w(6.))
                .child(open)
                .child(div().child_when(save_visible, move |_, _| {
                    let app = app_for_save.clone();
                    ghost("Save", Icon::Save).on_click(move || app.save())
                }))
                .child(div().child_when(present_visible, move |_, _| {
                    let app = app_for_present.clone();
                    ghost("Present", Icon::Presentation).on_click(move || app.present(0)).tooltip("Present from the first slide (F5)")
                }))
                .child(div().child_when(find_visible, move |_, _| {
                    let app = app_for_find.clone();
                    ghost("Find", Icon::Search).on_click(move || app.pdf.open_find())
                }))
                .child(row().grow().min_w(0.).justify_center().items_center().gap(6.).child(title).child(dot)),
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

fn recent_row(app: &App, path: PathBuf, opened: u64) -> View {
    let name = path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let folder = path.parent().unwrap_or(&path).display().to_string();
    let glyph = Format::of(&path).map_or(Icon::File, Format::icon);
    let target = path.clone();
    let app = app.clone();
    button()
        .child(
            row()
                .w_full()
                .items_center()
                .gap(12.)
                .child(div().text_color(theme::muted()).child(icon(glyph, 18.)))
                .child(
                    column()
                        .grow()
                        .min_w(0.)
                        .gap(2.)
                        .child(text(name).text_size(14.).text_color(theme::ink()).truncate())
                        .child(text(folder.clone()).text_size(12.).text_color(theme::muted()).truncate().tooltip(folder)),
                )
                .child(text(when(opened)).text_size(12.).text_color(theme::muted())),
        )
        .w_full()
        .px(12.)
        .py(10.)
        .rounded(6.)
        .bg(rgba(0))
        .border(0.)
        .hover(|s| s.bg(theme::hover()))
        .active(|s| s.bg(theme::press()))
        .on_click(move || app.open(target.clone()))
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
                .child(text("Excel, Word, PowerPoint or PDF").text_size(13.).text_color(theme::muted())),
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
    let fx = div().w(72.).h_full().child(switch(editing, move |on, _| {
        if on {
            let (cancel, confirm) = (fx_app.clone(), fx_app.clone());
            row()
                .w_full()
                .h_full()
                .items_center()
                .justify_center()
                .gap(2.)
                .child(icon_button("Cancel edit", Icon::Close, 24., move || cancel.cancel_edit()))
                .child(icon_button("Confirm edit", Icon::Check, 24., move || confirm.commit_edit(None)).text_color(theme::accent()))
        } else {
            row().w_full().h_full().items_center().justify_center().child(text("fx").text_size(13.).text_color(theme::muted()))
        }
    }));
    let input = text_input("Cell contents", app.input.clone())
        .grow()
        .h_full()
        .px(4.)
        .bg(rgba(0))
        .border(0.)
        .font_family("Calibri")
        .text_size(14.67)
        .text_color(theme::ink())
        .on_event(editor_keys(app));
    column()
        .w_full()
        .child(
            row()
                .w_full()
                .h(32.)
                .bg(theme::paper())
                .items_center()
                .child(row().w(84.).h_full().items_center().px(12.).child(name))
                .child(div().w(1.).h_full().bg(theme::hairline()))
                .child(fx)
                .child(input),
        )
        .child(div().w_full().h(1.).bg(theme::hairline()))
}

fn sheet_tab(app: &App, index: u32, name: String) -> View {
    let active = {
        let sheet = app.sheet.clone();
        move || sheet.get() == index
    };
    let (weight, bar) = (active.clone(), active.clone());
    let pick = app.clone();
    button()
        .child(
            column()
                .h_full()
                .child(
                    row().grow().items_center().px(14.).child(text(name).text_size(13.).reactive_style(move || {
                        if weight() {
                            Styles::new().font_weight(600).text_color(theme::ink())
                        } else {
                            Styles::new().font_weight(400).text_color(theme::muted())
                        }
                    })),
                )
                .child(div().w_full().h(2.).reactive_style(move || if bar() { Styles::new().bg(theme::accent()) } else { Styles::new().bg(rgba(0)) })),
        )
        .h_full()
        .p(0.)
        .rounded(0.)
        .border(0.)
        .reactive_style(move || if active() { Styles::new().bg(theme::paper()) } else { Styles::new().bg(rgba(0)) })
        .hover(|s| s.bg(theme::hover()))
        .on_click(move || pick.select_sheet(index))
}

fn tab_strip(tabs: View) -> View {
    component(move |cx| {
        let offset = cx.state(0_f32);
        let wheel = offset.clone();
        scroll_x(offset).h_full().grow().min_w(0.).child(tabs.flex_row().h_full()).on_event(move |e| {
            if let InputEvent::Scroll { delta_x, delta_y, .. } = e.event
                && delta_x == 0.
            {
                wheel.set((wheel.get() + delta_y).max(0.));
            }
        })
    })
}

fn bottom_bar(app: &App) -> View {
    let tabs = {
        let (tabs, tab_app) = (app.tabs.clone(), app.clone());
        keyed(
            move || tabs.get(),
            move |(i, name), _| sheet_tab(&tab_app, i, name),
        )
    };
    let notice = {
        let notice = app.notice.clone();
        move || notice.get()
    };
    column()
        .w_full()
        .child(div().w_full().h(1.).bg(theme::hairline()))
        .child(
            row()
                .w_full()
                .h(36.)
                .bg(theme::chrome())
                .items_center()
                .pr(9.)
                .child(tab_strip(tabs))
                .child_when(notice, |message, _| text(message).text_size(12.).text_color(theme::danger()).truncate().px(16.))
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
        .child(toolbar(app))
        .child(formula_bar(app))
        .child(div().grow().min_h(0.).w_full().child(grid(app, themes)))
        .child(bottom_bar(app))
}

fn shortcuts(app: &App) -> impl FnMut(&mut zgx::input::EventContext) + 'static {
    let app = app.clone();
    move |e| {
        if let InputEvent::FilesDrop { paths, .. } = &e.event {
            if let Some(path) = paths.first() {
                app.open(path.clone());
            }
            return;
        }
        let InputEvent::KeyDown { key, modifiers, .. } = &e.event else { return };
        let slides = app.page.get() == Page::Viewer(Format::Pptx);
        if slides && crate::pptx::view::keys(&app, key, modifiers) {
            e.prevent_default();
            e.stop_propagation();
            return;
        }
        if !modifiers.control {
            return;
        }
        let viewer = app.page.get() == Page::Viewer(Format::Xlsx);
        let pdf = app.page.get() == Page::Viewer(Format::Pdf);
        let document = app.page.get() == Page::Viewer(Format::Docx);
        let editing = app.editing.get();
        let character = match key {
            Key::Character(c) => c.to_lowercase(),
            _ => String::new(),
        };
        let handled = match (key, character.as_str()) {
            (_, "o") => { app.choose_file(); true }
            (_, "f") if pdf => { app.pdf.open_find(); true }
            (_, "c") if pdf && app.pdf.selection.get().is_some() => { app.copy_pdf_selection(); true }
            (_, "=" | "+") if pdf => { app.pdf.set_zoom(step(app.pdf.zoom(), true), None); true }
            (_, "-") if pdf => { app.pdf.set_zoom(step(app.pdf.zoom(), false), None); true }
            (_, "0") if pdf => { app.pdf.set_zoom(1., None); true }
            (_, "s") if viewer && modifiers.shift => { app.save_as(); true }
            (_, "s") if viewer => { app.save(); true }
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

pub fn root(app: &App, themes: Rc<Themes>) -> View {
    let page = {
        let page = app.page.clone();
        move || page.get()
    };
    let body_app = app.clone();
    let banner_app = app.clone();
    let viewer_problem = {
        let (problem, page) = (app.problem.clone(), app.page.clone());
        move || problem.get().filter(|_| matches!(page.get(), Page::Viewer(_)))
    };
    let platform_nodes = app.nodes.clone();
    let not_presenting = {
        let presenting = app.presenting.clone();
        move || (!presenting.get()).then_some(())
    };
    let bar_app = app.clone();
    column()
        .w_full()
        .h_full()
        .bg(theme::paper())
        .font_family("Segoe UI")
        .takes_unfocused_keys()
        .on_event(shortcuts(app))
        .child(component(move |cx| {
            platform_nodes.borrow_mut().platform = cx.try_service::<PlatformService>();
            div()
        }))
        .child(div().w_full().child_when(not_presenting, move |_, _| title_bar(&bar_app)))
        .child(div().w_full().child_when(viewer_problem, move |p, _| div().w_full().p(8.).bg(theme::chrome()).child(banner(&banner_app, p))))
        .child(div().grow().min_h(0.).w_full().child(switch(page, move |page, _| match page {
            Page::Start => start(&body_app),
            Page::Loading => loading(&body_app),
            Page::Viewer(Format::Xlsx) => viewer(&body_app, themes.clone()),
            Page::Viewer(Format::Pptx) => crate::pptx::view::viewer(&body_app, themes.clone()),
            Page::Viewer(Format::Pdf) => pdf::view::viewer(&body_app.pdf, themes.clone()),
            Page::Viewer(Format::Docx) => docx::view::viewer(&body_app, themes.clone()),
        })))
}
