#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod controls;
mod docx {
    #[cfg_attr(not(test), expect(dead_code, reason = "edits and flushes are unused until typing (W7)"))]
    pub mod engine;
    pub mod host;
    pub mod pages;
    pub mod paint;
    pub mod render;
    #[cfg(test)]
    mod sample;
    #[cfg_attr(not(test), expect(dead_code, reason = "the Word save for W2, unused until Save is wired in"))]
    pub mod save;
    pub mod view;
}
mod format;
mod icons;
mod markdown;
mod pdf;
mod recent;
mod register;
mod theme;
mod pptx {
    pub mod deck;
    pub mod paint;
    pub mod view;
}
mod ui;
mod update;
mod xlsx {
    pub mod clipboard;
    pub mod entry;
    pub mod find;
    pub mod format;
    pub mod formula;
    pub mod freeze;
    pub mod geometry;
    pub mod grid;
    pub mod html;
    pub mod keys;
    pub mod menus;
    pub mod merge;
    pub mod paint;
    pub mod panes;
    pub mod point;
    pub mod resize;
    pub mod scrollbars;
    pub mod sheets;
    pub mod structure;
    pub mod toolbar;
}

use std::path::PathBuf;

use zgx_desktop::{Application, Titlebar, WindowOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let first = std::env::args_os().nth(1);
    if first.as_deref() == Some("--unregister".as_ref()) {
        if let Err(e) = register::unregister() {
            eprintln!("Couldn't remove Offlet from Open with: {e}");
        }
        return Ok(());
    }
    if let Err(e) = register::register() {
        eprintln!("Couldn't add Offlet to Open with: {e}");
    }
    let path = first.map(PathBuf::from);

    Application::new()
        .window(WindowOptions {
            title: "Offlet".into(),
            width: 1280.,
            height: 800.,
            min_size: Some((640., 400.)),
            titlebar: Titlebar::Inset,
            caption_height: Some(40.),
            ..Default::default()
        })
        .run(move |cx| {
            theme::install(cx.ui.theme());
            let app = app::App::new(&cx.ui, cx.window.clone(), cx.window_info.clone(), cx.dialogs.clone(), cx.tasks.clone());
            cx.on_close_requested({
                let app = app.clone();
                move || app.ask_before_close()
            });
            cx.render(ui::root(&app, cx.ui.theme().clone()));
            if let Some(path) = path.clone() {
                app.open(path);
            }
            app.check_for_update();
        })
}
