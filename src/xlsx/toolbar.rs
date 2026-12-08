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
use super::paint::hex;
use crate::app::App;
use crate::controls::{button, menu_item};
use crate::icons::{Icon, icon};
use crate::theme;

const FONTS: [&str; 12] = [
    "Aptos", "Arial", "Calibri", "Cambria", "Consolas", "Courier New", "Georgia", "Segoe UI", "Tahoma", "Times New Roman",
    "Trebuchet MS", "Verdana",
];
const SIZES: [f64; 16] = [8., 9., 10., 11., 12., 14., 16., 18., 20., 22., 24., 28., 36., 48., 60., 72.];
const SWATCHES: [[&str; 10]; 5] = [
    ["#000000", "#434343", "#666666", "#999999", "#b7b7b7", "#cccccc", "#d9d9d9", "#efefef", "#f3f3f3", "#ffffff"],
    ["#980000", "#ff0000", "#ff9900", "#ffff00", "#00ff00", "#00ffff", "#4a86e8", "#0000ff", "#9900ff", "#ff00ff"],
    ["#f4cccc", "#fce5cd", "#fff2cc", "#d9ead3", "#d0e0e3", "#c9daf8", "#cfe2f3", "#d9d2e9", "#ead1dc", "#e6b8af"],
    ["#ea9999", "#f9cb9c", "#ffe599", "#b6d7a8", "#a2c4c9", "#a4c2f4", "#9fc5e8", "#b4a7d6", "#d5a6bd", "#dd7e6b"],
    ["#cc0000", "#e69138", "#f1c232", "#6aa84f", "#45818e", "#3c78d8", "#3d85c6", "#674ea7", "#a64d79", "#a61c00"],
];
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

fn divider() -> View {
    div().w(1.).h(20.).mx(4.).bg(theme::hairline())
}

fn tool(label: &str, glyph: Icon, on: impl Fn() -> bool + 'static, act: impl Fn() + 'static) -> View {
    let lit = std::rc::Rc::new(on);
    let (fill, ink) = (lit.clone(), lit);
    button()
        .child(row().items_center().justify_center().w_full().h_full().child(icon(glyph, 16.)).reactive_style(move || {
            Styles::new().text_color(if ink() { theme::accent() } else { theme::ink() })
        }))
        .w(28.)
        .h(28.)
        .p(0.)
        .rounded(4.)
        .border(0.)
        .reactive_style(move || {
            let bg: Themed<Color> = if fill() { theme::accent_soft().into() } else { rgba(0).into() };
            Styles::new().bg(bg)
        })
        .hover(|s| s.bg(theme::hover()))
        .active(|s| s.bg(theme::press()))
        .on_click(act)
        .tooltip(label)
}

fn select_trigger(width: f32, value: impl FnMut() -> String + 'static) -> View {
    button()
        .child(
            row()
                .w_full()
                .items_center()
                .gap(4.)
                .child(text_signal(value).text_size(13.).text_color(theme::ink()).grow().min_w(0.).truncate())
                .child(div().text_color(theme::muted()).child(icon(Icon::ChevronDown, 14.))),
        )
        .w(width)
        .h(28.)
        .px(8.)
        .rounded(4.)
        .bg(theme::paper())
        .border(1.)
        .border_color(theme::hairline())
        .hover(|s| s.bg(theme::hover()))
}

fn picker(label: &'static str, trigger: View, items: Vec<View>) -> View {
    component(move |cx| menu(label, cx.state(false), trigger.tooltip(label)).children(items))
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

fn swatch(color: &'static str, picked: impl Fn() -> bool + 'static, choose: impl Fn() + 'static) -> View {
    button()
        .w(18.)
        .h(18.)
        .p(0.)
        .rounded(3.)
        .bg(hex(color).unwrap_or(rgb(0)))
        .border(1.)
        .reactive_style(move || {
            if picked() { Styles::new().border(2.).border_color(theme::accent()) } else { Styles::new().border(1.).border_color(theme::hairline()) }
        })
        .on_click(choose)
        .tooltip(color.to_uppercase())
}

fn color_picker(
    label: &'static str,
    glyph: Icon,
    reset: &'static str,
    current: impl Fn(&Formatting) -> Option<String> + Clone + 'static,
    fmt: &Signal<Formatting>,
    apply: impl Fn(Option<&str>) + Clone + 'static,
) -> View {
    let fmt = fmt.clone();
    component(move |cx| color_panel(label, glyph, reset, current, &fmt, apply, cx.state(false)))
}

fn color_panel(
    label: &'static str,
    glyph: Icon,
    reset: &'static str,
    current: impl Fn(&Formatting) -> Option<String> + Clone + 'static,
    fmt: &Signal<Formatting>,
    apply: impl Fn(Option<&str>) + Clone + 'static,
    open: Signal<bool>,
) -> View {
    let bar = {
        let (fmt, current) = (fmt.clone(), current.clone());
        div().w(16.).h(3.).rounded(1.).border(1.).border_color(theme::hairline()).reactive_style(move || {
            let color = fmt.with(|f| current(f)).and_then(|c| hex(&c));
            Styles::new().bg(color.unwrap_or(rgba(0)))
        })
    };
    let trigger = {
        let open = open.clone();
        button()
            .child(
                row()
                    .items_center()
                    .gap(2.)
                    .h_full()
                    .child(column().items_center().gap(1.).text_color(theme::ink()).child(icon(glyph, 14.)).child(bar))
                    .child(div().text_color(theme::muted()).child(icon(Icon::ChevronDown, 12.))),
            )
            .h(28.)
            .px(6.)
            .rounded(4.)
            .bg(rgba(0))
            .border(0.)
            .hover(|s| s.bg(theme::hover()))
            .active(|s| s.bg(theme::press()))
            .on_click(move || {
                open.set(!open.get());
            })
            .tooltip(label)
    };
    let grid = column().gap(4.).children(SWATCHES.iter().map(|line| {
        row().gap(4.).children(line.iter().map(|&color| {
            let (fmt, current, apply, open) = (fmt.clone(), current.clone(), apply.clone(), open.clone());
            swatch(color, move || fmt.with(|f| current(f).as_deref() == Some(color)), move || {
                open.set(false);
                apply(Some(color));
            })
        }))
    }));
    let reset = {
        let (apply, open) = (apply.clone(), open.clone());
        button()
            .child(text(reset).text_size(13.).text_color(theme::ink()))
            .w_full()
            .px(8.)
            .py(6.)
            .rounded(4.)
            .bg(rgba(0))
            .border(0.)
            .hover(|s| s.bg(theme::hover()))
            .active(|s| s.bg(theme::press()))
            .on_click(move || {
                open.set(false);
                apply(None);
            })
    };
    popover(label, open, trigger)
        .p(8.)
        .gap(6.)
        .rounded(6.)
        .bg(theme::paper())
        .border(1.)
        .border_color(theme::hairline())
        .child(reset)
        .child(grid)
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
            color_picker("Text colour", Icon::Baseline, "Automatic", |f: &Formatting| f.shared.text_color.clone(), &fmt, move |c| app.set_text_color(c))
        };
        let fill_color = {
            let app = app.clone();
            color_picker("Fill colour", Icon::PaintBucket, "No fill", |f: &Formatting| f.shared.fill_color.clone(), &fmt, move |c| app.set_fill_color(c))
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
