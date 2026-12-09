use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use betteroffice_xlsx::{Align, DrawCmd, Rect as XRect};
use xlsx_render::wrap::{wrap_lines, wrapped_line_y, wrapped_lines_kept};
use xlsx_render::{GeometryPathCommand, paint_number_format};
use zgx::canvas::{CanvasText, FillRule, Path, Stroke, TextAnchor, TextBaseline};
use zgx::compose::prelude::*;
use zgx::scene::{Color, Rect};
use zgx::text_layout::{FontFamily, FontStyle};

const PX_PER_PT: f32 = 96.0 / 72.0;
const ASCENT: f32 = 0.86;
const LINE_ABOVE_BASELINE: f32 = 0.7;
const LINE_BELOW_BASELINE: f32 = 0.2;
const DASH: f32 = 3.;
const DASH_GAP: f32 = 2.;
const MEASURED_KEPT: usize = 50_000;

thread_local! {
    static MEASURED: RefCell<HashMap<u64, f32>> = RefCell::default();
}

pub fn hex(s: &str) -> Option<Color> {
    let digits = s.strip_prefix('#')?;
    let v = u32::from_str_radix(digits, 16).ok()?;
    match digits.len() {
        6 => Some(rgb(v)),
        8 => Some(rgba(v)),
        3 => {
            let (r, g, b) = ((v >> 8) & 0xf, (v >> 4) & 0xf, v & 0xf);
            Some(rgb((r * 17) << 16 | (g * 17) << 8 | b * 17))
        }
        _ => None,
    }
}

pub fn overlap(a: Rect, b: Rect) -> Option<Rect> {
    let (x0, y0) = (a.x.max(b.x), a.y.max(b.y));
    let (x1, y1) = ((a.x + a.width).min(b.x + b.width), (a.y + a.height).min(b.y + b.height));
    (x1 > x0 && y1 > y0).then(|| Rect::new(x0, y0, x1 - x0, y1 - y0))
}

pub fn measure(text: &str, size: f32, font: &FontStyle) -> f32 {
    let mut hasher = DefaultHasher::new();
    (text, size.to_bits(), font).hash(&mut hasher);
    let key = hasher.finish();
    if let Some(width) = MEASURED.with(|m| m.borrow().get(&key).copied()) {
        return width;
    }
    let Some((width, _)) = zgx::canvas::measure_text_in(text, size, None, font) else { return 0. };
    MEASURED.with(|m| {
        let mut m = m.borrow_mut();
        if m.len() >= MEASURED_KEPT {
            m.clear();
        }
        m.insert(key, width);
    });
    width
}

struct Look<'a> {
    size: f32,
    font: &'a FontStyle,
    color: Color,
    underline: bool,
    strike: bool,
}

struct Painter<'a> {
    canvas: &'a mut Canvas,
    texts: &'a mut Vec<CanvasText>,
    dx: f32,
    dy: f32,
    bounds: Rect,
}

