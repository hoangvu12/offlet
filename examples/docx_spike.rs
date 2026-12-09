use std::collections::BTreeMap;
use std::time::Instant;

use betteroffice_docx::fonts::{FontLoading, FontManager, FontSource, LastResortOffice};
use docx_edit::{EditCtx, EngineSession, FormatPolicy, GeometryRead, Loc, Position};
use docx_layout::display_list::{DisplayList, GlyphRunPrimitive, Primitive};
use docx_layout::measure_blocks::FontRequirement;
use serde_json::{Value, json};

struct Opened {
    engine: EngineSession,
    chains: BTreeMap<String, Vec<u32>>,
    package: Value,
}

fn chain_key(family: &str, bold: bool, italic: bool) -> String {
    format!(
        "{}|{}|{}",
        family.trim().to_lowercase(),
        u8::from(bold),
        u8::from(italic)
    )
}

thread_local! {
    static CHAINS: std::cell::RefCell<Option<BTreeMap<String, Vec<u32>>>> = const { std::cell::RefCell::new(None) };
}

fn resolve_fonts(engine: &EngineSession, request: &str) -> BTreeMap<String, Vec<u32>> {
    if let Some(chains) = CHAINS.with_borrow(Clone::clone) {
        return chains;
    }
    let chains = resolve_font_chains(
        &engine.layout_font_requirements_json(request).unwrap(),
        |bytes, family| {
            let base = docx_layout::register_measure_font_bytes(bytes).unwrap();
            docx_layout::register_substitute_measure_font_id(base, family).unwrap()
        },
    );
    CHAINS.set(Some(chains.clone()));
    chains
}

fn resolve_font_chains(
    requirements: &str,
    mut register: impl FnMut(Vec<u8>, &str) -> u32,
) -> BTreeMap<String, Vec<u32>> {
    let manager = FontManager::new(&FontSource::default(), FontLoading::default()).unwrap();
    let requirements: Vec<Value> = serde_json::from_str(requirements).unwrap();
    let mut chains = BTreeMap::new();
    for value in &requirements {
        let requirement = FontRequirement {
            key: value["key"].as_str().unwrap_or_default().to_owned(),
            family: value["family"].as_str().unwrap_or("Calibri").to_owned(),
            bold: value["bold"].as_bool().unwrap_or(false),
            italic: value["italic"].as_bool().unwrap_or(false),
            scripts: value["scripts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|script| script.as_str().map(str::to_owned))
                .collect(),
            characters: Default::default(),
        };
        let family = if requirement.family.trim().is_empty() {
            "Calibri"
        } else {
            requirement.family.as_str()
        };
        let (faces, _) = manager.resolve_with_glyph_fallback(
            family,
            requirement.bold,
            requirement.italic,
            &requirement.scripts,
            LastResortOffice::Word,
        );
        let chain: Vec<u32> = faces
            .iter()
            .map(|face| {
                register(
                    face.load().unwrap(),
                    face.measure_as.as_deref().unwrap_or(family),
                )
            })
            .collect();
        chains.insert(
            chain_key(&requirement.family, requirement.bold, requirement.italic),
            chain,
        );
    }
    if let Some(head) = chains
        .get(&chain_key("Calibri", false, false))
        .and_then(|chain| chain.first().copied())
    {
        chains.insert(
            docx_layout::display_list::PARAGRAPH_MARK_FACE.to_owned(),
            vec![head],
        );
    }
    chains
}

fn package_and_request(bytes: &[u8]) -> (Value, Value) {
    let package = docx_parse::parse_docx_s9_wire(
        bytes,
        docx_parse::S9ParseOptions {
            detect_variables: false,
            source_ordinals: true,
            ..Default::default()
        },
    )
    .unwrap()
    .document
    .package;
    let package = serde_json::to_value(package).unwrap();
    let mut request = docx_edit::layout_request::region_layout_request(&package, 24.0);
    request["measurement"] = docx_edit::layout_request::measurement(&package);
    request["bodyStory"] = json!("body");
    (package, request)
}

fn open(bytes: &[u8], window: Option<std::ops::Range<usize>>) -> Opened {
    let engine = EngineSession::new(1);
    docx_edit::seed_from_docx(engine.doc(), bytes).unwrap();
    let (package, mut request) = package_and_request(bytes);
    let chains = resolve_fonts(&engine, &request.to_string());
    request["measurement"]["fontChains"] = json!(chains);
    let request = request.to_string();
    engine.set_local_lowering(true);
    if window.is_some() {
        engine.set_display_window(window);
        engine.set_windowed_incremental_builds(true);
    }
    engine
        .layout_document_with_regions_retained(&request)
        .unwrap();
    let headers_footers = engine.retained_headers_footers_json().unwrap();
    let mut extras = json!({ "fontChains": chains });
    if let Some(headers_footers) = headers_footers {
        extras["headersFooters"] = serde_json::from_str(&headers_footers).unwrap();
    }
    engine
        .build_display_list_frame(&extras.to_string(), 0)
        .unwrap();
    Opened {
        engine,
        chains,
        package,
    }
}

fn page_count(engine: &EngineSession) -> usize {
    engine.with_display_list(|list| list.pages.len()).unwrap()
}

fn body_glyph_runs(list: &DisplayList, page: usize) -> Vec<&GlyphRunPrimitive> {
    list.pages[page]
        .primitives
        .iter()
        .filter_map(|primitive| match primitive {
            Primitive::GlyphRun(run) if run.attrs.doc_start.is_some() && !run.glyphs.is_empty() => {
                Some(run)
            }
            _ => None,
        })
        .collect()
}

struct Outline {
    paragraphs: Vec<(String, String, u64, u64)>,
}

impl Outline {
    fn of(engine: &EngineSession) -> Self {
        let GeometryRead::Value(stories) = engine.doc().geometry_position_outline("body") else {
            panic!("position outline unavailable");
        };
        let mut paragraphs = Vec::new();
        for (story, outline) in stories {
            for paragraph in outline.paragraphs {
                assert!(
                    paragraph.controls.is_empty(),
                    "inline controls are out of scope for the spike"
                );
                paragraphs.push((
                    story.clone(),
                    paragraph.para_id,
                    outline.content_start + paragraph.display_start,
                    paragraph.length,
                ));
            }
        }
        paragraphs.sort_by_key(|paragraph| paragraph.2);
        Self { paragraphs }
    }

    fn loc(&self, pos: i64) -> Option<Loc> {
        let pos = u64::try_from(pos).ok()?;
        let at = self
            .paragraphs
            .partition_point(|paragraph| paragraph.2 <= pos);
        let (story, para, start, length) = self.paragraphs.get(at.checked_sub(1)?)?;
        let content = start + 1;
        (pos >= content && pos <= content + length).then(|| Loc {
            story: story.clone(),
            para: para.clone(),
            offset: u32::try_from(pos - content).unwrap(),
        })
    }

    fn pos(&self, loc: &Loc) -> Option<i64> {
        self.paragraphs
            .iter()
            .find(|paragraph| paragraph.0 == loc.story && paragraph.1 == loc.para)
            .map(|(_, _, start, _)| (start + 1 + u64::from(loc.offset)) as i64)
    }
}

fn percentile(samples: &mut [f64], fraction: f64) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[((samples.len() as f64 - 1.0) * fraction).round() as usize]
}

