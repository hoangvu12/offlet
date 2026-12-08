use std::collections::HashMap;
use std::sync::Arc;

use betteroffice_pptx::{
    GradientType, ImageCrop, Paint, PositionedTextLine, Primitive, Stroke as SlideStroke, SurfaceDisplayList,
    Transform as SlideTransform,
};
use xlsx_render::GeometryPathCommand;
use zgx::affine::Affine;
use zgx::canvas::{Brush, CanvasText, FillRule, GradientStop, Path, Stroke, TextAnchor, TextBaseline};
use zgx::compose::prelude::*;
use zgx::image::ImageData;
use zgx::scene::{Color, Rect};
use zgx::style::ObjectFit;
use zgx::text_layout::{FontFamily, FontStyle};

use crate::xlsx::paint::hex;

pub type Images = HashMap<String, Arc<ImageData>>;

const PLACEHOLDER_STROKE: u32 = 0x8A94A6;
const PLACEHOLDER_LABEL: u32 = 0x5D6675;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub x: f32,
    pub y: f32,
    pub scale: f32,
}

impl Placement {
    fn affine(self) -> Affine {
        Affine::scale(self.scale, self.scale).then(Affine::translation(self.x, self.y))
    }
}

fn color(value: &str) -> Option<Color> {
    if value.eq_ignore_ascii_case("transparent") { None } else { hex(value) }
}

fn local(transform: &SlideTransform, x: f32, y: f32, w: f32, h: f32) -> Affine {
    if transform.is_identity() {
        return Affine::IDENTITY;
    }
    let flip = Affine::scale(if transform.flip_h { -1. } else { 1. }, if transform.flip_v { -1. } else { 1. });
    flip.then(Affine::rotation(transform.rotation_deg.to_radians())).around(x + w / 2., y + h / 2.)
}

fn frame(primitive: &Primitive) -> (f32, f32, f32, f32, &SlideTransform) {
    match primitive {
        Primitive::Shape { x, y, w, h, transform, .. }
        | Primitive::Image { x, y, w, h, transform, .. }
        | Primitive::TextBox { x, y, w, h, transform, .. }
        | Primitive::Placeholder { x, y, w, h, transform, .. }
        | Primitive::Chart { x, y, w, h, transform, .. }
        | Primitive::Table { x, y, w, h, transform, .. } => (*x, *y, *w, *h, transform),
    }
}

fn geometry(commands: &[GeometryPathCommand], (x, y, w, h): (f32, f32, f32, f32), to_screen: Affine) -> Option<Path> {
    let at = |px: f64, py: f64| (x + px as f32 * w, y + py as f32 * h);
    let mut b = Path::builder();
    for command in commands {
        match *command {
            GeometryPathCommand::Move { x, y } => {
                let (x, y) = at(x, y);
                b.move_to(x, y)
            }
            GeometryPathCommand::Line { x, y } => {
                let (x, y) = at(x, y);
                b.line_to(x, y)
            }
            GeometryPathCommand::Quad { cpx, cpy, x, y } => {
                let ((cx, cy), (x, y)) = (at(cpx, cpy), at(x, y));
                b.quadratic_to(cx, cy, x, y)
            }
            GeometryPathCommand::Cubic { cp1x, cp1y, cp2x, cp2y, x, y } => {
                let ((ax, ay), (bx, by), (x, y)) = (at(cp1x, cp1y), at(cp2x, cp2y), at(x, y));
                b.cubic_to(Point::new(ax, ay), Point::new(bx, by), Point::new(x, y))
            }
            GeometryPathCommand::Close => b.close(),
        };
    }
    b.transform(to_screen);
    b.build().ok()
}

fn rectangle((x, y, w, h): (f32, f32, f32, f32), to_screen: Affine) -> Option<Path> {
    let mut b = Path::builder();
    b.move_to(x, y).line_to(x + w, y).line_to(x + w, y + h).line_to(x, y + h).close().transform(to_screen);
    b.build().ok()
}