impl Painter<'_> {
    fn visible(&self, clip: Option<&XRect>) -> Option<Rect> {
        match clip {
            Some(c) => overlap(Rect::new(c.x + self.dx, c.y + self.dy, c.w, c.h), self.bounds),
            None => Some(self.bounds),
        }
    }

    fn fill(&mut self, x: f32, y: f32, w: f32, h: f32, color: Color, clip: Option<&XRect>) {
        let Some(area) = self.visible(clip) else { return };
        if let Some(r) = overlap(Rect::new(x + self.dx, y + self.dy, w, h), area) {
            self.canvas.fill(Path::rectangle(r), color);
        }
    }

    fn line(&mut self, from: (f32, f32), to: (f32, f32), color: Color, width: f32, dashed: bool, clip: Option<&XRect>) {
        let Some(area) = self.visible(clip) else { return };
        let (x1, y1, x2, y2) = (from.0 + self.dx, from.1 + self.dy, to.0 + self.dx, to.1 + self.dy);
        if x1 != x2 && y1 != y2 {
            let inside = |x: f32, y: f32| x >= area.x - 0.5 && x <= area.x + area.width + 0.5 && y >= area.y - 0.5 && y <= area.y + area.height + 0.5;
            if inside(x1, y1) && inside(x2, y2) {
                let mut slant = Path::builder();
                slant.move_to(x1, y1);
                slant.line_to(x2, y2);
                if let Ok(path) = slant.build() {
                    self.canvas.stroke(path, color, Stroke { width, ..Default::default() });
                }
            }
            return;
        }
        let across = y1 == y2;
        let (at, lo, hi, room) = if across {
            (y1, x1.min(x2).max(area.x), x1.max(x2).min(area.x + area.width), (area.y, area.y + area.height))
        } else {
            (x1, y1.min(y2).max(area.y), y1.max(y2).min(area.y + area.height), (area.x, area.x + area.width))
        };
        if at < room.0 || at > room.1 || hi <= lo {
            return;
        }
        let mut start = lo;
        while start < hi {
            let end = if dashed { (start + DASH).min(hi) } else { hi };
            let r = if across { Rect::new(start, at - width / 2., end - start, width) } else { Rect::new(at - width / 2., start, width, end - start) };
            self.canvas.fill(Path::rectangle(r), color);
            start = end + if dashed { DASH_GAP } else { 0. };
        }
    }

    fn path(&self, commands: &[GeometryPathCommand]) -> Option<Path> {
        let (dx, dy) = (self.dx as f64, self.dy as f64);
        let p = |x: f64, y: f64| Point::new((x + dx) as f32, (y + dy) as f32);
        let mut b = Path::builder();
        for command in commands {
            match *command {
                GeometryPathCommand::Move { x, y } => b.move_to((x + dx) as f32, (y + dy) as f32),
                GeometryPathCommand::Line { x, y } => b.line_to((x + dx) as f32, (y + dy) as f32),
                GeometryPathCommand::Quad { cpx, cpy, x, y } => {
                    b.quadratic_to((cpx + dx) as f32, (cpy + dy) as f32, (x + dx) as f32, (y + dy) as f32)
                }
                GeometryPathCommand::Cubic { cp1x, cp1y, cp2x, cp2y, x, y } => {
                    b.cubic_to(p(cp1x, cp1y), p(cp2x, cp2y), p(x, y))
                }
                GeometryPathCommand::Close => b.close(),
            };
        }
        b.build().ok()
    }

    fn text(&mut self, line: &str, x: f32, baseline: f32, align: Align, area: Rect, look: &Look) {
        let (top, bottom) = (baseline - look.size * LINE_ABOVE_BASELINE, baseline + look.size * LINE_BELOW_BASELINE);
        if top < area.y - 0.5 || bottom > area.y + area.height + 0.5 {
            return;
        }
        let width = measure(line, look.size, look.font);
        let left = left_edge(x, width, align);
        let (shown, width) = if left < area.x - 0.5 || left + width > area.x + area.width + 0.5 {
            let shown = fit_text(line, x, align, area, look.size, look.font);
            (shown, measure(shown, look.size, look.font))
        } else {
            (line, width)
        };
        if shown.is_empty() {
            return;
        }
        let anchor = match align {
            Align::Left => TextAnchor::Start,
            Align::Center => TextAnchor::Center,
            Align::Right => TextAnchor::End,
        };
        self.texts.push(CanvasText {
            text: shown.into(),
            x,
            y: baseline - ASCENT * look.size,
            size: look.size,
            color: look.color,
            font: look.font.clone(),
            anchor,
            baseline: TextBaseline::Top,
            known_size: Default::default(),
            width: f32::INFINITY,
        });
        let left = left_edge(x, width, align);
        let thickness = (look.size / 14.).max(1.);
        let rules = [(look.underline, baseline + look.size * 0.12), (look.strike, baseline - look.size * 0.28)];
        for (_, at) in rules.into_iter().filter(|(on, _)| *on) {
            if let Some(r) = overlap(Rect::new(left, at - thickness / 2., width, thickness), area) {
                self.canvas.fill(Path::rectangle(r), look.color);
            }
        }
    }
}

