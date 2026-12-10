#[allow(
    dead_code,
    reason = "the benchmark drives only part of the engine host"
)]
#[path = "../src/docx/engine.rs"]
mod engine;

use std::collections::HashMap;
use std::path::Path;
use std::time::Instant;

use docx_edit::Loc;
use docx_layout::display_list::{DisplayPage, GlyphRunPrimitive, Primitive};
use engine::Engine;

const PAGE: usize = 9;

fn ms(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1000.0
}

fn percentile(samples: &[f64], fraction: f64) -> f64 {
    let mut sorted = samples.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted[((sorted.len() as f64 - 1.0) * fraction).round() as usize]
}

fn target(engine: &Engine) -> Loc {
    let runs: Vec<&GlyphRunPrimitive> = engine.layout().pages()[PAGE]
        .primitives
        .iter()
        .filter_map(|primitive| match primitive {
            Primitive::GlyphRun(run)
                if run.attrs.doc_start.is_some()
                    && run.attrs.cell.is_none()
                    && run.text.chars().all(char::is_alphabetic)
                    && !run.glyphs.is_empty() =>
            {
                Some(run)
            }
            _ => None,
        })
        .collect();
    let run = runs[runs.len() / 2];
    let glyph = &run.glyphs[0];
    engine
        .layout()
        .hit(
            PAGE,
            glyph.x + glyph.advance * 0.25,
            glyph.y - run.size * 0.3,
        )
        .expect("a glyph in the middle of page 10")
}

fn cell_target(engine: &Engine) -> Loc {
    let (page, run) = engine
        .layout()
        .pages()
        .iter()
        .enumerate()
        .skip(PAGE)
        .find_map(|(page, shown)| {
            shown.primitives.iter().find_map(|primitive| match primitive {
                Primitive::GlyphRun(run)
                    if run.attrs.cell.is_some()
                        && run.attrs.doc_start.is_some()
                        && run.text.contains('r') =>
                {
                    Some((page, run))
                }
                _ => None,
            })
        })
        .expect("a table cell after page 10");
    let glyph = &run.glyphs[0];
    engine
        .layout()
        .hit(page, glyph.x + glyph.advance * 0.25, glyph.y - run.size * 0.3)
        .expect("a glyph in a table cell")
}

fn type_at(engine: &mut Engine, at: &Loc, count: u32) -> Vec<f64> {
    (0..count)
        .map(|index| {
            let at = Loc {
                offset: at.offset + index,
                ..at.clone()
            };
            let started = Instant::now();
            engine.insert(&at, "x").unwrap();
            ms(started)
        })
        .collect()
}

fn idle(engine: &mut Engine) -> f64 {
    let started = Instant::now();
    engine.prepare();
    ms(started)
}

fn glyph_runs(page: &DisplayPage) -> impl Iterator<Item = &GlyphRunPrimitive> {
    page.primitives
        .iter()
        .chain(page.header.iter().flat_map(|region| &region.primitives))
        .chain(page.footer.iter().flat_map(|region| &region.primitives))
        .filter_map(|primitive| match primitive {
            Primitive::GlyphRun(run) => Some(run),
            _ => None,
        })
}