fn ms(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1000.0
}

fn typing_target(opened: &Opened) -> (Loc, Position) {
    let outline = Outline::of(&opened.engine);
    opened
        .engine
        .with_display_list(|list| {
            let runs = body_glyph_runs(list, 9);
            let run = runs
                .iter()
                .skip(runs.len() / 2)
                .find(|run| run.attrs.cell.is_none() && run.text.trim().len() == 1)
                .expect("a body glyph on page 10");
            let loc = outline
                .loc(run.attrs.doc_start.unwrap())
                .expect("the run maps to a story offset");
            let position = opened.engine.doc().locate(&loc).unwrap();
            (loc, position)
        })
        .unwrap()
}

fn report(label: &str, samples: &mut [f64]) -> (f64, f64) {
    let p50 = percentile(samples, 0.5);
    let p95 = percentile(samples, 0.95);
    let max = percentile(samples, 1.0);
    println!("typing [{label}]: p50 {p50:.2} ms, p95 {p95:.2} ms, max {max:.2} ms");
    (p50, p95)
}

fn assert_typed(doc: &docx_edit::EditingDoc, loc: &Loc, label: &str) {
    let paragraph = doc
        .paragraphs(&loc.story)
        .unwrap()
        .into_iter()
        .find(|p| p.para_id == loc.para)
        .unwrap();
    assert!(
        paragraph.text.contains(&"x".repeat(200)),
        "{label}: the 200 x's are in the paragraph"
    );
}

fn type_on_engine(opened: &Opened, label: &str, mut keystroke: impl FnMut(&Position, u64)) {
    let (loc, position) = typing_target(opened);
    let pages = page_count(&opened.engine);
    let before = opened.engine.stats();
    let mut samples = Vec::with_capacity(200);
    for index in 0..200u32 {
        let at = Position::new(position.story.clone(), position.index + index);
        let started = Instant::now();
        let epoch = opened
            .engine
            .resident_caret_snapshot(None)
            .unwrap()
            .frame_epoch;
        keystroke(&at, epoch);
        samples.push(ms(started));
    }
    assert_typed(opened.engine.doc(), &loc, label);
    report(label, &mut samples);
    let after = opened.engine.stats();
    println!(
        "  at paragraph {} offset {}; pages {pages} -> {}; resident measure calls {}, reused blocks {}, incremental paginations {}/{}, incremental display builds {}/{}, rebuilt display pages {}",
        loc.para,
        loc.offset,
        page_count(&opened.engine),
        after.resident_measure_calls - before.resident_measure_calls,
        after.resident_reused_blocks - before.resident_reused_blocks,
        after.incremental_pagination_calls - before.incremental_pagination_calls,
        after.pagination_calls - before.pagination_calls,
        after.incremental_display_builds - before.incremental_display_builds,
        after.display_builds - before.display_builds,
        after.rebuilt_display_pages - before.rebuilt_display_pages,
    );
}

fn insert_x(engine: &EngineSession, at: &Position) {
    engine
        .doc()
        .insert_text(
            &EditCtx::local("", ""),
            at.clone(),
            "x",
            FormatPolicy::Inherit,
        )
        .unwrap();
}

fn engine_profile(profile: &docx_edit::engine::EngineApplyProfile) -> Value {
    json!({
        "lowerMs": profile.lower_ms,
        "measureMs": profile.measure_ms,
        "paginateMs": profile.paginate_ms,
        "displayInputMs": profile.display_input_ms,
        "displayBuildMs": profile.display_build_ms,
        "displayFinalizeMs": profile.display_finalize_ms,
        "encodeMs": profile.encode_ms,
    })
}

fn print_profile(profiles: &[Value]) {
    for stage in [
        "selectionMs",
        "editMs",
        "lowerMs",
        "measureMs",
        "paginateMs",
        "displayInputMs",
        "displayBuildMs",
        "displayFinalizeMs",
        "encodeMs",
    ] {
        let mut values: Vec<f64> = profiles
            .iter()
            .filter_map(|profile| profile[stage].as_f64())
            .collect();
        if values.is_empty() {
            continue;
        }
        let p50 = percentile(&mut values, 0.5);
        let p95 = percentile(&mut values, 0.95);
        println!("  stage {stage:<18} p50 {p50:6.2} ms  p95 {p95:6.2} ms");
    }
}

