use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::sync::Arc;

use base64::Engine as _;
use docx_layout::display_list::{
    ClipRect, DisplayBorderStyle, DisplayPage, GlyphRunPrimitive, ImagePrimitive, LinePrimitive, PageBorderPrimitive,
    PageBorderZOrder, Primitive, ShapePathCommand, ShapePrimitive, TextRunPrimitive,
};
use ooxml_text::{GlyphOutline, PathCmd};

use super::engine::attrs;
use crate::xlsx::paint::hex;
use serde_json::Number;
use zgx::affine::Affine;
use zgx::canvas::{CanvasText, FillRule, Path, Stroke, TextAnchor, TextBaseline, commands_bounds};
use zgx::compose::prelude::*;
use zgx::image::ImageData;
use zgx::scene::{Color, Rect};
use zgx::style::ObjectFit;
use zgx::text_layout::{FontFamily, FontStyle};

pub type GlyphKey = (u32, u32);

#[derive(Default)]
pub struct Glyphs(HashMap<GlyphKey, Option<Path>>);

impl Glyphs {
    pub fn add(&mut self, outlines: Vec<(GlyphKey, GlyphOutline)>) {
        for (key, outline) in outlines {
            self.0.insert(key, unit_path(&outline));
        }
    }
}

fn unit_path(outline: &GlyphOutline) -> Option<Path> {
    if outline.cmds.is_empty() || outline.upem == 0 {
        return None;
    }
    let unit = 1. / f32::from(outline.upem);
    let mut b = Path::builder();
    for command in &outline.cmds {
        match *command {
            PathCmd::MoveTo { x, y } => b.move_to(x * unit, -y * unit),
            PathCmd::LineTo { x, y } => b.line_to(x * unit, -y * unit),
            PathCmd::QuadTo { cx, cy, x, y } => b.quadratic_to(cx * unit, -cy * unit, x * unit, -y * unit),
            PathCmd::CubicTo { c1x, c1y, c2x, c2y, x, y } => {
                b.cubic_to(Point::new(c1x * unit, -c1y * unit), Point::new(c2x * unit, -c2y * unit), Point::new(x * unit, -y * unit))
            }
            PathCmd::Close => b.close(),
        };
    }
    b.build().ok()
}

#[derive(Default)]
pub struct Images(HashMap<String, Option<Arc<ImageData>>>);

impl Images {
    fn get(&mut self, source: &str) -> Option<Arc<ImageData>> {
        self.0.entry(source.to_owned()).or_insert_with(|| decode(source)).clone()
    }
}

fn decode(source: &str) -> Option<Arc<ImageData>> {
    let (metadata, payload) = source.strip_prefix("data:")?.split_once(',')?;
    metadata.ends_with(";base64").then_some(())?;
    let bytes = base64::engine::general_purpose::STANDARD.decode(payload.trim()).ok()?;
    zgx_gpu::assets::decode_image(&bytes).ok()
}

fn number(value: &Number) -> f32 {
    value.as_f64().unwrap_or(0.) as f32
}

fn optional(value: Option<&Number>) -> f32 {
    value.map_or(0., number)
}

pub fn color(value: &str, opacity: f32) -> Option<Color> {
    let value = value.trim();
    let Color(r, g, b, a) = if value.starts_with('#') {
        hex(value)?
    } else if let Some(inner) = value.strip_prefix("rgba(").or_else(|| value.strip_prefix("rgb(")) {
        let parts: Vec<f32> = inner.trim_end_matches(')').split(',').filter_map(|part| part.trim().parse().ok()).collect();
        let channel = |i: usize| parts.get(i).map_or(0, |v| v.clamp(0., 255.) as u8);
        Color(channel(0), channel(1), channel(2), parts.get(3).map_or(255, |a| (a.clamp(0., 1.) * 255.).round() as u8))
    } else {
        match value.to_ascii_lowercase().as_str() {
            "black" | "windowtext" => rgb(0),
            "white" => rgb(0xFFFFFF),
            "red" => rgb(0xFF0000),
            "green" => rgb(0x008000),
            "blue" => rgb(0x0000FF),
            "yellow" => rgb(0xFFFF00),
            "gray" | "grey" => rgb(0x808080),
            _ => return None,
        }
    };
    let alpha = (f32::from(a) * opacity.clamp(0., 1.)).round() as u8;
    (alpha > 0).then_some(Color(r, g, b, alpha))
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Option<Path> {
    (w > 0. && h > 0. && [x, y, w, h].iter().all(|v| v.is_finite())).then(|| Path::rectangle(Rect::new(x, y, w, h)))
}

fn segment(x1: f32, y1: f32, x2: f32, y2: f32) -> Option<Path> {
    let mut b = Path::builder();
    b.move_to(x1, y1).line_to(x2, y2);
    b.build().ok()
}

struct Painter<'a> {
    canvas: &'a mut Canvas,
    glyphs: &'a Glyphs,
    images: &'a mut Images,
    height: f32,
    top: f64,
}

