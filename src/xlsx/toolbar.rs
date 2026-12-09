use betteroffice_xlsx::{
    BorderPreset, HorizontalAlignment, NumberFormatKind, NumberFormatMutation, StylePatch, StyleProperty, TextWrapping,
    VerticalAlignment,
};
use zgx::compose::prelude::*;
use zgx::reactive::Signal;
use zgx::scene::Color;
use zgx::theme::Themed;

use super::format::Formatting;
use super::freeze::Freeze;
use super::merge::Merge;
use crate::app::App;
use crate::controls::{button, menu_item};
use crate::icons::{Icon, icon};
use crate::theme;
use crate::toolbar::{FONTS, SIZES, SWATCHES, color_picker, divider, picker, select_trigger, tool};

const NUMBER_FORMATS: [(&str, NumberFormatKind); 5] = [
    ("General", NumberFormatKind::Automatic),
    ("Number", NumberFormatKind::Number),
    ("Currency", NumberFormatKind::Currency),
    ("Percent", NumberFormatKind::Percent),
    ("Date", NumberFormatKind::Date),
];

fn mutation(kind: NumberFormatKind) -> NumberFormatMutation {
    match kind {
        NumberFormatKind::Number => NumberFormatMutation::Number,
        NumberFormatKind::Currency => NumberFormatMutation::Currency,
        NumberFormatKind::Percent => NumberFormatMutation::Percent,
        NumberFormatKind::Date => NumberFormatMutation::Date,
        _ => NumberFormatMutation::Automatic,
    }
}

fn kind_label(kind: Option<NumberFormatKind>) -> &'static str {
    match kind {
        None => "",
        Some(NumberFormatKind::Automatic) => "General",
        Some(NumberFormatKind::PlainText) => "Text",
        Some(NumberFormatKind::Number) => "Number",
        Some(NumberFormatKind::Percent) => "Percent",
        Some(NumberFormatKind::Scientific) => "Scientific",
        Some(NumberFormatKind::Currency) => "Currency",
        Some(NumberFormatKind::Date) => "Date",
        Some(NumberFormatKind::Time) => "Time",
        Some(NumberFormatKind::Custom) => "Custom",
    }
}

fn font_picker(app: &App, fmt: &Signal<Formatting>) -> View {
    let shown = fmt.clone();
    let trigger = select_trigger(132., move || shown.with(|f| f.shared.font_family.clone().unwrap_or_default()));
    let items = FONTS
        .iter()
        .map(|&name| {
            let (app, fmt) = (app.clone(), fmt.clone());
            menu_item(name)
                .menu_checked_when(move || fmt.with(|f| f.shared.font_family.as_deref() == Some(name)))
                .menu_radio()
                .on_click(move || app.patch_style(StylePatch { font_family: Some(name.into()), ..Default::default() }))
        })
        .collect();
    picker("Font", trigger, items)
}

fn size_picker(app: &App, fmt: &Signal<Formatting>) -> View {
    let shown = fmt.clone();
    let trigger = select_trigger(60., move || shown.with(|f| f.shared.font_size.map(|s| s.to_string()).unwrap_or_default()));
    let items = SIZES
        .iter()
        .map(|&size| {
            let (app, fmt) = (app.clone(), fmt.clone());
            menu_item(size.to_string())
                .menu_checked_when(move || fmt.with(|f| f.shared.font_size == Some(size)))
                .menu_radio()
                .on_click(move || app.patch_style(StylePatch { font_size: Some(size), ..Default::default() }))
        })
        .collect();
    picker("Font size", trigger, items)
}

fn number_picker(app: &App, fmt: &Signal<Formatting>) -> View {
    let shown = fmt.clone();
    let trigger = select_trigger(104., move || shown.with(|f| kind_label(f.shared.number_format).to_string()));
    let items = NUMBER_FORMATS
        .iter()
        .map(|&(name, kind)| {
            let (app, fmt) = (app.clone(), fmt.clone());
            menu_item(name)
                .menu_checked_when(move || fmt.with(|f| f.shared.number_format == Some(kind)))
                .menu_radio()
                .on_click(move || app.set_number_format(mutation(kind)))
        })
        .collect();
    picker("Number format", trigger, items)
}