fn typing_path_a(bytes: &[u8], window: bool) {
    let suffix = if window {
        ", display window pages 8..12"
    } else {
        ""
    };
    let opened = open(bytes, window.then_some(8..12));
    let mut frame_bytes = Vec::new();
    type_on_engine(
        &opened,
        &format!("A: insert_text + apply_and_layout{suffix}"),
        |at, epoch| {
            insert_x(&opened.engine, at);
            let frame = opened.engine.apply_and_layout(&at.story, epoch).unwrap();
            frame_bytes.push(frame.len());
        },
    );
    frame_bytes.sort_unstable();
    println!(
        "  FrameDelta bytes per keystroke: p50 {}, max {}",
        frame_bytes[100], frame_bytes[199]
    );
    let opened = open(bytes, window.then_some(8..12));
    let mut profiles = Vec::new();
    type_on_engine(&opened, &format!("A: profiled{suffix}"), |at, epoch| {
        insert_x(&opened.engine, at);
        let clock = Instant::now();
        let (_, profile) = opened
            .engine
            .apply_and_layout_profiled(&at.story, epoch, &mut || ms(clock))
            .unwrap();
        profiles.push(engine_profile(&profile));
    });
    print_profile(&profiles);
}

fn typing_path_b(bytes: &[u8], target: &Loc, window: bool) {
    use docx_edit::session::{EditSessionCore, Host};
    use std::sync::Arc;
    let started = Instant::now();
    let host = Host::new(
        Arc::new(|| 1_765_000_000_000),
        Arc::new(|| 49),
        Arc::new(move || started.elapsed().as_secs_f64() * 1000.0),
    );
    let session = EditSessionCore::new(2, host);
    session.seed_from_docx(bytes, None).unwrap();
    let (_, mut request) = package_and_request(bytes);
    let chains = resolve_font_chains(
        &session
            .layout_font_requirements_json(&request.to_string())
            .unwrap(),
        |bytes, family| {
            let base = session.register_measure_font(bytes).unwrap();
            session
                .register_substitute_measure_font(base, family)
                .unwrap()
        },
    );
    request["measurement"]["fontChains"] = json!(chains);
    session.set_local_lowering(true);
    if window {
        session.set_display_window(8, 12);
        session.set_windowed_incremental_builds(true);
    }
    session
        .layout_document_with_regions_retained(&request.to_string())
        .unwrap();
    let mut extras = json!({ "fontChains": chains });
    if let Some(headers_footers) = session.retained_headers_footers_json().unwrap() {
        extras["headersFooters"] = serde_json::from_str(&headers_footers).unwrap();
    }
    session
        .build_display_list_frame(&extras.to_string(), 0.0)
        .unwrap();
    session
        .set_selection(
            &target.story,
            &target.para,
            target.offset,
            &target.para,
            target.offset,
        )
        .unwrap();
    let frame_epoch = || {
        let snapshot: Value =
            serde_json::from_str(&session.resident_caret_snapshot_json().unwrap()).unwrap();
        snapshot["frameEpoch"].as_f64().unwrap()
    };
    let label = if window {
        "B: EditSessionCore::apply_input_profiled, display window pages 8..12"
    } else {
        "B: EditSessionCore::apply_input_profiled"
    };
    let mut samples = Vec::with_capacity(200);
    let mut profiles = Vec::with_capacity(200);
    let mut frame_bytes = Vec::with_capacity(200);
    for _ in 0..200 {
        let epoch = frame_epoch();
        let started = Instant::now();
        frame_bytes.push(session.apply_input_profiled("x", epoch).unwrap().len());
        samples.push(ms(started));
        profiles.push(serde_json::from_str::<Value>(&session.apply_input_profile_json()).unwrap());
    }
    let paragraph = session.paragraphs(&target.story).unwrap();
    assert!(
        paragraph.contains(&"x".repeat(200)),
        "{label}: the 200 x's are in the paragraph"
    );
    report(label, &mut samples);
    frame_bytes.sort_unstable();
    println!(
        "  FrameDelta bytes per keystroke: p50 {}, max {}",
        frame_bytes[100], frame_bytes[199]
    );
    print_profile(&profiles);
}

fn main() {
    let path = std::env::args()
        .nth(1)
        .expect("usage: docx_spike <file.docx>");
    let bytes = std::fs::read(&path).unwrap();
    let only = std::env::args().nth(2).unwrap_or_default();

    let started = Instant::now();
    let opened = open(&bytes, None);
    println!(
        "open: {:.0} ms to seed, lay out and build the display list; {} pages; {} paragraphs in body",
        ms(started),
        page_count(&opened.engine),
        opened.engine.doc().paragraphs("body").unwrap().len()
    );
    let started = Instant::now();
    drop(open(&bytes, None));
    println!(
        "open again (fonts already registered): {:.0} ms",
        ms(started)
    );

    if only.is_empty() || only == "typing" {
        let (target, _) = typing_target(&opened);
        typing_path_a(&bytes, false);
        typing_path_a(&bytes, true);
        typing_path_b(&bytes, &target, false);
        typing_path_b(&bytes, &target, true);
    }
    if only.is_empty() || only == "hit" {
        hit_testing(&opened);
    }
    if only.is_empty() || only == "save" {
        let out = std::path::Path::new(&path).with_extension("saved.docx");
        save_spike(&bytes, out.to_str().unwrap());
    }
    if only.is_empty() || only == "paint" {
        painting(&opened);
    }
}

struct Lcg(u64);

impl Lcg {
    fn next(&mut self, below: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) as usize) % below
    }
}