fn brush(paint: &Paint, (x, y, w, h): (f32, f32, f32, f32), to_screen: Affine) -> Option<Brush> {
    let Paint::Gradient { gradient_type, angle_deg, stops } = paint else {
        let Paint::Solid { color: value } = paint else { return None };
        return color(value).map(Brush::from);
    };
    let mut stops: Vec<GradientStop> = stops
        .iter()
        .filter_map(|s| Some(GradientStop { offset: s.position.clamp(0., 1.), color: color(&s.color).unwrap_or(Color(0, 0, 0, 0)) }))
        .collect();
    stops.sort_by(|a, b| a.offset.total_cmp(&b.offset));
    match stops.as_slice() {
        [] => return None,
        [only] => return Some(Brush::from(only.color)),
        _ => {}
    }
    let (cx, cy) = (x + w / 2., y + h / 2.);
    let radius = w.hypot(h) / 2.;
    match gradient_type {
        GradientType::Linear => {
            let (sin, cos) = angle_deg.unwrap_or(0.).to_radians().sin_cos();
            let (sx, sy) = to_screen.point(cx - cos * radius, cy - sin * radius);
            let (ex, ey) = to_screen.point(cx + cos * radius, cy + sin * radius);
            Brush::linear(Point::new(sx, sy), Point::new(ex, ey), stops).ok()
        }
        _ => Brush::radial(Affine::scale(radius, radius).then(Affine::translation(cx, cy)).then(to_screen), stops).ok(),
    }
}

fn stroke_style(stroke: &SlideStroke, scale: f32) -> Option<Stroke> {
    (stroke.width.is_finite() && stroke.width > 0.).then(|| Stroke {
        width: stroke.width * scale,
        dash: if stroke.dashed { vec![3_f32.max(stroke.width * 2.) * scale, 2_f32.max(stroke.width) * scale] } else { vec![] },
        ..Default::default()
    })
}

struct Painter<'a> {
    canvas: &'a mut Canvas,
    images: &'a Images,
    to_screen: Affine,
    scale: f32,
}