fn left_edge(x: f32, width: f32, align: Align) -> f32 {
    match align {
        Align::Left => x,
        Align::Center => x - width / 2.,
        Align::Right => x - width,
    }
}

fn fit_text<'t>(text: &'t str, x: f32, align: Align, area: Rect, size: f32, font: &FontStyle) -> &'t str {
    let chars: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
    let slice = |n: usize| -> &'t str {
        match align {
            Align::Right => &text[chars.get(chars.len() - n).copied().unwrap_or(text.len())..],
            _ => &text[..chars.get(n).copied().unwrap_or(text.len())],
        }
    };
    let fits = |s: &str| {
        let w = measure(s, size, font);
        let left = left_edge(x, w, align);
        left >= area.x - 0.5 && left + w <= area.x + area.width + 0.5
    };
    let (mut lo, mut hi) = (0, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if fits(slice(mid)) { lo = mid } else { hi = mid - 1 }
    }
    slice(lo)
}

pub fn paint(canvas: &mut Canvas, texts: &mut Vec<CanvasText>, commands: &[DrawCmd], (dx, dy): (f32, f32), bounds: Rect) {
    let mut p = Painter { canvas, texts, dx, dy, bounds };
    for command in commands {
        match command {
            DrawCmd::FillRect { x, y, w, h, color, clip } => {
                if let Some(c) = hex(color) {
                    p.fill(*x, *y, *w, *h, c, clip.as_ref());
                }
            }
            DrawCmd::PatternFill { x, y, w, h, bg, clip, .. } => {
                if let Some(c) = hex(bg) {
                    p.fill(*x, *y, *w, *h, c, clip.as_ref());
                }
            }
            DrawCmd::Line { x1, y1, x2, y2, width, color, style, clip, .. } => {
                let Some(c) = hex(color) else { continue };
                let dashed = style.as_deref().is_some_and(|s| s.contains("dash") || s.contains("dot"));
                p.line((*x1, *y1), (*x2, *y2), c, *width, dashed, clip.as_ref());
            }
            DrawCmd::Path { commands, fill, stroke, clip } => {
                let (Some(path), Some(area)) = (p.path(commands), p.visible(clip.as_ref())) else { continue };
                p.canvas.clip(Path::rectangle(area), FillRule::Winding);
                if let Some(c) = hex(fill) {
                    p.canvas.fill(path.clone(), c);
                }
                if let Some(s) = stroke
                    && let Some(c) = hex(&s.color)
                {
                    p.canvas.stroke(path, c, Stroke { width: s.width, ..Default::default() });
                }
                p.canvas.restore();
            }
            DrawCmd::Text {
                x, y, text, font_size, color, clip, align, bold, italic, underline, strike,
                font_family, number_format, wrap, ..
            } => {
                let Some(area) = p.visible(Some(clip)) else { continue };
                let font = FontStyle {
                    family: FontFamily::Named(font_family.as_deref().unwrap_or("Calibri").into()),
                    weight: if *bold { 700 } else { 400 },
                    italic: *italic,
                    ..Default::default()
                };
                let look = Look { size: font_size * PX_PER_PT, font: &font, color: hex(color).unwrap_or(rgb(0)), underline: *underline, strike: *strike };
                let baseline = y + dy;
                if let Some(layout) = number_format {
                    let mut layout = layout.clone();
                    layout.left += dx;
                    paint_number_format(text, &layout, *align, |s| measure(s, look.size, &font), |s, left| {
                        p.text(s, left, baseline, Align::Left, area, &look);
                    });
                } else if let Some(wrap) = wrap {
                    let lines = wrap_lines(text, wrap.width, |s| measure(s, look.size, &font));
                    let kept = wrapped_lines_kept(lines.len(), wrap);
                    for (index, line) in lines.iter().take(kept).enumerate() {
                        p.text(line, x + dx, wrapped_line_y(*y, index, kept, wrap) + dy, *align, area, &look);
                    }
                } else {
                    p.text(text, x + dx, baseline, *align, area, &look);
                }
            }
            _ => {}
        }
    }
}