fn hit_testing(opened: &Opened) {
    use docx_layout::hit::{HitRegion, caret_rect, hit_test_regions};
    let outline = Outline::of(&opened.engine);
    let texts: BTreeMap<(String, String), Vec<u16>> = outline
        .paragraphs
        .iter()
        .map(|(story, _, _, _)| story.clone())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .flat_map(|story| {
            opened
                .engine
                .doc()
                .paragraphs(&story)
                .unwrap()
                .into_iter()
                .map(move |p| ((story.clone(), p.para_id), p.text.encode_utf16().collect()))
        })
        .collect();
    let mut random = Lcg(49);
    let mut checked = 0;
    let mut in_cells = 0;
    let mut timings = Vec::new();
    opened.engine.with_display_list(|list| {
        while checked < 100 {
            let page = random.next(list.pages.len());
            let runs: Vec<_> = body_glyph_runs(list, page)
                .into_iter()
                .filter(|run| run.text.chars().all(char::is_alphanumeric))
                .filter(|run| checked < 80 || run.attrs.cell.is_some())
                .collect();
            if runs.is_empty() {
                continue;
            }
            let run = runs[random.next(runs.len())];
            let glyph = &run.glyphs[0];
            let x = glyph.x + glyph.advance * 0.25;
            let y = glyph.y - run.size * 0.3;
            let started = Instant::now();
            let hit = hit_test_regions(list, page, x, y).expect("a hit on a glyph");
            assert_eq!(hit.region, HitRegion::Body);
            let pos = hit.pos.expect("a document position");
            let loc = outline
                .loc(pos)
                .expect("the position maps to a story offset");
            let back = outline.pos(&loc).unwrap();
            let caret = caret_rect(list, back).expect("a caret rectangle");
            timings.push(ms(started));
            let text = &texts[&(loc.story.clone(), loc.para.clone())];
            let at = String::from_utf16_lossy(&text[loc.offset as usize..loc.offset as usize + 1]);
            assert_eq!(
                at, run.text,
                "page {page} ({x:.1},{y:.1}): the offset holds the clicked character"
            );
            assert_eq!(caret.page_index, page);
            assert!(
                (caret.x - glyph.x).abs() < 0.5,
                "page {page}: caret x {} vs glyph x {}",
                caret.x,
                glyph.x
            );
            assert!(caret.y <= glyph.y && glyph.y <= caret.y + caret.height);
            if loc.story != "body" {
                in_cells += 1;
            }
            checked += 1;
        }
    });
    let p50 = percentile(&mut timings, 0.5);
    let p95 = percentile(&mut timings, 0.95);
    println!(
        "hit test: 100 random glyph clicks ({in_cells} in table cells) -> hit_test_regions -> story offset -> caret_rect; every caret landed on the clicked glyph's left edge and the offset held that character; p50 {p50:.3} ms, p95 {p95:.3} ms per round trip"
    );
}

fn body_paragraphs_with_text(doc: &docx_edit::EditingDoc) -> Vec<docx_edit::ParagraphSnapshot> {
    doc.paragraphs("body")
        .unwrap()
        .into_iter()
        .filter(|p| p.text.len() > 200 && !p.properties.contains_key("pStyle"))
        .collect()
}

struct SaveEdits {
    edited: String,
    bolded: String,
    split: String,
    cell_story: String,
    commented: String,
}

fn apply_save_edits(doc: &docx_edit::EditingDoc, comment_body: Option<yrs::Any>) -> SaveEdits {
    use docx_edit::{SimpleFormat, StoryRange};
    let ctx = EditCtx::local("Offlet", "2026-12-09T00:00:00Z");
    let paragraphs = body_paragraphs_with_text(doc);
    let at = |para: &str, offset: u32| {
        doc.locate(&Loc {
            story: "body".into(),
            para: para.into(),
            offset,
        })
        .unwrap()
    };
    let edited = paragraphs[20].para_id.clone();
    doc.insert_text(
        &ctx,
        at(&edited, 10),
        "EDITED-TEXT-W0 ",
        FormatPolicy::Inherit,
    )
    .unwrap();
    let bolded = paragraphs[30].para_id.clone();
    let start = at(&bolded, 0);
    doc.toggle_format(
        &ctx,
        StoryRange::new("body", start.index, start.index + 20),
        SimpleFormat::Bold,
    )
    .unwrap();
    let split = paragraphs[40].para_id.clone();
    let end = paragraphs[40].text.encode_utf16().count() as u32;
    let receipt = doc.split_paragraph(&ctx, at(&split, end), None).unwrap();
    let inserted = receipt.second_para_id.clone();
    doc.insert_text(
        &ctx,
        at(&inserted, 0),
        "NEW-PARAGRAPH-W0 inserted by the spike.",
        FormatPolicy::Inherit,
    )
    .unwrap();
    let cell_story = "body:t0:r1c0".to_owned();
    doc.insert_text(
        &ctx,
        Position::new(&cell_story, 0),
        "CELL-EDIT-W0 ",
        FormatPolicy::Inherit,
    )
    .unwrap();
    let commented = paragraphs[50].para_id.clone();
    if let Some(body) = comment_body {
        let start = at(&commented, 0);
        doc.add_comment(
            &[StoryRange::new("body", start.index, start.index + 30)],
            "Offlet",
            "2026-12-09T00:00:00Z",
            body,
        )
        .unwrap();
    }
    SaveEdits {
        edited,
        bolded,
        split,
        cell_story,
        commented,
    }
}

fn paragraph_segments(
    doc: &docx_edit::EditingDoc,
    story: &str,
    para: &str,
) -> Option<Vec<docx_edit::StorySegment>> {
    let mut current = Vec::new();
    for segment in doc.story_segments(story).ok()? {
        let closes = match &segment.content {
            docx_edit::SegmentContent::Pilcrow(properties) => Some(properties.para_id == para),
            _ => None,
        };
        current.push(segment);
        match closes {
            Some(true) => return Some(current),
            Some(false) => current.clear(),
            None => {}
        }
    }
    None
}

fn s13_paragraph_ids(
    plan: docx_edit::ParagraphSavePlan,
) -> docx_parse::serializer::S13ParagraphIds {
    use docx_parse::serializer::paragraph_ids::{S13TouchedPart, S13WholePart};
    use docx_parse::serializer::{
        S13ParagraphId, S13ParagraphIds, S13PatchedPart, S13SpliceAnchor, S13SplicedPart,
    };
    S13ParagraphIds {
        removed_comment_ids: Vec::new(),
        section_edits: None,
        assignments: plan
            .assignments
            .into_iter()
            .map(|(part, ordinal, para_id)| S13ParagraphId {
                part,
                ordinal,
                para_id,
            })
            .collect(),
        patched_parts: plan
            .patched_parts
            .into_iter()
            .map(|(part, para_ids)| S13PatchedPart { part, para_ids })
            .collect(),
        spliced_parts: plan
            .spliced_parts
            .into_iter()
            .map(|part| S13SplicedPart {
                part: part.part,
                sha256: part.sha256,
                paragraphs: part
                    .paragraphs
                    .into_iter()
                    .map(|(ordinal, _)| ordinal)
                    .collect(),
                changed: part.changed,
                inserted: part
                    .inserted
                    .into_iter()
                    .map(|anchor| match anchor {
                        docx_edit::SpliceAnchor::Before(ordinal) => {
                            S13SpliceAnchor::Before(ordinal)
                        }
                        docx_edit::SpliceAnchor::After(ordinal) => S13SpliceAnchor::After(ordinal),
                    })
                    .collect(),
                removed: part.removed,
                paragraph_patches: part.paragraph_patches,
                legacy_paragraphs: part.legacy_paragraphs,
                table_patches: part.table_patches,
                format_only: part.format_only,
            })
            .collect(),
        whole_parts: plan
            .whole_parts
            .into_iter()
            .map(|part| S13WholePart {
                part: part.part,
                sha256: part.sha256,
                changed: part.changed,
            })
            .collect(),
        touched_parts: plan
            .touched_parts
            .into_iter()
            .map(|(part, touched)| S13TouchedPart { part, touched })
            .collect(),
    }
}