pub struct Band {
    pub key: BandKey,
    pub origin_y: f64,
    pub inked: Range<f32>,
    pub canvas: Canvas,
}

pub type BandKey = (String, usize);

const TALL: f64 = 48.;
const BLOCKS_PER_BAND: u64 = 4;

fn page_size(page: &DisplayPage) -> (f32, f32) {
    (page.width.as_f64().unwrap_or(0.) as f32, page.height.as_f64().unwrap_or(0.) as f32)
}

fn body_start(page: &DisplayPage) -> usize {
    page.watermark_primitive_count.unwrap_or(0).min(page.primitives.len())
}

pub fn paper(page: &DisplayPage) -> Color {
    page.background.as_deref().and_then(|value| color(value, 1.)).unwrap_or(rgb(0xFFFFFF))
}

pub fn paint_bands(page: &DisplayPage, glyphs: &Glyphs, images: &mut Images) -> Vec<Band> {
    let mut blocks: Vec<(BandKey, f64, Range<usize>)> = Vec::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    for (index, primitive) in page.primitives.iter().enumerate().skip(body_start(page)) {
        let attrs = attrs(primitive);
        let block = attrs.block_key.clone().or_else(|| attrs.block_id.as_ref().map(Number::to_string)).or_else(|| attrs.para_id.clone()).unwrap_or_default();
        match blocks.last_mut() {
            Some(((key, _), _, range)) if *key == block => range.end = index + 1,
            _ => {
                let occurrence = seen.entry(block.clone()).or_default();
                blocks.push(((block, *occurrence), top_of(primitive), index..index + 1));
                *occurrence += 1;
            }
        }
    }
    let (width, height) = page_size(page);
    let is_tall = |i: usize| blocks.get(i + 1).map_or(f64::from(height), |next| next.1) - blocks[i].1 >= TALL;
    let is_hash_anchor = |key: &BandKey| {
        let mut hasher = std::hash::DefaultHasher::new();
        key.hash(&mut hasher);
        hasher.finish().is_multiple_of(BLOCKS_PER_BAND)
    };
    let starts_band = |i: usize| i == 0 || is_tall(i) || is_tall(i - 1) || is_hash_anchor(&blocks[i].0);
    let mut bands: Vec<(BandKey, f64, Range<usize>)> = Vec::new();
    for (i, (key, top, range)) in blocks.iter().enumerate() {
        match bands.last_mut() {
            Some((_, _, band)) if !starts_band(i) => band.end = range.end,
            _ => bands.push((key.clone(), *top, range.clone())),
        }
    }
    let size = (width, height);
    let sheet = |name: &str| (name.to_owned(), 0);
    let mut painted: Vec<Band> = [
        band(sheet("page borders"), 0., size, glyphs, images, |painter| painter.borders(&page.page_borders, true)),
        band(sheet("watermark"), 0., size, glyphs, images, |painter| painter.all(&page.primitives[..body_start(page)])),
        band(sheet("header"), 0., size, glyphs, images, |painter| page.header.iter().for_each(|region| painter.all(&region.primitives))),
        band(sheet("footer"), 0., size, glyphs, images, |painter| page.footer.iter().for_each(|region| painter.all(&region.primitives))),
    ]
    .into_iter()
    .flatten()
    .collect();
    painted.extend(bands.into_iter().filter_map(|(key, origin_y, range)| band(key, origin_y, size, glyphs, images, |painter| painter.all(&page.primitives[range]))));
    painted.extend(
        [
            band(sheet("notes"), 0., size, glyphs, images, |painter| {
                for area in &page.note_areas {
                    painter.all(&area.separator_primitives);
                    painter.all(&area.primitives);
                }
            }),
            band(sheet("front borders"), 0., size, glyphs, images, |painter| painter.borders(&page.page_borders, false)),
        ]
        .into_iter()
        .flatten(),
    );
    painted
}

