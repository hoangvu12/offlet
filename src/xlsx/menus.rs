use zgx::compose::prelude::*;

use super::structure::{Axis, count_label};
use crate::app::App;
use crate::controls::menu_item;
use crate::theme;

fn item(app: &App, label: impl Into<String>, act: impl Fn(&App) + 'static) -> View {
    let app = app.clone();
    menu_item(label).on_click(move || act(&app))
}

fn separator() -> View {
    div().w_full().h(1.).my(4.).bg(theme::hairline())
}

fn insert_items(app: &App, axis: Axis) -> Vec<View> {
    let count = app.span(axis).1;
    let (before, after, noun) = match axis {
        Axis::Rows => ("above", "below", count_label(count, "row", "rows")),
        Axis::Cols => ("left", "right", count_label(count, "column", "columns")),
    };
    vec![
        item(app, format!("Insert {noun} {before}"), move |app| app.insert(axis, false)),
        item(app, format!("Insert {noun} {after}"), move |app| app.insert(axis, true)),
        item(app, format!("Delete {noun}"), move |app| app.delete(axis)),
    ]
}

pub fn grid_menu(app: &App, row: Option<u32>, col: Option<u32>) -> Vec<View> {
    match (row, col) {
        (Some(_), None) => insert_items(app, Axis::Rows),
        (None, Some(_)) => insert_items(app, Axis::Cols),
        (Some(_), Some(_)) => {
            let rows = count_label(app.span(Axis::Rows).1, "row", "rows");
            let cols = count_label(app.span(Axis::Cols).1, "column", "columns");
            vec![
                item(app, "Cut", |app| {
                    app.copy();
                    app.clear_selection();
                })
                .shortcut("Ctrl+X"),
                item(app, "Copy", App::copy).shortcut("Ctrl+C"),
                item(app, "Paste", App::paste).shortcut("Ctrl+V"),
                separator(),
                item(app, format!("Insert {rows} above"), |app| app.insert(Axis::Rows, false)),
                item(app, format!("Insert {cols} left"), |app| app.insert(Axis::Cols, false)),
                item(app, format!("Delete {rows}"), |app| app.delete(Axis::Rows)),
                item(app, format!("Delete {cols}"), |app| app.delete(Axis::Cols)),
            ]
        }
        (None, None) => Vec::new(),
    }
}