impl Painter<'_> {
    fn clipped(&mut self, clip: Option<Path>, draw: impl FnOnce(&mut Self)) {
        match clip {
            Some(path) => {
                self.canvas.clip(path, FillRule::Winding);
                draw(self);
                self.canvas.restore();
            }
            None => draw(self),
        }
    }

    fn outline(&mut self, path: &Path, stroke: Option<&SlideStroke>, box_: (f32, f32, f32, f32), t: Affine) {
        let Some(stroke) = stroke else { return };
        let Some(style) = stroke_style(stroke, self.scale) else { return };
        let fill = stroke.paint.as_ref().and_then(|p| brush(p, box_, t)).or_else(|| color(&stroke.color).map(Brush::from));
        if let Some(fill) = fill {
            self.canvas.stroke(path.clone(), fill, style);
        }
    }

    fn primitive(&mut self, primitive: &Primitive, parent: Affine) {
        let (x, y, w, h, transform) = frame(primitive);
        let box_ = (x, y, w, h);
        let t = local(transform, x, y, w, h).then(parent);
        match primitive {
            Primitive::Shape { path, fill, stroke, clip, even_odd, shadow, .. } => {
                let Some(outline) = geometry(path, box_, t) else { return };
                let clip = clip.as_deref().and_then(|c| geometry(c, box_, t));
                self.clipped(clip, |p| {
                    if let Some(shadow) = shadow
                        && fill.is_some()
                        && let Some(c) = color(&shadow.color)
                    {
                        let offset = Point::new(shadow.dx * p.scale, shadow.dy * p.scale);
                        p.canvas.shadow(outline.clone(), c, offset, shadow.blur * p.scale / 2., 0.);
                    }
                    if let Some(fill) = fill.as_ref().and_then(|f| brush(f, box_, t)) {
                        let rule = if *even_odd { FillRule::EvenOdd } else { FillRule::Winding };
                        p.canvas.fill_rule(outline.clone(), fill, rule);
                    }
                    p.outline(&outline, stroke.as_ref(), box_, t);
                });
            }
            Primitive::Image { asset_id, crop, destination, path, stroke, .. } => {
                let outline = match path {
                    Some(commands) => geometry(commands, box_, t),
                    None => rectangle(box_, t),
                };
                let Some(outline) = outline else { return };
                if let Some(image) = asset_id.as_ref().and_then(|id| self.images.get(id)).cloned() {
                    let area = destination.map_or(box_, |d| (d.x, d.y, d.w, d.h));
                    if let Some(whole) = uncropped(area, crop) {
                        let (x0, y0) = t.point(whole.0, whole.1);
                        let (x1, y1) = t.point(whole.0 + whole.2, whole.1 + whole.3);
                        let rect = Rect::new(x0.min(x1), y0.min(y1), (x1 - x0).abs(), (y1 - y0).abs());
                        self.clipped(Some(outline.clone()), |p| {
                            p.canvas.image(image, rect, ObjectFit::Fill, 0., 1.);
                        });
                    }
                }
                self.outline(&outline, stroke.as_ref(), box_, t);
            }
            Primitive::TextBox { lines, overflow, .. } => {
                let clip = if *overflow { None } else { rectangle(box_, t) };
                let around = (!transform.is_identity() || parent != self.to_screen).then(|| {
                    self.to_screen.inverse().map_or(Affine::IDENTITY, |back| back.then(t))
                });
                self.clipped(clip, |p| p.lines(lines, around));
            }
            Primitive::Placeholder { label, .. } => {
                let Some(outline) = rectangle(box_, t) else { return };
                let style = Stroke { width: 1., dash: vec![5., 4.], ..Default::default() };
                self.canvas.stroke(outline, rgb(PLACEHOLDER_STROKE), style);
                if let Some(label) = label {
                    let (cx, cy) = t.point(x + w / 2., y + h / 2.);
                    self.canvas.text(CanvasText {
                        text: label.as_str().into(),
                        x: cx,
                        y: cy,
                        size: 12. * self.scale,
                        color: rgb(PLACEHOLDER_LABEL),
                        font: FontStyle { family: FontFamily::Named("Segoe UI".into()), ..Default::default() },
                        anchor: TextAnchor::Center,
                        baseline: TextBaseline::Middle,
                        known_size: Default::default(),
                        width: f32::INFINITY,
                    });
                }
            }
            Primitive::Chart { primitives, .. } | Primitive::Table { primitives, .. } => {
                let clip = rectangle(box_, t);
                self.clipped(clip, |p| {
                    for child in primitives {
                        p.primitive(child, t);
                    }
                });
            }
        }
    }

    fn lines(&mut self, lines: &[PositionedTextLine], around: Option<Affine>) {
        let s = self.scale;
        for line in lines {
            for run in &line.runs {
                if !run.font_size_px.is_finite() || run.font_size_px <= 0. {
                    continue;
                }
                let Some(ink) = color(&run.color) else { continue };
                let size = run.font_size_px * s;
                let font = FontStyle {
                    family: FontFamily::Named(run.font_family.as_str().into()),
                    weight: if run.bold { 700 } else { 400 },
                    italic: run.italic,
                    ..Default::default()
                };
                let baseline = line.baseline - run.baseline_offset_px;
                let (x, base_y) = self.to_screen.point(run.x, baseline);
                let height = zgx::canvas::measure_text_in(&run.text, size, None, &font).map_or(size * 1.2, |(_, h)| h);
                let top = base_y - ((height - size).max(0.) / 2. + size * 0.8);
                let text = CanvasText {
                    text: run.text.as_str().into(),
                    x,
                    y: top,
                    size,
                    color: ink,
                    font,
                    anchor: TextAnchor::Start,
                    baseline: TextBaseline::Top,
                    known_size: Default::default(),
                    width: f32::INFINITY,
                };
                match around {
                    Some(m) => self.canvas.text_transformed(text, m),
                    None => self.canvas.text(text),
                };
                let thickness = 1_f32.max(run.font_size_px * 0.05);
                let rule = |at: f32, painter: &mut Self| {
                    let to = around.map_or(painter.to_screen, |m| painter.to_screen.then(m));
                    if let Some(path) = rectangle((run.x, at, run.width, thickness), to) {
                        painter.canvas.fill(path, ink);
                    }
                };
                if run.underline {
                    rule(baseline + run.font_size_px * 0.08, self);
                }
                let strike = baseline - run.font_size_px * 0.3;
                match run.strike.as_deref() {
                    Some("sngStrike") => rule(strike, self),
                    Some("dblStrike") => {
                        rule(strike - thickness, self);
                        rule(strike + thickness, self);
                    }
                    _ => {}
                }
            }
        }
    }
}

fn uncropped((x, y, w, h): (f32, f32, f32, f32), crop: &ImageCrop) -> Option<(f32, f32, f32, f32)> {
    let (kept_x, kept_y) = crop.kept();
    (kept_x > 0. && kept_y > 0.).then(|| {
        let (full_w, full_h) = (w / kept_x, h / kept_y);
        (x - crop.left * full_w, y - crop.top * full_h, full_w, full_h)
    })
}

pub fn paint(canvas: &mut Canvas, list: &SurfaceDisplayList, images: &Images, at: Placement) {
    let to_screen = at.affine();
    let page = (0., 0., list.width, list.height);
    let Some(page_path) = rectangle(page, to_screen) else { return };
    let background = list.background.as_ref().and_then(|b| brush(b, page, to_screen)).unwrap_or(Brush::from(rgb(0xFFFFFF)));
    canvas.fill(page_path.clone(), background);
    let mut painter = Painter { canvas, images, to_screen, scale: at.scale };
    painter.clipped(Some(page_path), |p| {
        for primitive in &list.primitives {
            p.primitive(primitive, to_screen);
        }
    });
}