fn paint(
    page: &DisplayPage,
    paths: &mut HashMap<(u32, u32), Option<tiny_skia::Path>>,
) -> tiny_skia::Pixmap {
    let scale = 2.0;
    let width = page.width.as_f64().unwrap() as f32 * scale;
    let height = page.height.as_f64().unwrap() as f32 * scale;
    let mut pixmap = tiny_skia::Pixmap::new(width.ceil() as u32, height.ceil() as u32).unwrap();
    pixmap.fill(tiny_skia::Color::WHITE);
    docx_layout::with_measure_fonts_ref(|store| {
        for run in glyph_runs(page) {
            let rgb = u32::from_str_radix(run.color.trim_start_matches('#'), 16).unwrap_or(0);
            let mut paint = tiny_skia::Paint::default();
            paint.set_color_rgba8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 255);
            let size = run.size as f32;
            for glyph in &run.glyphs {
                let path = paths.entry((run.font_id, glyph.id)).or_insert_with(|| {
                    let outline = store
                        .outline_glyph(
                            ooxml_text::FontId::from_u32(run.font_id),
                            u16::try_from(glyph.id).ok()?,
                        )
                        .ok()?;
                    let unit = 1.0 / f32::from(outline.upem);
                    let mut builder = tiny_skia::PathBuilder::new();
                    for command in &outline.cmds {
                        match *command {
                            ooxml_text::PathCmd::MoveTo { x, y } => {
                                builder.move_to(x * unit, -y * unit)
                            }
                            ooxml_text::PathCmd::LineTo { x, y } => {
                                builder.line_to(x * unit, -y * unit)
                            }
                            ooxml_text::PathCmd::QuadTo { cx, cy, x, y } => {
                                builder.quad_to(cx * unit, -cy * unit, x * unit, -y * unit)
                            }
                            ooxml_text::PathCmd::CubicTo {
                                c1x,
                                c1y,
                                c2x,
                                c2y,
                                x,
                                y,
                            } => builder.cubic_to(
                                c1x * unit,
                                -c1y * unit,
                                c2x * unit,
                                -c2y * unit,
                                x * unit,
                                -y * unit,
                            ),
                            ooxml_text::PathCmd::Close => builder.close(),
                        }
                    }
                    builder.finish()
                });
                if let Some(path) = path {
                    let transform = tiny_skia::Transform::from_scale(size * scale, size * scale)
                        .post_translate(glyph.x as f32 * scale, glyph.y as f32 * scale);
                    pixmap.fill_path(path, &paint, tiny_skia::FillRule::Winding, transform, None);
                }
            }
        }
    });
    pixmap
}