fn band(key: BandKey, origin_y: f64, (width, height): (f32, f32), glyphs: &Glyphs, images: &mut Images, paint: impl FnOnce(&mut Painter)) -> Option<Band> {
    let mut canvas = Canvas::new();
    paint(&mut Painter { canvas: &mut canvas, glyphs, images, height, top: origin_y });
    let inked = inked_rows(&canvas)?;
    let on_page = inked.start.max(-origin_y as f32)..inked.end.min(height - origin_y as f32);
    // zgx repaints only part of a canvas while what it paints within stays put; a typed line can widen the
    // text, so the band claims the page's width.
    canvas.fill(Path::rectangle(Rect::new(0., on_page.start, width, on_page.end - on_page.start)), Color(0, 0, 0, 0));
    (!on_page.is_empty()).then_some(Band { key, origin_y, inked: on_page, canvas })
}

fn inked_rows(canvas: &Canvas) -> Option<Range<f32>> {
    let shapes = commands_bounds(canvas.commands()).map(|[_, y0, _, y1]| y0..y1);
    let texts = canvas.texts().iter().map(|text| text.y..text.y + text.size * 1.5);
    shapes.into_iter().chain(texts).reduce(|a, b| a.start.min(b.start)..a.end.max(b.end))
}

fn top_of(primitive: &Primitive) -> f64 {
    let at = |value: &Number| value.as_f64().unwrap_or(0.);
    match primitive {
        Primitive::GlyphRun(run) => run.glyphs.first().map_or(0., |glyph| glyph.y),
        Primitive::Text(run) => at(&run.baseline_y),
        Primitive::Rect(r) => at(&r.y),
        Primitive::Line(line) => at(&line.y1).min(at(&line.y2)),
        Primitive::Decoration(d) => at(&d.y),
        Primitive::Image(image) => at(&image.y),
        Primitive::Shape(shape) => at(&shape.y),
    }
}