fn any_to_json(value: &yrs::Any) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

fn run_formatting(attributes: &BTreeMap<String, yrs::Any>, defaults: &Value) -> Value {
    let mut formatting = serde_json::Map::new();
    for (key, model) in [("bold", "bold"), ("italic", "italic"), ("strike", "strike")] {
        if attributes.get(key).map(any_to_json) == Some(Value::Bool(true)) {
            formatting.insert(model.to_owned(), Value::Bool(true));
        }
    }
    if let Some(size) = attributes.get("fontSize").map(any_to_json) {
        let half_points = size["size"].as_f64();
        if half_points.is_some() && half_points != defaults["fontSize"].as_f64() {
            formatting.insert("fontSize".into(), json!(half_points));
            formatting.insert("fontSizeCs".into(), json!(size["sizeCs"].as_f64()));
        }
    }
    if let Some(family) = attributes.get("fontFamily").map(any_to_json)
        && family["ascii"] != defaults["fontFamily"]["ascii"]
    {
        formatting.insert("fontFamily".into(), family);
    }
    Value::Object(formatting)
}

struct CommentSpan {
    id: f64,
    start: Option<u32>,
    end: Option<u32>,
}

fn paragraph_content(segments: &[docx_edit::StorySegment], comments: &[CommentSpan]) -> Vec<Value> {
    let defaults = segments
        .iter()
        .find_map(|segment| match &segment.content {
            docx_edit::SegmentContent::Pilcrow(properties) => properties
                .values
                .get("defaultTextFormatting")
                .map(any_to_json),
            _ => None,
        })
        .unwrap_or(Value::Null);
    let mut content = Vec::new();
    let mut offset = 0u32;
    let markers = |at: u32, content: &mut Vec<Value>| {
        for comment in comments {
            if comment.start == Some(at) {
                content.push(json!({"type": "commentRangeStart", "id": comment.id}));
            }
            if comment.end == Some(at) {
                content.push(json!({"type": "commentRangeEnd", "id": comment.id}));
                content.push(
                    json!({"type": "run", "formatting": {"styleId": "CommentReference"},
                    "content": [{"type": "commentReference", "id": comment.id}]}),
                );
            }
        }
    };
    for segment in segments {
        match &segment.content {
            docx_edit::SegmentContent::Text(text) => {
                let formatting = run_formatting(&segment.attributes, &defaults);
                let units: Vec<u16> = text.encode_utf16().collect();
                let mut cuts: Vec<u32> = comments
                    .iter()
                    .flat_map(|comment| [comment.start, comment.end])
                    .flatten()
                    .filter(|&at| at > offset && at < offset + units.len() as u32)
                    .collect();
                cuts.sort_unstable();
                cuts.dedup();
                let mut from = offset;
                for to in cuts.into_iter().chain([offset + units.len() as u32]) {
                    markers(from, &mut content);
                    let piece = String::from_utf16(
                        &units[(from - offset) as usize..(to - offset) as usize],
                    )
                    .unwrap();
                    content.push(json!({"type": "run", "formatting": formatting,
                        "content": [{"type": "text", "text": piece, "preserveSpace": true}]}));
                    from = to;
                }
                offset += units.len() as u32;
            }
            docx_edit::SegmentContent::Pilcrow(_) => markers(offset, &mut content),
            docx_edit::SegmentContent::OtherEmbed { kind, .. } => {
                panic!("the spike mapping has no model for inline {kind} embeds")
            }
        }
    }
    content
}

fn find_ordinal_mut(value: &mut Value, ordinal: u32) -> Option<&mut Value> {
    let found =
        value["type"] == "paragraph" && value["sourceOrdinal"].as_u64() == Some(u64::from(ordinal));
    if found {
        return Some(value);
    }
    match value {
        Value::Object(object) => object
            .values_mut()
            .find_map(|child| find_ordinal_mut(child, ordinal)),
        Value::Array(items) => items
            .iter_mut()
            .find_map(|item| find_ordinal_mut(item, ordinal)),
        _ => None,
    }
}

fn story_names(doc: &docx_edit::EditingDoc) -> Vec<String> {
    let GeometryRead::Value(stories) = doc.geometry_position_outline("body") else {
        panic!("position outline unavailable");
    };
    stories.into_keys().collect()
}

