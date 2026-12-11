#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod controls;
mod docx {
    pub mod clipboard;
    pub mod engine;
    pub mod find;
    pub mod host;
    pub mod pages;
    pub mod paint;
    pub mod render;
    #[cfg(test)]
    mod sample;
    pub mod save;
    pub mod toolbar;
    pub mod view;
}
mod format;
mod icons;
mod markdown;
mod pdf;
mod recent;
mod register;
mod tabs;
mod theme;
mod toolbar;
mod pptx {
    pub mod deck;
    pub mod paint;
    pub mod view;
}
mod ui;
mod update;
mod xlsx {
    pub mod clipboard;
    pub mod csv;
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

use std::cell::RefCell;
use std::rc::Rc;

use zgx_desktop::{Application, ApplicationEvent, Titlebar, WindowOptions};

use crate::tabs::Workspace;

enum Launches {
    Early(Vec<ApplicationEvent>),
    Ready(Box<Workspace>),
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    match args.next() {
        Some(flag) if flag == "--unregister" => {
            if let Err(e) = register::unregister() {
                eprintln!("Couldn't remove Offlet from Open with: {e}");
            }
            return Ok(());
        }
        Some(flag) if flag == "--after" => {
            if let Some(pid) = args.next().and_then(|pid| pid.to_str()?.parse().ok()) {
                wait_for_exit(pid);
            }
        }
        _ => {}
    }
    if let Err(e) = register::register() {
        eprintln!("Couldn't add Offlet to Open with: {e}");
    }

    let launches = Rc::new(RefCell::new(Launches::Early(Vec::new())));
    let heard = launches.clone();
    Application::new()
        .application_id("Offlet.App")?
        .on_application_event(move |event, _| {
            let mut launches = heard.borrow_mut();
            match &mut *launches {
                Launches::Early(events) => events.push(event),
                Launches::Ready(workspace) => {
                    let workspace = (**workspace).clone();
                    drop(launches);
                    workspace.launched(event);
                }
            }
        })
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
            let workspace = Workspace::new(&cx.ui.runtime, cx.window.clone(), cx.window_info.clone(), cx.dialogs.clone(), cx.tasks.clone());
            cx.on_close_requested({
                let workspace = workspace.clone();
                move || workspace.ask_before_close()
            });
            cx.render(ui::root(&workspace, cx.ui.theme().clone()));
            let early = std::mem::replace(&mut *launches.borrow_mut(), Launches::Ready(Box::new(workspace.clone())));
            if let Launches::Early(events) = early {
                for event in events {
                    workspace.launched(event);
                }
            }
            workspace.active().check_for_update();
        })
}

fn wait_for_exit(pid: u32) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};

    unsafe {
        let process = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if !process.is_null() {
            WaitForSingleObject(process, 10_000);
            CloseHandle(process);
        }
    }
}