impl Painter<'_> {
    fn y(&self, value: &Number) -> f32 {
        (value.as_f64().unwrap_or(0.) - self.top) as f32
    }

    fn all(&mut self, primitives: &[Primitive]) {
        for primitive in primitives {
            self.primitive(primitive);
        }
    }

    fn primitive(&mut self, primitive: &Primitive) {
        let attrs = attrs(primitive);
        let own = match primitive {
            Primitive::GlyphRun(run) if run.hidden && run.opacity.is_none() => 0.4,
            Primitive::Text(run) if run.hidden && run.opacity.is_none() => 0.4,
            Primitive::GlyphRun(GlyphRunPrimitive { opacity, .. })
            | Primitive::Text(TextRunPrimitive { opacity, .. })
            | Primitive::Line(LinePrimitive { opacity, .. })
            | Primitive::Image(ImagePrimitive { opacity, .. }) => opacity.as_ref().map_or(1., number),
            Primitive::Rect(_) | Primitive::Shape(_) | Primitive::Decoration(_) => 1.,
        };
        let group = attrs.clip_group.as_deref();
        let opacity = own
            * attrs.primitive_opacity.as_ref().map_or(1., number)
            * group.and_then(|group| group.opacity.as_ref()).map_or(1., number);
        let clip = group.and_then(|group| group.clip.as_ref()).and_then(|clip| self.clip_path(clip, false));
        let clipped = clip.is_some();
        if let Some(clip) = clip {
            self.canvas.clip(clip, FillRule::Winding);
        }
        match primitive {
            Primitive::GlyphRun(run) => self.glyph_run(run, opacity),
            Primitive::Text(run) => self.text(run, opacity),
            Primitive::Rect(r) => {
                if let (Some(path), Some(fill)) = (rect(number(&r.x), self.y(&r.y), number(&r.w), number(&r.h)), color(&r.fill, opacity)) {
                    self.canvas.fill(path, fill);
                }
            }
            Primitive::Line(line) => self.line(line, opacity),
            Primitive::Decoration(d) => {
                let (x, y, w, h) = (number(&d.x), self.y(&d.y), number(&d.w), number(&d.h));
                let Some(ink) = color(&d.color, opacity) else { return self.unclip(clipped) };
                let middle = (x, y + h / 2., x + w, y + h / 2.);
                let thickness = h.max(1.);
                if let Some(style) = d.attrs.style.filter(|style| *style != DisplayBorderStyle::Solid) {
                    self.styled_line(middle, thickness, ink, style);
                } else if d.dashed || d.dotted {
                    let long = (thickness * 2.).round().max(2.);
                    let pattern = if d.dotted { vec![thickness, long] } else { vec![long, long] };
                    self.stroke(middle, 0., thickness, ink, pattern);
                } else if let Some(path) = rect(x, y, w, h) {
                    self.canvas.fill(path, ink);
                }
            }
            Primitive::Image(image) => self.image(image, opacity),
            Primitive::Shape(shape) => self.shape(shape, opacity),
        }
        self.unclip(clipped);
    }

    fn unclip(&mut self, clipped: bool) {
        if clipped {
            self.canvas.restore();
        }
    }

    fn clip_path(&self, clip: &ClipRect, full_height: bool) -> Option<Path> {
        let (x, w) = (optional(clip.x.as_ref()), optional(clip.w.as_ref()).max(0.));
        if full_height {
            return rect(x, -self.top as f32, w, self.height);
        }
        let y = clip.y.as_ref().map_or(-self.top as f32, |y| self.y(y));
        rect(x, y, w, optional(clip.h.as_ref()).max(0.))
    }

    fn glyph_run(&mut self, run: &GlyphRunPrimitive, opacity: f32) {
        let Some(ink) = color(&run.color, opacity) else { return };
        let size = run.size as f32;
        if run.glyphs.is_empty() || !size.is_finite() || size <= 0. {
            return;
        }
        let visual = visual_transform(run, size, self.top);
        let clip = run.paint_clip.as_ref().and_then(|clip| self.clip_path(clip, true));
        let clipped = clip.is_some();
        if let Some(clip) = clip {
            self.canvas.clip(clip, FillRule::Winding);
        }
        for glyph in &run.glyphs {
            let Some(Some(unit)) = self.glyphs.0.get(&(run.font_id, glyph.id)) else { continue };
            let placed = Affine::scale(size, size).then(Affine::translation(glyph.x as f32, (glyph.y - self.top) as f32)).then(visual);
            let mut b = Path::builder();
            b.append(unit).transform(placed);
            if let Ok(path) = b.build() {
                self.canvas.fill(path, ink);
            }
        }
        self.unclip(clipped);
    }

    fn text(&mut self, run: &TextRunPrimitive, opacity: f32) {
        let Some(ink) = color(&run.color, opacity) else { return };
        let (size, font) = css_font(&run.font);
        let text = run.paint_text.as_deref().unwrap_or(&run.text);
        let text = if run.all_caps { text.to_uppercase() } else { text.clone() };
        self.canvas.text(CanvasText {
            text: text.into(),
            x: number(&run.x),
            y: self.y(&run.baseline_y) - size * 0.8,
            size,
            color: ink,
            font,
            anchor: TextAnchor::Start,
            baseline: TextBaseline::Top,
            known_size: Default::default(),
            width: f32::INFINITY,
        });
    }

    fn line(&mut self, line: &LinePrimitive, opacity: f32) {
        let Some(ink) = color(&line.color, opacity) else { return };
        let ends = (number(&line.x1), self.y(&line.y1), number(&line.x2), self.y(&line.y2));
        let width = number(&line.stroke_width).max(0.5);
        match (&line.dash, line.border_style.unwrap_or(DisplayBorderStyle::Solid)) {
            (Some(pattern), style) if !matches!(style, DisplayBorderStyle::Double | DisplayBorderStyle::Triple | DisplayBorderStyle::ThinThick | DisplayBorderStyle::ThickThin) => {
                self.stroke(ends, 0., width, ink, pattern.iter().map(number).collect())
            }
            (_, style) => self.styled_line(ends, width, ink, style),
        }
    }

    fn styled_line(&mut self, ends: (f32, f32, f32, f32), width: f32, ink: Color, style: DisplayBorderStyle) {
        let thin = (width / 3.).max(0.5);
        let bands = match style {
            DisplayBorderStyle::Double => vec![(-width / 2., thin), (width / 2., thin)],
            DisplayBorderStyle::Triple => vec![(-width, thin), (0., thin), (width, thin)],
            DisplayBorderStyle::ThinThick => vec![(-width * 0.45, (width * 0.25).max(0.5)), (width * 0.3, (width * 0.55).max(0.75))],
            DisplayBorderStyle::ThickThin => vec![(-width * 0.3, (width * 0.55).max(0.75)), (width * 0.45, (width * 0.25).max(0.5))],
            _ => return self.stroke(ends, 0., width, ink, dash(style, width)),
        };
        for (offset, band) in bands {
            self.stroke(ends, offset, band, ink, Vec::new());
        }
    }

    fn stroke(&mut self, (x1, y1, x2, y2): (f32, f32, f32, f32), offset: f32, width: f32, ink: Color, dash: Vec<f32>) {
        let length = (x2 - x1).hypot(y2 - y1);
        if length == 0. {
            return;
        }
        let (nx, ny) = (-(y2 - y1) / length * offset, (x2 - x1) / length * offset);
        if let Some(path) = segment(x1 + nx, y1 + ny, x2 + nx, y2 + ny) {
            self.canvas.stroke(path, ink, Stroke { width, dash, ..Default::default() });
        }
    }

    fn image(&mut self, image: &ImagePrimitive, opacity: f32) {
        let (x, y, w, h) = (number(&image.x), self.y(&image.y), number(&image.w), number(&image.h));
        let Some(frame) = rect(x, y, w, h) else { return };
        let Some(data) = self.images.get(&image.rel_id) else {
            self.canvas.stroke(frame, rgb(0xA0A0A0), Stroke { width: 1., ..Default::default() });
            return;
        };
        let crop = image.crop.as_ref().map_or((0., 0., 0., 0.), |c| (number(&c.left), number(&c.top), number(&c.right), number(&c.bottom)));
        let (kept_x, kept_y) = (1. - crop.0 - crop.2, 1. - crop.1 - crop.3);
        if kept_x <= 0. || kept_y <= 0. {
            return;
        }
        let (full_w, full_h) = (w / kept_x, h / kept_y);
        let whole = Rect::new(x - crop.0 * full_w, y - crop.1 * full_h, full_w, full_h);
        self.canvas.clip(frame, FillRule::Winding);
        self.canvas.image(data, whole, ObjectFit::Fill, 0., opacity.clamp(0., 1.));
        self.canvas.restore();
    }

    fn shape(&mut self, shape: &ShapePrimitive, opacity: f32) {
        let mut b = Path::builder();
        for command in &shape.geometry_path {
            match command {
                ShapePathCommand::Move { x, y } => b.move_to(number(x), self.y(y)),
                ShapePathCommand::Line { x, y } => b.line_to(number(x), self.y(y)),
                ShapePathCommand::Quad { cpx, cpy, x, y } => b.quadratic_to(number(cpx), self.y(cpy), number(x), self.y(y)),
                ShapePathCommand::Cubic { cp1x, cp1y, cp2x, cp2y, x, y } => b.cubic_to(
                    Point::new(number(cp1x), self.y(cp1y)),
                    Point::new(number(cp2x), self.y(cp2y)),
                    Point::new(number(x), self.y(y)),
                ),
                ShapePathCommand::Close => b.close(),
            };
        }
        if let Some(transform) = &shape.transform {
            let (x, y, w, h) = (number(&shape.x), self.y(&shape.y), number(&shape.w), number(&shape.h));
            let flip = Affine::scale(if transform.flip_h { -1. } else { 1. }, if transform.flip_v { -1. } else { 1. });
            let turn = Affine::rotation(optional(transform.rotation.as_ref()).to_radians());
            b.transform(flip.then(turn).around(x + w / 2., y + h / 2.));
        }
        let Ok(path) = b.build() else { return };
        if let Some(fill) = shape.fill.as_deref().and_then(|fill| color(fill, opacity)) {
            self.canvas.fill(path.clone(), fill);
        }
        if let Some(stroke) = &shape.stroke
            && let Some(ink) = color(&stroke.color, opacity)
        {
            let width = number(&stroke.width);
            if width > 0. {
                let dash = if stroke.dash.as_deref().is_some_and(|dash| dash != "solid") { vec![width * 3., width * 2.] } else { vec![] };
                self.canvas.stroke(path, ink, Stroke { width, dash, ..Default::default() });
            }
        }
    }

    fn borders(&mut self, borders: &[PageBorderPrimitive], back: bool) {
        for border in borders.iter().filter(|border| (border.z_order == Some(PageBorderZOrder::Back)) == back) {
            let (x, y, w, h) = (number(&border.x), number(&border.y), number(&border.w), number(&border.h));
            let sides = [
                (border.top.as_ref(), (x, y, x + w, y)),
                (border.right.as_ref(), (x + w, y, x + w, y + h)),
                (border.bottom.as_ref(), (x, y + h, x + w, y + h)),
                (border.left.as_ref(), (x, y, x, y + h)),
            ];
            for (side, ends) in sides {
                let Some(side) = side else { continue };
                let Some(ink) = color(&side.color, 1.) else { continue };
                let style = match side.style.as_str() {
                    "double" => DisplayBorderStyle::Double,
                    "dotted" => DisplayBorderStyle::Dotted,
                    "dashed" => DisplayBorderStyle::Dashed,
                    "triple" => DisplayBorderStyle::Triple,
                    "none" | "nil" => continue,
                    _ => DisplayBorderStyle::Solid,
                };
                self.styled_line(ends, number(&side.width).max(0.5), ink, style);
            }
        }
    }
}