fn build_save_request(
    doc: &docx_edit::EditingDoc,
    package: &Value,
) -> docx_parse::serializer::S13SaveRequest {
    let plan = doc.paragraph_save_plan();
    let body_part = plan
        .spliced_parts
        .iter()
        .find(|part| part.part == "word/document.xml")
        .cloned()
        .expect("the body part splices");
    let mut ids = s13_paragraph_ids(plan);
    let mut document = package["document"].clone();
    document.as_object_mut().unwrap().remove("sections");

    let model_ids: Vec<f64> = document["comments"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|comment| comment["id"].as_f64())
        .collect();
    let mut next_id = model_ids.iter().copied().fold(-1.0, f64::max) + 1.0;
    let mut new_comments: Vec<(f64, docx_edit::CommentInfo)> = Vec::new();
    for comment in doc.list_comments().unwrap() {
        if comment
            .id
            .parse::<f64>()
            .is_ok_and(|id| model_ids.contains(&id))
        {
            continue;
        }
        new_comments.push((next_id, comment));
        next_id += 1.0;
    }

    let stories = story_names(doc);
    let rebuild = |key: &str, spans: &[CommentSpan]| -> Vec<Value> {
        let segments = stories
            .iter()
            .find_map(|story| paragraph_segments(doc, story, key))
            .expect("the paragraph is in a story");
        paragraph_content(&segments, spans)
    };
    let spans_in = |para: &str| -> Vec<CommentSpan> {
        new_comments
            .iter()
            .flat_map(|(id, comment)| {
                comment.ranges.iter().filter_map(move |range| {
                    let start = (range.start.para == para).then_some(range.start.offset);
                    let end = (range.end.para == para).then_some(range.end.offset);
                    (start.is_some() || end.is_some()).then_some(CommentSpan {
                        id: *id,
                        start,
                        end,
                    })
                })
            })
            .collect()
    };

    let commented: Vec<String> = new_comments
        .iter()
        .flat_map(|(_, comment)| comment.ranges.iter())
        .flat_map(|range| [range.start.para.clone(), range.end.para.clone()])
        .collect();
    for (ordinal, key) in &body_part.paragraphs {
        let changed = body_part.changed.contains(ordinal);
        if !changed && !commented.contains(key) {
            continue;
        }
        let content = rebuild(key, &spans_in(key));
        let paragraph = find_ordinal_mut(&mut document["content"], *ordinal)
            .expect("the model holds the changed paragraph");
        paragraph["content"] = Value::Array(content);
    }

    let known: std::collections::HashSet<&str> = body_part
        .paragraphs
        .iter()
        .map(|(_, key)| key.as_str())
        .collect();
    let mut previous = None;
    let mut insertions = Vec::new();
    for paragraph in doc.paragraphs("body").unwrap() {
        if known.contains(paragraph.para_id.as_str()) {
            previous = body_part
                .paragraphs
                .iter()
                .find(|(_, key)| *key == paragraph.para_id)
                .map(|(ordinal, _)| *ordinal);
            continue;
        }
        let after = previous.expect("a new paragraph follows a source paragraph");
        insertions.push((
            after,
            rebuild(&paragraph.para_id, &spans_in(&paragraph.para_id)),
        ));
    }
    for (after, content) in insertions.into_iter().rev() {
        let blocks = document["content"].as_array_mut().unwrap();
        let at = blocks
            .iter()
            .position(|block| block["sourceOrdinal"].as_u64() == Some(u64::from(after)))
            .expect("new paragraphs follow a top-level source paragraph in the spike");
        let mut paragraph = json!({"type": "paragraph", "content": content});
        if let Some(formatting) = blocks[at].get("formatting") {
            paragraph["formatting"] = formatting.clone();
        }
        blocks.insert(at + 1, paragraph);
    }

    if !new_comments.is_empty() {
        let comments = document["comments"].as_array_mut().unwrap();
        for (id, comment) in &new_comments {
            let text = match &comment.body {
                yrs::Any::String(text) => text.to_string(),
                other => panic!("spike comment bodies are plain text, got {other:?}"),
            };
            comments.push(json!({
                "id": id,
                "author": comment.author,
                "date": comment.date,
                "initials": "OF",
                "content": [{"type": "paragraph", "formatting": {"styleId": "CommentText"},
                    "content": [{"type": "run", "content": [{"type": "text", "text": text}]}]}],
                "paletteIndex": 0.0,
                "status": "active",
            }));
        }
        ids.patched_parts
            .retain(|part| part.part != "word/comments.xml");
    }

    let wire = |key: &str| package[key].clone();
    serde_json::from_value(json!({
        "determinism": {"seed": "0".repeat(64), "now": "2026-12-09T00:00:00.000Z"},
        "document": document,
        "headerEntries": wire("headerEntries"),
        "footerEntries": wire("footerEntries"),
        "footnotes": wire("footnotes"),
        "endnotes": wire("endnotes"),
        "footnoteSeparators": wire("footnoteSeparators"),
        "endnoteSeparators": wire("endnoteSeparators"),
        "relationshipEntries": wire("relationshipEntries"),
        "numbering": wire("numbering"),
        "options": {"updateModifiedDate": false},
        "paragraphIds": serde_json::to_value(ids).unwrap(),
    }))
    .unwrap()
}

fn zip_entries(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
    ooxml_opc::unzip_parts(bytes).unwrap().into_iter().collect()
}

fn paragraph_spans(xml: &str) -> Vec<&str> {
    let mut spans = Vec::new();
    let mut at = 0;
    while let Some(found) = xml[at..].find("<w:p") {
        let start = at + found;
        at = start + 4;
        if !matches!(xml.as_bytes().get(at), Some(b' ' | b'>')) {
            continue;
        }
        let end = at + xml[at..].find("</w:p>").unwrap() + 6;
        spans.push(&xml[start..end]);
        at = end;
    }
    spans
}