fn main() {
    let path = std::env::args()
        .nth(1)
        .expect("usage: docx_engine_bench <file.docx> <output folder>");
    let out = std::env::args().nth(2).expect("an output folder");
    let bytes = std::fs::read(&path).unwrap();

    let started = Instant::now();
    let mut engine = Engine::open(&bytes).unwrap();
    engine.build_rest().unwrap();
    println!("open: {:.0} ms, {} pages", ms(started), engine.layout().pages().len());

    let at = target(&engine);
    let samples = type_at(&mut engine, &at, 200);
    println!(
        "fast path, 200 keystrokes in paragraph {} on page {}: p50 {:.2} ms, p95 {:.2} ms, max {:.2} ms (first {:.2} ms)",
        at.para,
        PAGE + 1,
        percentile(&samples, 0.5),
        percentile(&samples, 0.95),
        percentile(&samples, 1.0),
        samples[0],
    );
    let started = Instant::now();
    engine.flush().unwrap();
    println!(
        "full relayout on pause (flush), first after open: {:.0} ms",
        ms(started)
    );
    let caret = engine
        .layout()
        .caret(&Loc {
            offset: at.offset + 200,
            ..at.clone()
        })
        .unwrap();
    println!(
        "caret after the 200 x's: page {}, x {:.1}, y {:.1}",
        caret.page_index + 1,
        caret.x,
        caret.y
    );

    idle(&mut engine);
    let mut flushes = Vec::new();
    for _ in 0..5 {
        let at = target(&engine);
        type_at(&mut engine, &at, 20);
        let started = Instant::now();
        engine.flush().unwrap();
        flushes.push(ms(started));
        idle(&mut engine);
    }
    println!(
        "full relayout on pause after 20 more keystrokes, 5 times: p50 {:.0} ms, max {:.0} ms",
        percentile(&flushes, 0.5),
        percentile(&flushes, 1.0)
    );

    let mut engine = Engine::open(&bytes).unwrap();
    engine.build_rest().unwrap();
    idle(&mut engine);
    let cell = cell_target(&engine);
    let samples = type_at(&mut engine, &cell, 100);
    println!(
        "table cell, 100 keystrokes in {} on page {}: p50 {:.2} ms, p95 {:.2} ms, max {:.2} ms",
        cell.story,
        engine.layout().caret(&cell).unwrap().page_index + 1,
        percentile(&samples, 0.5),
        percentile(&samples, 0.95),
        percentile(&samples, 1.0),
    );
    engine.flush().unwrap();
    idle(&mut engine);

    let mut enters = Vec::new();
    let mut merges = Vec::new();
    let mut typed_after = Vec::new();
    let mut pauses = Vec::new();
    let mut idles = Vec::new();
    for _ in 0..5 {
        let at = target(&engine);
        engine.select(at.clone(), at);
        let started = Instant::now();
        engine.enter().unwrap();
        enters.push(ms(started));
        let (_, head) = engine.selection().unwrap().clone();
        typed_after.extend(type_at(&mut engine, &head, 10));
        let started = Instant::now();
        engine.flush().unwrap();
        pauses.push(ms(started));
        idles.push(idle(&mut engine));
        engine.select(head.clone(), head);
        let started = Instant::now();
        engine.backspace(false).unwrap();
        merges.push(ms(started));
        let started = Instant::now();
        engine.flush().unwrap();
        pauses.push(ms(started));
        idles.push(idle(&mut engine));
    }
    println!(
        "Enter mid-paragraph on page {}, 5 times: p50 {:.0} ms, max {:.0} ms; 10 keys typed after each: p50 {:.2} ms, p95 {:.2} ms, max {:.2} ms",
        PAGE + 1,
        percentile(&enters, 0.5),
        percentile(&enters, 1.0),
        percentile(&typed_after, 0.5),
        percentile(&typed_after, 0.95),
        percentile(&typed_after, 1.0),
    );
    println!(
        "Backspace merge at a paragraph start, 5 times: p50 {:.0} ms, max {:.0} ms",
        percentile(&merges, 0.5),
        percentile(&merges, 1.0)
    );
    println!(
        "full relayout on pause after each Enter and Backspace, 10 times: p50 {:.0} ms, max {:.0} ms",
        percentile(&pauses, 0.5),
        percentile(&pauses, 1.0)
    );
    println!(
        "idle work after each of those pauses (the edit mirror), 10 times: p50 {:.0} ms, max {:.0} ms",
        percentile(&idles, 0.5),
        percentile(&idles, 1.0)
    );

    let mut engine = Engine::open(&bytes).unwrap();
    engine.build_rest().unwrap();
    let at = target(&engine);
    type_at(&mut engine, &at, 20);
    let patched = engine.layout().pages()[PAGE].clone();
    engine.flush().unwrap();
    let relaid = engine.layout().pages()[PAGE].clone();
    let same = patched
        .primitives
        .iter()
        .zip(&relaid.primitives)
        .filter(|(a, b)| a == b)
        .count();
    println!(
        "page {} after 20 keystrokes: patched {} primitives, full relayout {}, {} identical",
        PAGE + 1,
        patched.primitives.len(),
        relaid.primitives.len(),
        same
    );
    let mut paths = HashMap::new();
    let patched = paint(&patched, &mut paths);
    let relaid = paint(&relaid, &mut paths);
    let differing = patched
        .pixels()
        .iter()
        .zip(relaid.pixels())
        .filter(|(a, b)| a != b)
        .count();
    let out = Path::new(&out);
    patched.save_png(out.join("page10-patched.png")).unwrap();
    relaid.save_png(out.join("page10-relayout.png")).unwrap();
    println!(
        "painted page {} at 2x from both lists: {} of {} pixels differ; wrote page10-patched.png and page10-relayout.png to {}",
        PAGE + 1,
        differing,
        patched.pixels().len(),
        out.display()
    );
}