fn dash(style: DisplayBorderStyle, width: f32) -> Vec<f32> {
    match style {
        DisplayBorderStyle::Dotted => vec![width.max(1.), (width * 1.5).max(1.5)],
        DisplayBorderStyle::Dashed => vec![(width * 4.).max(2.), (width * 2.).max(2.)],
        DisplayBorderStyle::DashDot => vec![width * 4., width * 1.5, width, width * 1.5],
        DisplayBorderStyle::DashDotDot => vec![width * 4., width * 1.5, width, width * 1.5, width, width * 1.5],
        _ => Vec::new(),
    }
}

fn visual_transform(run: &GlyphRunPrimitive, size: f32, page_top: f64) -> Affine {
    let rotation = run.rotation_deg.as_ref().map(number);
    let stretch = run.horizontal_scale.as_ref().map(|scale| number(scale) / 100.).filter(|scale| *scale > 0.);
    if rotation.is_none() && stretch.is_none() {
        return Affine::IDENTITY;
    }
    let (mut left, mut right) = (f32::INFINITY, f32::NEG_INFINITY);
    for glyph in &run.glyphs {
        left = left.min(glyph.x as f32);
        right = right.max((glyph.x + glyph.advance) as f32);
    }
    let top = (run.glyphs[0].y - page_top) as f32 - size * 0.8;
    let middle = top + size * 0.6;
    let mut transform = Affine::IDENTITY;
    if let Some(scale) = stretch {
        transform = Affine::scale(scale, 1.).around(left, middle);
    }
    if let Some(degrees) = rotation {
        transform = transform.then(Affine::rotation(degrees.to_radians()).around((left + right) / 2., middle));
    }
    transform
}

