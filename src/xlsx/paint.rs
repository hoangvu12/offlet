use betteroffice_xlsx::{Align, DrawCmd, Rect as XRect};
use xlsx_render::{GeometryPathCommand, paint_number_format};
use zgx::canvas::{CanvasText, FillRule, Path, Stroke, TextAnchor, TextBaseline};
use zgx::compose::prelude::*;
use zgx::scene::{Color, Rect};
use zgx::text_layout::{FontFamily, FontStyle};

const PX_PER_PT: f32 = 96.0 / 72.0;
const ASCENT: f32 = 0.86;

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

struct Painter<'a> {
    canvas: &'a mut Canvas,
    dx: f32,
    dy: f32,
}

impl Painter<'_> {
    fn moved(&self, r: &XRect) -> XRect {
        XRect { x: r.x + self.dx, y: r.y + self.dy, w: r.w, h: r.h }
    }

    fn cut_rect(&self, x: f32, y: f32, w: f32, h: f32, clip: Option<&XRect>) -> Option<Rect> {
        let (x, y) = (x + self.dx, y + self.dy);
        let Some(c) = clip.map(|c| self.moved(c)) else { return Some(Rect::new(x, y, w, h)) };
        let (x0, y0) = (x.max(c.x), y.max(c.y));
        let (x1, y1) = ((x + w).min(c.x + c.w), (y + h).min(c.y + c.h));
        (x1 > x0 && y1 > y0).then(|| Rect::new(x0, y0, x1 - x0, y1 - y0))
    }

    fn clipped(&mut self, clip: Option<&XRect>, draw: impl FnOnce(&mut Canvas)) {
        match clip.map(|c| self.moved(c)) {
            Some(c) => {
                self.canvas.clip(Path::rectangle(Rect::new(c.x, c.y, c.w, c.h)), FillRule::Winding);
                draw(self.canvas);
                self.canvas.restore();
            }
            None => draw(self.canvas),
        }
    }

    fn line(&mut self, from: (f32, f32), to: (f32, f32), color: Color, stroke: Stroke, clip: Option<&XRect>) {
        let (x1, y1, x2, y2) = (from.0 + self.dx, from.1 + self.dy, to.0 + self.dx, to.1 + self.dy);
        let axis_cut = match clip.map(|c| self.moved(c)) {
            None => Some((x1, y1, x2, y2)),
            Some(c) if y1 == y2 => {
                let (a, b) = (x1.min(x2).max(c.x), x1.max(x2).min(c.x + c.w));
                if y1 < c.y || y1 > c.y + c.h || b <= a { return }
                Some((a, y1, b, y2))
            }
            Some(c) if x1 == x2 => {
                let (a, b) = (y1.min(y2).max(c.y), y1.max(y2).min(c.y + c.h));
                if x1 < c.x || x1 > c.x + c.w || b <= a { return }
                Some((x1, a, x2, b))
            }
            Some(_) => None,
        };
        match axis_cut {
            Some((a, b, c, d)) => {
                if let Ok(path) = Path::line(Point::new(a, b), Point::new(c, d)) {
                    self.canvas.stroke(path, color, stroke);
                }
            }
            None => {
                let Ok(path) = Path::line(Point::new(x1, y1), Point::new(x2, y2)) else { return };
                self.clipped(clip, |cv| {
                    cv.stroke(path, color, stroke);
                });
            }
        }
    }

    fn path(&mut self, commands: &[GeometryPathCommand]) -> Option<Path> {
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
}

fn measure(text: &str, size: f32, font: &FontStyle) -> f32 {
    zgx::canvas::measure_text_in(text, size, None, font).map_or(0., |(w, _)| w)
}

fn left_edge(x: f32, width: f32, align: Align) -> f32 {
    match align {
        Align::Left => x,
        Align::Center => x - width / 2.,
        Align::Right => x - width,
    }
}

fn fit_text(text: &str, x: f32, align: Align, clip: &XRect, size: f32, font: &FontStyle) -> String {
    let chars: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
    let slice = |n: usize| -> &str {
        match align {
            Align::Right => &text[chars[chars.len() - n]..],
            _ => &text[..chars.get(n).copied().unwrap_or(text.len())],
        }
    };
    let fits = |s: &str| {
        let w = measure(s, size, font);
        let left = left_edge(x, w, align);
        left >= clip.x - 0.5 && left + w <= clip.x + clip.w + 0.5
    };
    let (mut lo, mut hi) = (0, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if fits(slice(mid)) { lo = mid } else { hi = mid - 1 }
    }
    slice(lo).to_string()
}