fn save_spike(bytes: &[u8], out: &str) {
    let opened = open(bytes, None);
    let doc = opened.engine.doc();
    let edits = apply_save_edits(
        doc,
        Some(yrs::Any::from("COMMENT-W0 added by the Offlet spike")),
    );
    let started = Instant::now();
    let request = build_save_request(doc, &opened.package);
    let mapped = ms(started);
    let parts = ooxml_opc::unzip_parts(bytes).unwrap();
    let started = Instant::now();
    let (saved, report) =
        docx_parse::serializer::write_docx_s13_parts_with_report(request, &parts, Some(bytes))
            .unwrap();
    println!(
        "save: mapping {mapped:.1} ms, write_docx_s13 {:.1} ms, {} bytes",
        ms(started),
        saved.len()
    );
    println!("save report: {report:?}");
    assert!(
        report.structure_dropped.is_empty(),
        "the save drops nothing"
    );
    std::fs::write(out, &saved).unwrap();

    let reopened = betteroffice_docx::Document::open(&saved).unwrap();
    let text_of = |para: &str| {
        reopened
            .paragraphs()
            .into_iter()
            .find(|p| p.para_id.as_deref() == Some(para))
            .map(betteroffice_docx::get_paragraph_text)
    };
    let all_text: Vec<String> = reopened
        .paragraphs()
        .into_iter()
        .map(betteroffice_docx::get_paragraph_text)
        .collect();
    assert!(text_of(&edits.edited).unwrap().contains("EDITED-TEXT-W0 "));
    assert!(text_of(&edits.split).is_some());
    let inserted = all_text
        .iter()
        .position(|text| text == "NEW-PARAGRAPH-W0 inserted by the spike.")
        .expect("the new paragraph is saved");
    let split_at = reopened
        .paragraphs()
        .into_iter()
        .position(|p| p.para_id.as_deref() == Some(edits.split.as_str()))
        .unwrap();
    assert_eq!(
        inserted,
        split_at + 1,
        "the new paragraph follows the split one"
    );
    assert!(
        all_text
            .iter()
            .any(|text| text.starts_with("CELL-EDIT-W0 T2 r1c1"))
    );
    let bold = reopened
        .paragraphs()
        .into_iter()
        .find(|p| p.para_id.as_deref() == Some(edits.bolded.as_str()))
        .map(|p| serde_json::to_value(p).unwrap())
        .unwrap();
    let first_run = &bold["content"][0];
    assert_eq!(
        first_run["content"][0]["text"],
        json!("Voluptate nisi culpa")
    );
    assert_ne!(first_run["formatting"]["bold"], json!(true));
    assert_eq!(bold["content"][1]["formatting"]["bold"], json!(true));
    let comments = serde_json::to_value(&reopened.model().body.comments).unwrap();
    let comment = comments
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["author"] == "Offlet")
        .expect("the new comment is saved");
    assert!(
        comment
            .to_string()
            .contains("COMMENT-W0 added by the Offlet spike")
    );
    let anchored = reopened
        .paragraphs()
        .into_iter()
        .find(|p| p.para_id.as_deref() == Some(edits.commented.as_str()))
        .map(|p| serde_json::to_value(p).unwrap())
        .unwrap();
    assert_eq!(anchored["content"][0]["type"], json!("commentRangeStart"));
    assert_eq!(anchored["content"][0]["id"], comment["id"]);
    println!(
        "reopened with Document::open: edited text, bold range, new paragraph after {}, cell {} and comment {} (anchored on {}) are all present",
        edits.split, edits.cell_story, comment["id"], edits.commented
    );

    let before = zip_entries(bytes);
    let after = zip_entries(&saved);
    let changed: Vec<&String> = before
        .iter()
        .filter(|(name, data)| after.get(*name) != Some(data))
        .map(|(name, _)| name)
        .collect();
    let added: Vec<&String> = after
        .keys()
        .filter(|name| !before.contains_key(*name))
        .collect();
    println!(
        "zip parts: {} in source; byte-identical {}; changed {changed:?}; added {added:?}",
        before.len(),
        before.len() - changed.len()
    );
    let source_xml = std::str::from_utf8(&before["word/document.xml"]).unwrap();
    let saved_xml = std::str::from_utf8(&after["word/document.xml"]).unwrap();
    let source_spans = paragraph_spans(source_xml);
    let saved_spans: std::collections::HashSet<&str> =
        paragraph_spans(saved_xml).into_iter().collect();
    let differing: Vec<usize> = source_spans
        .iter()
        .enumerate()
        .filter(|(_, span)| !saved_spans.contains(*span))
        .map(|(index, _)| index)
        .collect();
    println!(
        "word/document.xml: {} source top-level w:p, {} not byte-identical in the save (ordinals {differing:?})",
        source_spans.len(),
        differing.len()
    );
    let started = Instant::now();
    let relaid = open(&saved, None);
    println!(
        "the saved file lays out again through EngineSession: {} pages in {:.0} ms",
        page_count(&relaid.engine),
        ms(started)
    );
}

fn glyph_runs_on(list: &DisplayList, page: usize) -> Vec<&GlyphRunPrimitive> {
    let page = &list.pages[page];
    let mut primitives: Vec<&Primitive> = page.primitives.iter().collect();
    for region in [&page.header, &page.footer].into_iter().flatten() {
        primitives.extend(region.primitives.iter());
    }
    primitives
        .into_iter()
        .filter_map(|primitive| match primitive {
            Primitive::GlyphRun(run) => Some(run),
            _ => None,
        })
        .collect()
}

fn hex_color(color: &str) -> u32 {
    u32::from_str_radix(color.trim_start_matches('#'), 16).unwrap_or(0)
}