fn css_font(font: &str) -> (f32, FontStyle) {
    let mut style = FontStyle::default();
    let mut size = 16.;
    let mut words = font.split_whitespace().peekable();
    while let Some(word) = words.next() {
        if let Some(px) = word.strip_suffix("px").and_then(|v| v.split('/').next()?.parse::<f32>().ok()) {
            size = px;
            let family: Vec<&str> = words.by_ref().collect();
            let family = family.join(" ");
            let first = family.split(',').next().unwrap_or("").trim().trim_matches(|c| c == '"' || c == '\'');
            if !first.is_empty() {
                style.family = FontFamily::Named(first.to_owned().into());
            }
            break;
        }
        match word {
            "italic" | "oblique" => style.italic = true,
            "bold" => style.weight = 700,
            weight => {
                if let Ok(weight) = weight.parse() {
                    style.weight = weight;
                }
            }
        }
    }
    (size, style)
}

#[cfg(test)]
mod tests {
    use betteroffice_docx::{Document, PngTarget, RenderOptions};
    use zgx::compose::prelude::*;
    use zgx::canvas::Path;
    use zgx::scene::{CanvasView, Rect};

    use super::{Glyphs, Images, paint_bands, paper};
    use crate::docx::host::Host;
    use crate::docx::render::decode;
    use crate::docx::sample;

