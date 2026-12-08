use zgx::compose::prelude::*;
use zgx::scene::Color;
use zgx::theme::{Theme, Themes, TokenId, token};

pub const LIGHT_NAME: &str = "offlet-light";
pub const DARK_NAME: &str = "offlet-dark";

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub paper: u32,
    pub chrome: u32,
    pub hairline: u32,
    pub header_cell: u32,
    pub header_cell_active: u32,
    pub ink: u32,
    pub muted: u32,
    pub accent: u32,
    pub accent_soft: u32,
    pub on_accent: u32,
    pub unsaved: u32,
    pub danger: u32,
    pub danger_soft: u32,
    pub hover: u32,
    pub press: u32,
    pub backdrop: u32,
}

pub const LIGHT: Palette = Palette {
    paper: 0xFFFFFF,
    chrome: 0xF6F7F9,
    hairline: 0xE3E5E9,
    header_cell: 0xF1F2F4,
    header_cell_active: 0xDDE6FA,
    ink: 0x1B1F24,
    muted: 0x5F6670,
    accent: 0x2E52DB,
    accent_soft: 0xEAF0FD,
    on_accent: 0xFFFFFF,
    unsaved: 0xC2410C,
    danger: 0xB42318,
    danger_soft: 0xFEF3F2,
    hover: 0xE9EBEF,
    press: 0xDEE1E6,
    backdrop: 0xE4E6EA,
};

pub const DARK: Palette = Palette {
    paper: 0x1E1F22,
    chrome: 0x26282C,
    hairline: 0x3A3D42,
    header_cell: 0x2B2D31,
    header_cell_active: 0x243047,
    ink: 0xE8EAED,
    muted: 0xB4BAC2,
    accent: 0x7096FF,
    accent_soft: 0x24324F,
    on_accent: 0x0F1420,
    unsaved: 0xFB923C,
    danger: 0xF97066,
    danger_soft: 0x3A1F1D,
    hover: 0x313338,
    press: 0x3A3D42,
    backdrop: 0x141517,
};

pub fn color(value: u32) -> Color {
    rgb(value)
}

fn json(p: &Palette, name: &str, kind: &str) -> String {
    let h = |v: u32| format!("\"#{v:06X}\"");
    format!(
        r#"{{
  "name": "{name}", "type": "{kind}", "extends": "zgx-{kind}",
  "tokens": {{
    "background": {paper}, "surface.base": {paper}, "surface.raised": {paper}, "surface.overlay": {paper},
    "text.primary": {ink}, "text.secondary": {muted}, "border": {hairline}, "border.subtle": {hairline},
    "accent": {accent}, "accent.text": {on_accent}, "danger": {danger}, "focus.ring": {accent},
    "input.bg": {paper}, "font.sans": "Segoe UI",
    "offlet.paper": {paper}, "offlet.chrome": {chrome}, "offlet.hairline": {hairline},
    "offlet.ink": {ink}, "offlet.muted": {muted}, "offlet.accent": {accent}, "offlet.accent-soft": {accent_soft},
    "offlet.on-accent": {on_accent},
    "offlet.unsaved": {unsaved}, "offlet.danger": {danger}, "offlet.danger-soft": {danger_soft},
    "offlet.hover": {hover}, "offlet.press": {press}
  }}
}}"#,
        paper = h(p.paper),
        chrome = h(p.chrome),
        hairline = h(p.hairline),
        ink = h(p.ink),
        muted = h(p.muted),
        accent = h(p.accent),
        accent_soft = h(p.accent_soft),
        on_accent = h(p.on_accent),
        unsaved = h(p.unsaved),
        danger = h(p.danger),
        danger_soft = h(p.danger_soft),
        hover = h(p.hover),
        press = h(p.press),
    )
}

pub fn install(themes: &Themes) {
    for (palette, name, kind) in [(LIGHT, LIGHT_NAME, "light"), (DARK, DARK_NAME, "dark")] {
        match Theme::from_json(&json(&palette, name, kind)) {
            Ok(theme) => themes.register(theme),
            Err(e) => eprintln!("theme {name}: {e:?}"),
        }
    }
    themes.follow_system(Some((DARK_NAME, LIGHT_NAME)));
}

pub fn current(themes: &Themes) -> Palette {
    if &*themes.current() == DARK_NAME { DARK } else { LIGHT }
}

pub fn paper() -> TokenId { token("offlet.paper") }
pub fn chrome() -> TokenId { token("offlet.chrome") }
pub fn hairline() -> TokenId { token("offlet.hairline") }
pub fn ink() -> TokenId { token("offlet.ink") }
pub fn muted() -> TokenId { token("offlet.muted") }
pub fn accent() -> TokenId { token("offlet.accent") }
pub fn accent_soft() -> TokenId { token("offlet.accent-soft") }
pub fn on_accent() -> TokenId { token("offlet.on-accent") }
pub fn unsaved() -> TokenId { token("offlet.unsaved") }
pub fn danger() -> TokenId { token("offlet.danger") }
pub fn danger_soft() -> TokenId { token("offlet.danger-soft") }
pub fn hover() -> TokenId { token("offlet.hover") }
pub fn press() -> TokenId { token("offlet.press") }