fn painting(opened: &Opened) {
    use std::collections::HashMap;
    use zgx::affine::Affine;
    use zgx::canvas::{Canvas, Path, Point};

    let (page, glyph_count) = opened
        .engine
        .with_display_list(|list| {
            (0..list.pages.len())
                .map(|page| {
                    (
                        page,
                        glyph_runs_on(list, page)
                            .iter()
                            .map(|run| run.glyphs.len())
                            .sum::<usize>(),
                    )
                })
                .max_by_key(|(_, glyphs)| *glyphs)
                .unwrap()
        })
        .unwrap();

    let chains: docx_raster::FontChains = opened
        .chains
        .iter()
        .map(|(key, ids)| {
            (
                key.clone(),
                ids.iter()
                    .map(|id| ooxml_text::FontId::from_u32(*id))
                    .collect(),
            )
        })
        .collect();
    let images = docx_raster::ImageMap::new();
    let mut glyph_cache = docx_raster::GlyphCache::default();
    let mut image_cache = docx_raster::ImageCache::new();
    for scale in [1.0f32, 2.0] {
        let mut samples = Vec::new();
        for _ in 0..6 {
            let started = Instant::now();
            let rendered = opened
                .engine
                .with_display_list(|list| {
                    docx_layout::with_measure_fonts_ref(|store| {
                        let resources = docx_raster::RenderResources::new(store, &chains, &images);
                        docx_raster::render_page_cached_scaled(
                            list,
                            page,
                            &resources,
                            &mut glyph_cache,
                            &mut image_cache,
                            scale,
                        )
                    })
                })
                .unwrap()
                .unwrap();
            samples.push(ms(started));
            assert!(!rendered.bytes.is_empty());
        }
        let first = samples[0];
        let warm = percentile(&mut samples[1..], 0.5);
        println!(
            "paint page {} ({glyph_count} glyphs): docx-raster PNG at {scale}x first {first:.1} ms, warm p50 {warm:.1} ms",
            page + 1
        );
    }

    let started = Instant::now();
    let mut unit_paths: HashMap<(u32, u32), Option<Path>> = HashMap::new();
    let mut skia_paths: HashMap<(u32, u32), Option<tiny_skia::Path>> = HashMap::new();
    opened.engine.with_display_list(|list| {
        docx_layout::with_measure_fonts_ref(|store| {
            for run in glyph_runs_on(list, page) {
                for glyph in &run.glyphs {
                    let key = (run.font_id, glyph.id);
                    if unit_paths.contains_key(&key) {
                        continue;
                    }
                    let outline = store
                        .outline_glyph(
                            ooxml_text::FontId::from_u32(run.font_id),
                            u16::try_from(glyph.id).unwrap(),
                        )
                        .unwrap();
                    let unit = 1.0 / f32::from(outline.upem);
                    let mut builder = Path::builder();
                    let mut skia = tiny_skia::PathBuilder::new();
                    for command in &outline.cmds {
                        match *command {
                            ooxml_text::PathCmd::MoveTo { x, y } => {
                                builder.move_to(x * unit, -y * unit);
                                skia.move_to(x * unit, -y * unit);
                            }
                            ooxml_text::PathCmd::LineTo { x, y } => {
                                builder.line_to(x * unit, -y * unit);
                                skia.line_to(x * unit, -y * unit);
                            }
                            ooxml_text::PathCmd::QuadTo { cx, cy, x, y } => {
                                builder.quadratic_to(cx * unit, -cy * unit, x * unit, -y * unit);
                                skia.quad_to(cx * unit, -cy * unit, x * unit, -y * unit);
                            }
                            ooxml_text::PathCmd::CubicTo {
                                c1x,
                                c1y,
                                c2x,
                                c2y,
                                x,
                                y,
                            } => {
                                builder.cubic_to(
                                    Point::new(c1x * unit, -c1y * unit),
                                    Point::new(c2x * unit, -c2y * unit),
                                    Point::new(x * unit, -y * unit),
                                );
                                skia.cubic_to(
                                    c1x * unit,
                                    -c1y * unit,
                                    c2x * unit,
                                    -c2y * unit,
                                    x * unit,
                                    -y * unit,
                                );
                            }
                            ooxml_text::PathCmd::Close => {
                                builder.close();
                                skia.close();
                            }
                        }
                    }
                    unit_paths.insert(key, builder.build().ok());
                    skia_paths.insert(key, skia.finish());
                }
            }
        })
    });
    println!(
        "  glyph outline cache (cold, FontStore::outline_glyph): {} unique glyphs in {:.1} ms",
        unit_paths.len(),
        ms(started)
    );

    let mut samples = Vec::new();
    let mut commands = 0;
    for _ in 0..20 {
        let started = Instant::now();
        let canvas = opened
            .engine
            .with_display_list(|list| {
                let mut canvas = Canvas::new();
                for run in glyph_runs_on(list, page) {
                    let color = zgx::style::rgb(hex_color(&run.color));
                    let size = run.size as f32;
                    for glyph in &run.glyphs {
                        let Some(Some(unit)) = unit_paths.get(&(run.font_id, glyph.id)) else {
                            continue;
                        };
                        let mut builder = Path::builder();
                        builder.append(unit).transform(
                            Affine::scale(size, size)
                                .then(Affine::translation(glyph.x as f32, glyph.y as f32)),
                        );
                        canvas.fill(builder.build().unwrap(), color);
                    }
                }
                canvas
            })
            .unwrap();
        samples.push(ms(started));
        commands = canvas.commands().len();
    }
    let p50 = percentile(&mut samples, 0.5);
    let p95 = percentile(&mut samples, 0.95);
    println!(
        "  zgx Canvas from cached outline paths (warm, CPU side only): {commands} fill commands, p50 {p50:.1} ms, p95 {p95:.1} ms"
    );

    let mut samples = Vec::new();
    let (width, height) = opened
        .engine
        .with_display_list(|list| {
            (
                list.pages[page].width.as_f64().unwrap(),
                list.pages[page].height.as_f64().unwrap(),
            )
        })
        .unwrap();
    let mut pixmap =
        tiny_skia::Pixmap::new((width * 2.0).ceil() as u32, (height * 2.0).ceil() as u32).unwrap();
    for _ in 0..10 {
        let started = Instant::now();
        pixmap.fill(tiny_skia::Color::WHITE);
        opened.engine.with_display_list(|list| {
            for run in glyph_runs_on(list, page) {
                let rgb = hex_color(&run.color);
                let mut paint = tiny_skia::Paint::default();
                paint.set_color_rgba8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 255);
                let size = run.size as f32;
                for glyph in &run.glyphs {
                    let Some(Some(path)) = skia_paths.get(&(run.font_id, glyph.id)) else {
                        continue;
                    };
                    let transform = tiny_skia::Transform::from_scale(size * 2.0, size * 2.0)
                        .post_translate(glyph.x as f32 * 2.0, glyph.y as f32 * 2.0);
                    pixmap.fill_path(path, &paint, tiny_skia::FillRule::Winding, transform, None);
                }
            }
        });
        samples.push(ms(started));
    }
    let p50 = percentile(&mut samples, 0.5);
    println!(
        "  tiny-skia CPU raster of the cached outline paths at 2x (no PNG encode): p50 {p50:.1} ms"
    );
    let out = std::env::temp_dir()
        .join("offlet-w0")
        .join("paint_outline_2x.png");
    pixmap.save_png(&out).unwrap();
    println!("  wrote {}", out.display());
}