    fn run(text: &str, properties: &str) -> String {
        format!(r#"<w:r><w:rPr>{properties}</w:rPr><w:t xml:space="preserve">{text} </w:t></w:r>"#)
    }

    fn cell(text: &str, fill: &str) -> String {
        format!(r#"<w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/><w:shd w:val="clear" w:fill="{fill}"/></w:tcPr><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:tc>"#)
    }

    #[test]
    fn a_painted_page_matches_betteroffice_own_raster() {
        let runs = [
            run("Plain text then", ""),
            run("bold", "<w:b/>"),
            run("italic", "<w:i/>"),
            run("underlined", r#"<w:u w:val="single"/>"#),
            run("struck", "<w:strike/>"),
            run("red", r#"<w:color w:val="C02020"/>"#),
            run("highlighted", r#"<w:highlight w:val="yellow"/>"#),
            run("large", r#"<w:sz w:val="36"/>"#),
        ]
        .concat();
        let borders = r#"<w:tblBorders><w:top w:val="single" w:sz="8" w:color="000000"/><w:left w:val="single" w:sz="8" w:color="000000"/><w:bottom w:val="double" w:sz="24" w:color="2040A0"/><w:right w:val="single" w:sz="8" w:color="000000"/><w:insideH w:val="dashed" w:sz="8" w:color="000000"/><w:insideV w:val="single" w:sz="8" w:color="000000"/></w:tblBorders>"#;
        let row = format!("<w:tr>{}{}</w:tr>", cell("Shaded cell", "D0E8FF"), cell("Plain cell", "FFFFFF"));
        let table = format!(r#"<w:tbl><w:tblPr>{borders}</w:tblPr><w:tblGrid><w:gridCol w:w="3000"/><w:gridCol w:w="3000"/></w:tblGrid>{row}{row}</w:tbl>"#);
        let body = format!("<w:p>{runs}</w:p>{}{table}<w:p/>", format!("<w:p>{runs}</w:p>").repeat(6));
        let bytes = sample::docx(&body);
        let (_host, update) = Host::open(bytes.clone()).unwrap();
        let mut glyphs = Glyphs::default();
        glyphs.add(update.outlines);
        let page = &update.layout.pages()[0];
        let (width, height) = (page.width.as_f64().unwrap() as f32, page.height.as_f64().unwrap() as f32);
        let images = &mut Images::default();
        let mut sheet = Canvas::new();

        sheet.fill(Path::rectangle(Rect::new(0., 0., width, height)), paper(page));
        let bands = paint_bands(page, &glyphs, images);

        assert!(bands.len() > 1, "the body should be drawn in several bands, not {}", bands.len());
        let layers = std::iter::once((&sheet, 0.)).chain(bands.iter().map(|band| (&band.canvas, band.origin_y as f32)));
        let mut ours = vec![0_f32; width as usize * height as usize * 4];
        for (canvas, top) in layers {
            let layer = zgx_gpu::canvas::rasterize_viewed(canvas, CanvasView { x: 0., y: top, scale: 1. }, width, height, 1.).unwrap();
            for (under, over) in ours.as_chunks_mut::<4>().0.iter_mut().zip(layer.pixels().as_chunks::<4>().0) {
                let alpha = f32::from(over[3]) / 255.;
                for channel in 0..3 {
                    under[channel] = f32::from(over[channel]) * alpha + under[channel] * (1. - alpha);
                }
            }
        }
        let ours: Vec<u8> = ours.iter().map(|channel| channel.round() as u8).collect();
        let theirs = Document::open(&bytes).unwrap().render_png(PngTarget { page: 0 }, &RenderOptions { scale: 1. }).unwrap();
        let theirs = decode(&theirs.bytes).unwrap();
        assert_eq!((width as u32, height as u32), (theirs.width, theirs.height));
        let (mut inked, mut differing) = (0, 0);
        for (a, b) in ours.as_chunks::<4>().0.iter().zip(theirs.pixels.as_chunks::<4>().0) {
            if a[..3].iter().chain(&b[..3]).any(|channel| *channel < 245) {
                inked += 1;
            }
            if a[..3].iter().zip(&b[..3]).any(|(x, y)| x.abs_diff(*y) > 64) {
                differing += 1;
            }
        }
        assert!(inked > 20_000, "the page has too little ink to compare: {inked} pixels");
        assert!(differing == 0, "{differing} of {inked} inked pixels differ from docx-raster");
    }
}