fn border_picker(app: &App) -> View {
    let entries = [
        ("All borders", BorderPreset::All),
        ("Outside borders", BorderPreset::Outer),
        ("Inside borders", BorderPreset::Inner),
        ("Top border", BorderPreset::Top),
        ("Bottom border", BorderPreset::Bottom),
        ("Left border", BorderPreset::Left),
        ("Right border", BorderPreset::Right),
        ("No border", BorderPreset::None),
    ];
    let items = entries
        .into_iter()
        .map(|(name, preset)| {
            let app = app.clone();
            menu_item(name).on_click(move || app.set_borders(preset))
        })
        .collect();
    let trigger = button()
        .child(
            row()
                .items_center()
                .justify_center()
                .gap(2.)
                .h_full()
                .text_color(theme::ink())
                .child(icon(Icon::Borders, 16.))
                .child(div().text_color(theme::muted()).child(icon(Icon::ChevronDown, 12.))),
        )
        .h(28.)
        .px(6.)
        .rounded(4.)
        .bg(rgba(0))
        .border(0.)
        .hover(|s| s.bg(theme::hover()))
        .active(|s| s.bg(theme::press()));
    picker("Borders", trigger, items)
}

fn merge_tools(app: &App, fmt: &Signal<Formatting>) -> View {
    let merged = {
        let fmt = fmt.clone();
        move || fmt.with(|f| f.merged)
    };
    let main = {
        let (app, fmt) = (app.clone(), fmt.clone());
        tool("Merge & centre", Icon::Merge, merged, move || {
            if fmt.with_untracked(|f| f.merged) {
                app.unmerge();
            } else {
                app.merge(Merge::Centre);
            }
        })
    };
    let item = |label: &str, act: fn(&App)| {
        let app = app.clone();
        menu_item(label).on_click(move || act(&app))
    };
    let trigger = button()
        .child(div().text_color(theme::muted()).child(icon(Icon::ChevronDown, 12.)))
        .w(16.)
        .h(28.)
        .p(0.)
        .rounded(4.)
        .bg(rgba(0))
        .border(0.)
        .hover(|s| s.bg(theme::hover()))
        .active(|s| s.bg(theme::press()));
    let items = vec![
        item("Merge & centre", |app| app.merge(Merge::Centre)),
        item("Merge across", |app| app.merge(Merge::Across)),
        item("Merge cells", |app| app.merge(Merge::Cells)),
        item("Unmerge cells", App::unmerge),
    ];
    row().items_center().child(main).child(picker("Merge options", trigger, items))
}

fn freeze_menu(app: &App) -> View {
    let app = app.clone();
    component(move |cx| {
        let frozen = cx.state(false);
        let effect = {
            let (app, frozen) = (app.clone(), frozen.clone());
            cx.runtime().effect(move || {
                app.revision.get();
                app.sheet.get();
                let now = app.frozen();
                if frozen.with_untracked(|f| *f != now) {
                    frozen.set(now);
                }
            })
        };
        cx.retain(effect);
        let item = |label: &str, how: Freeze| {
            let app = app.clone();
            menu_item(label).on_click(move || app.freeze(how))
        };
        let lit = frozen.clone();
        let trigger = button()
            .child(
                row()
                    .items_center()
                    .gap(2.)
                    .h_full()
                    .child(div().child(icon(Icon::Snowflake, 16.)).reactive_style(move || {
                        Styles::new().text_color(if frozen.get() { theme::accent() } else { theme::ink() })
                    }))
                    .child(div().text_color(theme::muted()).child(icon(Icon::ChevronDown, 12.))),
            )
            .h(28.)
            .px(6.)
            .rounded(4.)
            .border(0.)
            .reactive_style(move || {
                let bg: Themed<Color> = if lit.get() { theme::accent_soft().into() } else { rgba(0).into() };
                Styles::new().bg(bg)
            })
            .hover(|s| s.bg(theme::hover()))
            .active(|s| s.bg(theme::press()));
        let items = vec![
            item("Freeze panes", Freeze::Selection),
            item("Freeze top row", Freeze::TopRow),
            item("Freeze first column", Freeze::FirstColumn),
            item("Unfreeze panes", Freeze::Off),
        ];
        menu("Freeze panes", cx.state(false), trigger.tooltip("Freeze panes")).children(items)
    })
}