pub fn paint(canvas: &mut Canvas, commands: &[DrawCmd], dx: f32, dy: f32) {
    let mut p = Painter { canvas, dx, dy };
    for command in commands {
        match command {
            DrawCmd::FillRect { x, y, w, h, color, clip } => {
                if let (Some(c), Some(r)) = (hex(color), p.cut_rect(*x, *y, *w, *h, clip.as_ref())) {
                    p.canvas.fill(Path::rectangle(r), c);
                }
            }
            DrawCmd::PatternFill { x, y, w, h, bg, clip, .. } => {
                if let (Some(c), Some(r)) = (hex(bg), p.cut_rect(*x, *y, *w, *h, clip.as_ref())) {
                    p.canvas.fill(Path::rectangle(r), c);
                }
            }
            DrawCmd::Line { x1, y1, x2, y2, width, color, style, clip, .. } => {
                let Some(c) = hex(color) else { continue };
                let dash = match style.as_deref() {
                    Some(s) if s.contains("dash") || s.contains("dot") => vec![3., 2.],
                    _ => vec![],
                };
                p.line((*x1, *y1), (*x2, *y2), c, Stroke { width: *width, dash, ..Default::default() }, clip.as_ref());
            }
            DrawCmd::Path { commands, fill, stroke, clip } => {
                let Some(path) = p.path(commands) else { continue };
                p.clipped(clip.as_ref(), |cv| {
                    if let Some(c) = hex(fill) {
                        cv.fill(path.clone(), c);
                    }
                    if let Some(s) = stroke
                        && let Some(c) = hex(&s.color)
                    {
                        cv.stroke(path, c, Stroke { width: s.width, ..Default::default() });
                    }
                });
            }
            DrawCmd::Text {
                x, y, text, font_size, color, clip, align, bold, italic, underline, strike,
                font_family, number_format, wrap, ..
            } => {
                let size = font_size * PX_PER_PT;
                let font = FontStyle {
                    family: FontFamily::Named(font_family.as_deref().unwrap_or("Calibri").into()),
                    weight: if *bold { 700 } else { 400 },
                    italic: *italic,
                    ..Default::default()
                };
                let color = hex(color).unwrap_or(rgb(0));
                let top = y - ASCENT * size + dy;
                let piece = |text: String, x: f32, anchor: TextAnchor, width: f32| CanvasText {
                    text: text.into(),
                    x,
                    y: top,
                    size,
                    color,
                    font: font.clone(),
                    anchor,
                    baseline: TextBaseline::Top,
                    known_size: Default::default(),
                    width,
                };
                let mut drawn: Vec<(f32, f32)> = Vec::new();
                if let Some(layout) = number_format {
                    let mut layout = layout.clone();
                    layout.left += dx;
                    paint_number_format(text, &layout, *align, |s| measure(s, size, &font), |s, left| {
                        drawn.push((left, measure(s, size, &font)));
                        p.canvas.text(piece(s.to_string(), left, TextAnchor::Start, f32::INFINITY));
                    });
                } else if let Some(wrap) = wrap {
                    let anchor_x = match align {
                        Align::Left => x + dx,
                        Align::Center => x + dx - wrap.width / 2.,
                        Align::Right => x + dx - wrap.width,
                    };
                    let item = piece(text.to_string(), anchor_x, TextAnchor::Start, wrap.width);
                    p.clipped(Some(clip), |cv| {
                        cv.text(item);
                    });
                } else {
                    let width = measure(text, size, &font);
                    let left = left_edge(*x, width, *align);
                    let shown = if left < clip.x - 0.5 || left + width > clip.x + clip.w + 0.5 {
                        fit_text(text, *x, *align, clip, size, &font)
                    } else {
                        text.to_string()
                    };
                    let w = measure(&shown, size, &font);
                    drawn.push((left_edge(*x, w, *align) + dx, w));
                    let anchor = match align {
                        Align::Left => TextAnchor::Start,
                        Align::Center => TextAnchor::Center,
                        Align::Right => TextAnchor::End,
                    };
                    p.canvas.text(piece(shown, x + dx, anchor, f32::INFINITY));
                }
                for (left, w) in drawn {
                    let thickness = (size / 14.).max(1.);
                    let mut rule = |at: f32| {
                        if let Ok(line) = Path::line(Point::new(left, at), Point::new(left + w, at)) {
                            p.canvas.stroke(line, color, Stroke { width: thickness, ..Default::default() });
                        }
                    };
                    if *underline {
                        rule(y + dy + size * 0.12);
                    }
                    if *strike {
                        rule(y + dy - size * 0.28);
                    }
                }
            }
            _ => {}
        }
    }
}