pub fn toolbar(app: &App) -> View {
    let app = app.clone();
    component(move |cx| {
        let fmt = cx.state(Formatting::default());
        let effect = {
            let (app, fmt) = (app.clone(), fmt.clone());
            cx.runtime().effect(move || {
                app.revision.get();
                let now = app.formatting();
                if fmt.with_untracked(|f| *f != now) {
                    fmt.set(now);
                }
            })
        };
        cx.retain(effect);

        let flag = |read: fn(&Formatting) -> bool| {
            let fmt = fmt.clone();
            move || fmt.with(read)
        };
        let toggle = |property: StyleProperty| {
            let app = app.clone();
            move || app.toggle(property)
        };
        let underline = {
            let app = app.clone();
            move || app.toggle_underline()
        };
        let align = |label: &str, glyph: Icon, value: HorizontalAlignment| {
            let (app, fmt) = (app.clone(), fmt.clone());
            let on = move || fmt.with(|f| f.horizontal == Some(value));
            tool(label, glyph, on, move || app.patch_style(StylePatch { horizontal_alignment: Some(value), ..Default::default() }))
        };
        let valign = |label: &str, glyph: Icon, value: VerticalAlignment| {
            let (app, fmt) = (app.clone(), fmt.clone());
            let on = move || fmt.with(|f| f.shared.vertical_alignment == Some(value));
            tool(label, glyph, on, move || app.patch_style(StylePatch { vertical_alignment: Some(value), ..Default::default() }))
        };
        let wrap = {
            let (app, shown, next) = (app.clone(), fmt.clone(), fmt.clone());
            let on = move || shown.with(|f| f.shared.text_wrapping == Some(TextWrapping::Wrap));
            tool("Wrap text", Icon::WrapText, on, move || {
                let wrapped = next.with_untracked(|f| f.shared.text_wrapping == Some(TextWrapping::Wrap));
                let value = if wrapped { TextWrapping::Overflow } else { TextWrapping::Wrap };
                app.patch_style(StylePatch { text_wrapping: Some(value), ..Default::default() })
            })
        };
        let text_color = {
            let app = app.clone();
            let fmt = fmt.clone();
            color_picker("Text colour", Icon::Baseline, "Automatic", SWATCHES, move || fmt.with(|f| f.shared.text_color.clone()), move |c| app.set_text_color(c))
        };
        let fill_color = {
            let app = app.clone();
            let fmt = fmt.clone();
            color_picker("Fill colour", Icon::PaintBucket, "No fill", SWATCHES, move || fmt.with(|f| f.shared.fill_color.clone()), move |c| app.set_fill_color(c))
        };

        column()
            .w_full()
            .child(
                row()
                    .w_full()
                    .h(40.)
                    .bg(theme::chrome())
                    .items_center()
                    .px(4.)
                    .gap(2.)
                    .child(font_picker(&app, &fmt))
                    .child(div().w(4.))
                    .child(size_picker(&app, &fmt))
                    .child(divider())
                    .child(tool("Bold (Ctrl+B)", Icon::Bold, flag(|f| f.shared.bold == Some(true)), toggle(StyleProperty::Bold)))
                    .child(tool("Italic (Ctrl+I)", Icon::Italic, flag(|f| f.shared.italic == Some(true)), toggle(StyleProperty::Italic)))
                    .child(tool("Underline (Ctrl+U)", Icon::Underline, flag(|f| f.underline), underline))
                    .child(tool("Strikethrough (Ctrl+5)", Icon::Strikethrough, flag(|f| f.shared.strikethrough == Some(true)), toggle(StyleProperty::Strikethrough)))
                    .child(divider())
                    .child(text_color)
                    .child(fill_color)
                    .child(border_picker(&app))
                    .child(divider())
                    .child(align("Align left", Icon::AlignLeft, HorizontalAlignment::Left))
                    .child(align("Centre", Icon::AlignCenter, HorizontalAlignment::Center))
                    .child(align("Align right", Icon::AlignRight, HorizontalAlignment::Right))
                    .child(divider())
                    .child(valign("Top", Icon::AlignTop, VerticalAlignment::Top))
                    .child(valign("Middle", Icon::AlignMiddle, VerticalAlignment::Middle))
                    .child(valign("Bottom", Icon::AlignBottom, VerticalAlignment::Bottom))
                    .child(wrap)
                    .child(merge_tools(&app, &fmt))
                    .child(divider())
                    .child(number_picker(&app, &fmt))
                    .child(divider())
                    .child(freeze_menu(&app)),
            )
            .child(div().w_full().h(1.).bg(theme::hairline()))
    })
}
