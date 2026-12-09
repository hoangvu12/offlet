use std::collections::BTreeMap;
use std::io::Read;

use docx_edit::{
    ChangeTarget, ColorPatch, EditCtx, EditingDoc, FontFamilyPatch, FormatPolicy,
    InlineFormatDelta, ListKind, Loc, ParaAttrDelta, ParaSelector, Patch, Position, RawOp,
    SimpleFormat, StoryRange, StyleResolver, UnderlinePatch,
};
use serde_json::{Value, json};
use yrs::Any;

use super::fixture::{
    self, Body, CELL, COMMENTED, ENDNOTE, FIELDS, FOOTER, FOOTNOTE, HEADER, HEADING, INLINE, LAST,
    LIST_ONE, LIST_TWO, NOTES, PICTURE, PLAIN, PLAIN_TEXT, RUNS, SPACED, TRACKED,
};

const TABLE_BEFORE_PLAIN: u32 = 1;

fn ctx() -> EditCtx {
    EditCtx::local("Offlet", "2026-12-10T00:00:00Z")
}

fn opened(body: Body) -> (Vec<u8>, EditingDoc) {
    let bytes = fixture::docx(body);
    let doc = EditingDoc::new(1);
    docx_edit::seed_from_docx(&doc, &bytes).unwrap();
    (bytes, doc)
}

fn at(doc: &EditingDoc, story: &str, para: &str, offset: u32) -> Position {
    doc.locate(&Loc {
        story: story.into(),
        para: para.into(),
        offset,
    })
    .unwrap()
}

fn entries(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    (0..archive.len())
        .map(|index| {
            let mut file = archive.by_index(index).unwrap();
            let mut data = Vec::new();
            file.read_to_end(&mut data).unwrap();
            (file.name().unwrap().into_owned(), data)
        })
        .collect()
}

fn paragraph_spans(xml: &str) -> Vec<&str> {
    let mut spans = Vec::new();
    let mut open = Vec::new();
    let mut index = 0;
    while let Some(found) = xml[index..].find('<') {
        let start = index + found;
        let end = start + xml[start..].find('>').unwrap() + 1;
        let tag = &xml[start..end];
        if tag.starts_with("<w:p>") || tag.starts_with("<w:p ") {
            if tag.ends_with("/>") {
                spans.push(tag);
            } else {
                open.push(start);
            }
        } else if tag == "</w:p>" {
            spans.push(&xml[open.pop().unwrap()..end]);
        }
        index = end;
    }
    spans
}

fn para_id(span: &str) -> Option<&str> {
    let at = span.find("w14:paraId=\"")? + 12;
    Some(&span[at..at + 8])
}

fn save_keeping_rest(original: &[u8], doc: &EditingDoc, touched: &[&str]) -> Vec<u8> {
    let saved = super::save(doc, original).unwrap();
    assert!(
        saved.dropped.is_empty(),
        "the save dropped {:?}",
        saved.dropped
    );
    let (before, after) = (entries(original), entries(&saved.bytes));
    for (name, data) in &before {
        let Some(now) = after.get(name) else {
            panic!("the save lost {name}");
        };
        if name.ends_with(".rels") || name == "[Content_Types].xml" {
            let now = String::from_utf8_lossy(now);
            for entry in String::from_utf8_lossy(data).split('<').skip(2) {
                let entry = format!("<{entry}");
                assert!(now.contains(&entry), "{name} lost {entry}:\n{now}");
            }
            continue;
        }
        if now == data || !name.ends_with(".xml") {
            assert!(
                now == data,
                "{name} changed:\n{}\nbecame\n{}",
                String::from_utf8_lossy(data),
                String::from_utf8_lossy(now)
            );
            continue;
        }
        if !docx_parse::xml::reads_as_written(data) {
            continue;
        }
        let saved_spans: Vec<&str> = paragraph_spans(std::str::from_utf8(now).unwrap());
        for span in paragraph_spans(std::str::from_utf8(data).unwrap()) {
            let id = para_id(span);
            if id.is_some_and(|id| touched.contains(&id)) {
                continue;
            }
            assert!(
                saved_spans.contains(&span),
                "{name}: paragraph {id:?} changed though no edit touched it:\n{span}\nbecame\n{:?}",
                saved_spans.iter().find(|saved| para_id(saved) == id)
            );
        }
    }
    saved.bytes
}

fn reopened(bytes: &[u8]) -> betteroffice_docx::Document {
    betteroffice_docx::Document::open(bytes).unwrap()
}

fn paragraph(document: &betteroffice_docx::Document, id: &str) -> Value {
    document
        .paragraphs()
        .into_iter()
        .find(|paragraph| paragraph.para_id.as_deref() == Some(id))
        .map(|paragraph| serde_json::to_value(paragraph).unwrap())
        .unwrap_or_else(|| panic!("no paragraph {id}"))
}

fn text(document: &betteroffice_docx::Document, id: &str) -> String {
    document
        .paragraphs()
        .into_iter()
        .find(|paragraph| paragraph.para_id.as_deref() == Some(id))
        .map(betteroffice_docx::get_paragraph_text)
        .unwrap_or_else(|| panic!("no paragraph {id}"))
}

fn runs(paragraph: &Value) -> Vec<(String, Value)> {
    paragraph["content"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|node| node["type"] == "run")
        .map(|run| {
            let text: String = run["content"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|content| content["text"].as_str())
                .collect();
            (text, run["formatting"].clone())
        })
        .collect()
}

#[test]
fn the_read_back_check_rejects_a_file_missing_an_edit() {
    let (original, doc) = opened(Body::Spliced);
    let baseline = EditingDoc::new(2);
    docx_edit::seed_from_docx(&baseline, &original).unwrap();
    doc.insert_text(
        &ctx(),
        at(&doc, "body", RUNS, 6),
        "very ",
        FormatPolicy::Inherit,
    )
    .unwrap();
    let error = super::verify::same_content(
        &doc,
        &super::Stories::read(&baseline).unwrap(),
        &original,
        &super::lists::NumIds::new(),
    )
    .expect_err("the unedited file is rejected");
    assert!(error.contains("Alpha very bold"), "{error}");
}

#[test]
fn the_read_back_check_rejects_a_file_missing_a_section_edit() {
    let (original, doc) = opened(Body::Spliced);
    let baseline = EditingDoc::new(2);
    docx_edit::seed_from_docx(&baseline, &original).unwrap();
    doc.set_section_margins(&ctx(), "final", r#"{"marginTop": 2000}"#)
        .unwrap();
    let error = super::verify::same_content(
        &doc,
        &super::Stories::read(&baseline).unwrap(),
        &original,
        &super::lists::NumIds::new(),
    )
    .expect_err("the unedited file is rejected");
    assert!(error.contains("sections"), "{error}");
}

#[test]
fn text_typed_through_the_engine_is_saved_without_a_flush() {
    let original = fixture::docx(Body::Spliced);
    let mut engine = crate::docx::engine::Engine::open(&original).unwrap();
    for (index, ch) in "Edited ".chars().enumerate() {
        let at = Loc {
            story: "body".to_owned(),
            para: PLAIN.to_owned(),
            offset: TABLE_BEFORE_PLAIN + index as u32,
        };
        engine.insert(&at, &ch.to_string()).unwrap();
    }
    let (doc, source) = engine.flushed().unwrap();
    let saved = super::save(doc, source).unwrap();
    assert_eq!(
        text(&reopened(&saved.bytes), PLAIN),
        format!("Edited {}", fixture::PLAIN_TEXT)
    );
}

#[test]
fn pasted_html_with_bold_a_link_and_a_list_is_saved() {
    let original = fixture::docx(Body::Spliced);
    let mut engine = crate::docx::engine::Engine::open(&original).unwrap();
    let at = Loc { story: "body".to_owned(), para: PLAIN.to_owned(), offset: TABLE_BEFORE_PLAIN };
    engine.select(at.clone(), at);
    let pasted = crate::docx::clipboard::from_html(r#"<!--StartFragment--><p><b>Bold pasted</b> and <a href="https://example.com/">a link</a></p><ul><li>item one</li><li>item two</li></ul><!--EndFragment-->"#);
    engine.paste(pasted, false).unwrap();
    let (doc, source) = engine.flushed().unwrap();
    let saved = super::save(doc, source).unwrap();

    let document = reopened(&saved.bytes);
    let paragraphs: Vec<Value> = document.paragraphs().into_iter().map(|paragraph| serde_json::to_value(paragraph).unwrap()).collect();
    let starting = |prefix: &str| {
        paragraphs
            .iter()
            .find(|paragraph| runs(paragraph).iter().map(|(text, _)| text.as_str()).collect::<String>().starts_with(prefix))
            .unwrap_or_else(|| panic!("no paragraph starting {prefix:?}"))
    };
    let pasted = runs(&paragraph(&document, PLAIN));
    assert!(pasted.iter().any(|(text, formatting)| text == "Bold pasted" && formatting["bold"] == true), "{pasted:?}");
    for item in ["item one", "item two"] {
        assert_eq!(starting(item)["listRendering"]["numFmt"], "bullet", "{item}");
    }
    assert!(part(&saved.bytes, "word/document.xml").contains("<w:hyperlink "));
    assert!(part(&saved.bytes, "word/_rels/document.xml.rels").contains(r#"Target="https://example.com/""#));
}

fn a_save_without_edits_is_the_source_package(body: Body) {
    let (original, doc) = opened(body);
    let saved = super::save(&doc, &original).unwrap();
    assert_eq!(entries(&saved.bytes), entries(&original));
}

fn an_edit_the_save_cannot_write_is_refused(body: Body) {
    let (original, doc) = opened(body);
    doc.insert_embed(
        &ctx(),
        at(&doc, "body", RUNS, 2),
        "horizontalRule",
        Vec::new(),
    )
    .unwrap();
    let error = super::save(&doc, &original)
        .err()
        .expect("the save is refused");
    assert!(error.contains("horizontalRule"), "{error}");
}

fn typed_text_lands_in_the_run_it_was_typed_into(body: Body) {
    let (original, doc) = opened(body);
    doc.insert_text(
        &ctx(),
        at(&doc, "body", RUNS, 6),
        "very ",
        FormatPolicy::Inherit,
    )
    .unwrap();
    let saved = save_keeping_rest(&original, &doc, &[RUNS]);
    let document = reopened(&saved);
    assert_eq!(text(&document, RUNS), "Alpha very bold and italic end.");
    let runs = runs(&paragraph(&document, RUNS));
    assert_eq!(
        runs.iter()
            .map(|(text, _)| text.as_str())
            .collect::<Vec<_>>(),
        ["Al", "pha very ", "bold", " and ", "italic", " end."]
    );
    assert_eq!(runs[2].1["bold"], json!(true));
}

fn bold_applied_to_a_range_splits_only_the_runs_it_covers(body: Body) {
    let (original, doc) = opened(body);
    let start = at(&doc, "body", RUNS, 2);
    doc.toggle_format(
        &ctx(),
        StoryRange::new("body", start.index, start.index + 3),
        SimpleFormat::Bold,
    )
    .unwrap();
    let saved = save_keeping_rest(&original, &doc, &[RUNS]);
    let runs = runs(&paragraph(&reopened(&saved), RUNS));
    let bold: Vec<&str> = runs
        .iter()
        .filter(|(_, formatting)| formatting["bold"] == json!(true))
        .map(|(text, _)| text.as_str())
        .collect();
    assert_eq!(bold, ["pha", "bold"]);
    assert_eq!(runs[0].0, "Al");
}

fn select(id: &str) -> ParaSelector {
    ParaSelector::One(id.to_owned())
}

fn word_range(doc: &EditingDoc, para: &str, from: u32, to: u32) -> StoryRange {
    let start = at(doc, "body", para, from);
    StoryRange::new("body", start.index, start.index + (to - from))
}

fn character_formatting_set_on_a_range_reaches_its_runs(body: Body) {
    let (original, doc) = opened(body);
    let delta = InlineFormatDelta {
        italic: Patch::Set(true),
        underline: Patch::Set(UnderlinePatch {
            style: Some("double".to_owned()),
            color: None,
        }),
        color: Patch::Set(ColorPatch::Rgb("0000FF".to_owned())),
        highlight: Patch::Set("green".to_owned()),
        font_size: Patch::Set(16.0),
        font_family: Patch::Set(FontFamilyPatch {
            ascii: "Courier New".to_owned(),
            h_ansi: None,
        }),
        ..Default::default()
    };
    doc.format_range(&ctx(), word_range(&doc, RUNS, 11, 14), &delta)
        .unwrap();
    let saved = save_keeping_rest(&original, &doc, &[RUNS]);
    let runs = runs(&paragraph(&reopened(&saved), RUNS));
    let (_, formatting) = runs
        .iter()
        .find(|(text, _)| text == "and")
        .unwrap_or_else(|| panic!("no run holds just \"and\": {runs:?}"));
    assert_eq!(formatting["italic"], json!(true));
    assert_eq!(formatting["underline"]["style"], json!("double"));
    assert_eq!(formatting["color"]["rgb"], json!("0000FF"));
    assert_eq!(formatting["highlight"], json!("green"));
    assert_eq!(formatting["fontSize"], json!(32.0));
    assert_eq!(formatting["fontFamily"]["ascii"], json!("Courier New"));
    let plain: Vec<&String> = runs
        .iter()
        .filter(|(_, formatting)| formatting.is_null())
        .map(|(text, _)| text)
        .collect();
    assert_eq!(plain, ["Al", "pha ", " ", " ", " end."]);
}

fn formatting_removed_from_a_source_run_is_turned_off(body: Body) {
    let (original, doc) = opened(body);
    doc.toggle_format(&ctx(), word_range(&doc, RUNS, 6, 10), SimpleFormat::Bold)
        .unwrap();
    let saved = save_keeping_rest(&original, &doc, &[RUNS]);
    let runs = runs(&paragraph(&reopened(&saved), RUNS));
    assert!(
        runs.iter()
            .all(|(_, formatting)| formatting["bold"] != json!(true)),
        "{runs:?}"
    );
    assert_eq!(
        runs.iter()
            .map(|(text, _)| text.as_str())
            .collect::<String>(),
        "Alpha bold and italic end."
    );
}

fn paragraph_alignment_spacing_and_indent_are_written(body: Body) {
    let (original, doc) = opened(body);
    doc.set_paragraph_attrs(
        &ctx(),
        &select(PLAIN),
        &ParaAttrDelta {
            alignment: Patch::Set("right".to_owned()),
            space_before: Patch::Set(360.0),
            indent_left: Patch::Set(1440.0),
            ..Default::default()
        },
    )
    .unwrap();
    doc.set_paragraph_attrs(
        &ctx(),
        &select(SPACED),
        &ParaAttrDelta {
            alignment: Patch::Clear,
            ..Default::default()
        },
    )
    .unwrap();
    let saved = save_keeping_rest(&original, &doc, &[PLAIN, SPACED]);
    let document = reopened(&saved);
    let plain = &paragraph(&document, PLAIN)["formatting"];
    assert_eq!(plain["alignment"], json!("right"));
    assert_eq!(plain["spaceBefore"], json!(360.0));
    assert_eq!(plain["indentLeft"], json!(1440.0));
    let spaced = &paragraph(&document, SPACED)["formatting"];
    assert!(
        spaced["alignment"].is_null() || spaced["alignment"] == json!("left"),
        "{spaced}"
    );
    assert_eq!(spaced["spaceBefore"], json!(240.0));
    assert_eq!(text(&document, PLAIN), fixture::PLAIN_TEXT);
}

fn paragraph_style_changes_are_written(body: Body) {
    let (original, doc) = opened(body);
    let styles = StyleResolver::from_parts(&super::unzip(&original).unwrap()).unwrap();
    doc.restyle_paragraphs(&ctx(), &select(PLAIN), "Heading1", &styles)
        .unwrap();
    doc.restyle_paragraphs(&ctx(), &select(HEADING), "Heading2", &styles)
        .unwrap();
    let saved = save_keeping_rest(&original, &doc, &[PLAIN, HEADING]);
    let document = reopened(&saved);
    assert_eq!(
        paragraph(&document, PLAIN)["formatting"]["styleId"],
        json!("Heading1")
    );
    assert_eq!(
        paragraph(&document, HEADING)["formatting"]["styleId"],
        json!("Heading2")
    );
    assert_eq!(text(&document, HEADING), "Heading one");
}

fn a_paragraph_joins_the_numbered_list_above_it(body: Body) {
    let (original, doc) = opened(body);
    let attrs = doc
        .ensure_list_definition(&ctx(), "body", SPACED, ListKind::Numbered)
        .unwrap();
    doc.set_paragraph_attrs(
        &ctx(),
        &select(SPACED),
        &ParaAttrDelta {
            other: attrs
                .into_iter()
                .map(|(key, value)| (key, Some(value)))
                .collect(),
            ..Default::default()
        },
    )
    .unwrap();
    let saved = save_keeping_rest(&original, &doc, &[SPACED]);
    let numbering = &paragraph(&reopened(&saved), SPACED)["formatting"]["numPr"];
    assert_eq!(numbering["numId"], json!(1.0), "{numbering}");
    assert_eq!(numbering["ilvl"], json!(0.0), "{numbering}");
}

fn a_list_item_taken_off_its_list_loses_its_numbering(body: Body) {
    let (original, doc) = opened(body);
    doc.set_paragraph_attrs(
        &ctx(),
        &select(LIST_TWO),
        &ParaAttrDelta {
            other: [("numPr".to_owned(), None)].into(),
            ..Default::default()
        },
    )
    .unwrap();
    let saved = save_keeping_rest(&original, &doc, &[LIST_TWO]);
    let document = reopened(&saved);
    let formatting = &paragraph(&document, LIST_TWO)["formatting"];
    let numbered = formatting["numPr"]["numId"]
        .as_f64()
        .is_some_and(|id| id != 0.0);
    assert!(!numbered, "{formatting}");
    assert_eq!(
        paragraph(&document, LIST_ONE)["formatting"]["numPr"]["numId"],
        json!(1.0)
    );
}

fn source_para_ids(original: &[u8]) -> Vec<String> {
    let document = entries(original).remove("word/document.xml").unwrap();
    paragraph_spans(std::str::from_utf8(&document).unwrap())
        .into_iter()
        .filter_map(para_id)
        .map(str::to_owned)
        .collect()
}

fn split_paragraphs_save_with_new_word_paragraph_ids(body: Body) {
    let (original, doc) = opened(body);
    doc.split_paragraph(&ctx(), at(&doc, "body", RUNS, 6), None)
        .unwrap();
    let end = at(
        &doc,
        "body",
        PLAIN,
        TABLE_BEFORE_PLAIN + fixture::PLAIN_TEXT.len() as u32,
    );
    let after_plain = doc.split_paragraph(&ctx(), end, None).unwrap();
    doc.insert_text(
        &ctx(),
        at(&doc, "body", &after_plain.second_para_id, 0),
        "A new paragraph.",
        FormatPolicy::Inherit,
    )
    .unwrap();
    let saved = save_keeping_rest(&original, &doc, &[RUNS]);
    let document = reopened(&saved);
    let paragraphs = document.paragraphs();
    let ids: Vec<Option<&str>> = paragraphs.iter().map(|p| p.para_id.as_deref()).collect();
    let texts: Vec<String> = paragraphs
        .iter()
        .map(|p| betteroffice_docx::get_paragraph_text(p))
        .collect();
    let runs_at = ids.iter().position(|id| *id == Some(RUNS)).unwrap();
    assert_eq!(texts[runs_at], "Alpha ");
    assert_eq!(texts[runs_at + 1], "bold and italic end.");
    let plain_at = ids.iter().position(|id| *id == Some(PLAIN)).unwrap();
    assert_eq!(texts[plain_at + 1], "A new paragraph.");
    let used = source_para_ids(&original);
    for new in [ids[runs_at + 1], ids[plain_at + 1]] {
        let new = new.expect("a new paragraph has a Word paragraph ID");
        assert!(
            new.len() == 8 && u32::from_str_radix(new, 16).is_ok_and(|id| id < 0x8000_0000),
            "{new} is not a valid w14:paraId"
        );
        assert!(!used.iter().any(|id| id == new), "{new} is already used");
    }
    assert_ne!(ids[runs_at + 1], ids[plain_at + 1]);
    let tail = runs(&serde_json::to_value(paragraphs[runs_at + 1]).unwrap());
    assert_eq!(tail[0], ("bold".to_owned(), json!({"bold": true})));
}

fn a_paragraph_split_from_a_heading_keeps_the_heading_style(body: Body) {
    let (original, doc) = opened(body);
    let split = doc
        .split_paragraph(&ctx(), at(&doc, "body", HEADING, 11), None)
        .unwrap();
    doc.insert_text(
        &ctx(),
        at(&doc, "body", &split.second_para_id, 0),
        "Heading two",
        FormatPolicy::Inherit,
    )
    .unwrap();
    let saved = save_keeping_rest(&original, &doc, &[]);
    let document = reopened(&saved);
    let new = document
        .paragraphs()
        .into_iter()
        .find(|paragraph| betteroffice_docx::get_paragraph_text(paragraph) == "Heading two")
        .map(|paragraph| serde_json::to_value(paragraph).unwrap())
        .expect("the new heading is saved");
    assert_eq!(new["formatting"]["styleId"], json!("Heading1"), "{new}");
}

fn a_deleted_paragraph_is_gone_and_its_neighbours_keep_their_bytes(body: Body) {
    let (original, doc) = opened(body);
    let start = at(&doc, "body", PLAIN, TABLE_BEFORE_PLAIN);
    let next = at(&doc, "body", LAST, 0);
    doc.delete_range(&ctx(), StoryRange::new("body", start.index, next.index))
        .unwrap();
    let saved = save_keeping_rest(&original, &doc, &[PLAIN, LAST]);
    let document = reopened(&saved);
    let texts: Vec<String> = document
        .paragraphs()
        .iter()
        .map(|paragraph| betteroffice_docx::get_paragraph_text(paragraph))
        .collect();
    assert!(!texts.iter().any(|text| text == fixture::PLAIN_TEXT));
    assert_eq!(
        texts
            .iter()
            .filter(|text| *text == "Last paragraph of section one.")
            .count(),
        1
    );
    assert_eq!(text(&document, PLAIN), "Last paragraph of section one.");
    assert_eq!(text(&document, fixture::SECOND_SECTION), "Second section.");
}

fn text_typed_in_a_table_cell_is_saved_in_that_cell(body: Body) {
    let (original, doc) = opened(body);
    doc.insert_text(
        &ctx(),
        Position::new("body:t0:r0c0", 4),
        " edited",
        FormatPolicy::Inherit,
    )
    .unwrap();
    let saved = save_keeping_rest(&original, &doc, &[CELL]);
    let document = reopened(&saved);
    assert_eq!(text(&document, CELL), "Cell edited A1");
    assert_eq!(text(&document, "1000001A"), "Cell B1");
}

fn comments(document: &betteroffice_docx::Document) -> Vec<Value> {
    serde_json::to_value(&document.model().body.comments)
        .unwrap()
        .as_array()
        .cloned()
        .unwrap_or_default()
}

fn comment_text(comment: &Value) -> String {
    fn collect(value: &Value, out: &mut String) {
        match value {
            Value::Object(map) => {
                if map.get("type") == Some(&json!("text")) {
                    out.push_str(map["text"].as_str().unwrap_or_default());
                }
                map.values().for_each(|value| collect(value, out));
            }
            Value::Array(items) => items.iter().for_each(|value| collect(value, out)),
            _ => {}
        }
    }
    let mut out = String::new();
    collect(&comment["content"], &mut out);
    out
}

fn comment_marks(paragraph: &Value) -> Vec<(String, f64)> {
    paragraph["content"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|node| {
            node["type"]
                .as_str()
                .is_some_and(|kind| kind.starts_with("commentRange"))
        })
        .map(|node| {
            (
                node["type"].as_str().unwrap().to_owned(),
                node["id"].as_f64().unwrap(),
            )
        })
        .collect()
}

fn a_new_comment_and_its_reply_are_saved_on_their_range(body: Body) {
    let (original, doc) = opened(body);
    let range = word_range(&doc, RUNS, 6, 10);
    let comment = doc
        .add_comment(
            std::slice::from_ref(&range),
            "Grace Hopper",
            "2026-12-10T00:00:00Z",
            Any::from("Check this"),
        )
        .unwrap();
    let reply = doc
        .add_comment(
            &[range],
            "Ada",
            "2026-12-10T01:00:00Z",
            Any::from("Checked"),
        )
        .unwrap();
    doc.update_comment_metadata(
        &reply,
        [("parentId".to_owned(), Any::from(comment.as_str()))].into(),
    )
    .unwrap();
    let saved = save_keeping_rest(&original, &doc, &[RUNS]);
    let document = reopened(&saved);
    let comments = comments(&document);
    let find = |text: &str| {
        comments
            .iter()
            .find(|comment| comment_text(comment) == text)
            .unwrap_or_else(|| panic!("no comment says {text:?}: {comments:?}"))
            .clone()
    };
    let (first, second) = (find("Check this"), find("Checked"));
    assert_eq!(first["author"], json!("Grace Hopper"));
    assert_eq!(first["initials"], json!("GH"));
    assert_eq!(second["parentId"], first["id"]);
    let id = first["id"].as_f64().unwrap();
    let marks = comment_marks(&paragraph(&document, RUNS));
    assert!(
        marks.contains(&("commentRangeStart".to_owned(), id)),
        "{marks:?}"
    );
    assert!(
        marks.contains(&("commentRangeEnd".to_owned(), id)),
        "{marks:?}"
    );
    assert_eq!(comments.len(), 3, "the source comment is kept");
}

fn resolving_a_comment_marks_it_done(body: Body) {
    let (original, doc) = opened(body);
    doc.update_comment_metadata("0", [("done".to_owned(), Any::Bool(true))].into())
        .unwrap();
    let saved = save_keeping_rest(&original, &doc, &[]);
    let comments = comments(&reopened(&saved));
    assert_eq!(comments.len(), 1);
    assert_eq!(comments[0]["done"], json!(true), "{}", comments[0]);
    assert_eq!(comment_text(&comments[0]), fixture::COMMENT_TEXT);
}

fn a_deleted_comment_leaves_no_range_or_reference_behind(body: Body) {
    let (original, doc) = opened(body);
    doc.apply_raw_ops(
        "body",
        vec![RawOp::RemoveComment { id: "0".to_owned() }],
        &ctx(),
    )
    .unwrap();
    let saved = save_keeping_rest(&original, &doc, &[COMMENTED, fixture::COMMENT_PARAGRAPH]);
    let document = reopened(&saved);
    assert!(comments(&document).is_empty());
    let commented = paragraph(&document, COMMENTED);
    assert!(comment_marks(&commented).is_empty(), "{commented}");
    assert!(
        !commented.to_string().contains("commentReference"),
        "{commented}"
    );
    assert_eq!(text(&document, COMMENTED), "Commented words after");
}

fn part(saved: &[u8], name: &str) -> String {
    String::from_utf8(entries(saved).remove(name).unwrap()).unwrap()
}

fn section_properties(saved: &[u8]) -> Vec<String> {
    part(saved, "word/document.xml")
        .split("<w:sectPr")
        .skip(1)
        .map(|rest| rest[..rest.find("</w:sectPr>").unwrap()].to_owned())
        .collect()
}

fn insert_section_break_after(doc: &EditingDoc, para: &str, kind: &str) {
    doc.apply_edits(
        &docx_edit::EditRequest {
            expect_version: doc.version(),
            source: docx_edit::EditSource::Host,
            history: docx_edit::EditHistory::Separate,
            steps: vec![docx_edit::EditStep::new(
                docx_edit::EditOperation::InsertSectionBreakAfter {
                    target: docx_edit::ParagraphTarget {
                        story: "body".to_owned(),
                        para_id: para.to_owned(),
                    },
                    kind: kind.to_owned(),
                },
            )],
        },
        &docx_edit::UndoSession::new(),
    )
    .unwrap()
    .unwrap();
}

fn a_section_break_ends_a_section_at_its_paragraph(body: Body) {
    let (original, doc) = opened(body);
    insert_section_break_after(&doc, RUNS, "continuous");
    let saved = save_keeping_rest(&original, &doc, &[RUNS, LAST]);
    let document = part(&saved, "word/document.xml");
    let runs = &document[document.find(&format!(r#"w14:paraId="{RUNS}""#)).unwrap()..];
    assert!(
        runs.find("<w:sectPr").unwrap() < runs.find("</w:p>").unwrap(),
        "{runs}"
    );
    let sections = section_properties(&saved);
    assert_eq!(sections.len(), 3, "{document}");
    assert!(sections[0].contains("rIdHeader"), "{}", sections[0]);
    assert!(sections[0].contains(r#"w:space="708""#), "{}", sections[0]);
    assert!(!sections[0].contains("<w:type"), "{}", sections[0]);
    assert!(
        sections[1].contains(r#"<w:type w:val="continuous"/>"#),
        "{}",
        sections[1]
    );
    assert!(!sections[2].contains("<w:type"), "{}", sections[2]);
    assert_eq!(text(&reopened(&saved), RUNS), "Alpha bold and italic end.");
}

fn final_section_margins_alone_are_saved(body: Body) {
    let (original, doc) = opened(body);
    doc.set_section_margins(&ctx(), "final", r#"{"marginBottom": 1000}"#)
        .unwrap();
    let saved = save_keeping_rest(&original, &doc, &[]);
    let sections = section_properties(&saved);
    assert!(
        sections[1].contains(r#"w:bottom="1000""#),
        "{}",
        sections[1]
    );
    assert!(
        sections[0].contains(r#"w:bottom="1440""#),
        "{}",
        sections[0]
    );
}

fn section_margins_are_saved_beside_text_edits(body: Body) {
    let (original, doc) = opened(body);
    doc.set_section_margins(&ctx(), "final", r#"{"marginTop": 2000}"#)
        .unwrap();
    doc.set_section_margins(&ctx(), LAST, r#"{"marginLeft": 1800}"#)
        .unwrap();
    doc.insert_text(
        &ctx(),
        at(&doc, "body", HEADING, 0),
        "New ",
        FormatPolicy::Inherit,
    )
    .unwrap();
    let saved = save_keeping_rest(&original, &doc, &[LAST, HEADING]);
    let sections = section_properties(&saved);
    assert_eq!(sections.len(), 2);
    assert!(sections[0].contains(r#"w:left="1800""#), "{}", sections[0]);
    assert!(sections[0].contains(r#"w:top="1440""#), "{}", sections[0]);
    assert!(sections[1].contains(r#"w:top="2000""#), "{}", sections[1]);
    assert!(sections[1].contains(r#"w:left="1440""#), "{}", sections[1]);
    assert!(text(&reopened(&saved), HEADING).starts_with("New "));
}

fn table_rows(saved: &[u8]) -> Vec<String> {
    let document = part(saved, "word/document.xml")
        .replace("<w:tr ", "<w:tr>")
        .replace("<w:tc ", "<w:tc>");
    document
        .split("<w:tr>")
        .skip(1)
        .map(|row| {
            row[..row.find("</w:tr>").unwrap()]
                .split("<w:tc>")
                .skip(1)
                .map(|cell| {
                    cell.split("<w:t")
                        .skip(1)
                        .filter_map(|rest| {
                            let open = rest.find('>')?;
                            if rest[..open].starts_with(|c: char| c.is_alphabetic()) {
                                return None;
                            }
                            Some(&rest[open + 1..rest.find("</w:t>")?])
                        })
                        .collect::<String>()
                })
                .collect::<Vec<_>>()
                .join("|")
        })
        .collect()
}

fn cell(row: u32, column: u32) -> docx_edit::CellLoc {
    docx_edit::CellLoc::new("body", 0, row, column)
}

const TABLE_PARAGRAPHS: [&str; 4] = [CELL, "1000001A", "1000001B", "1000001C"];

type TableEdit = (&'static str, fn(&EditingDoc), &'static [&'static str]);

fn table_rows_and_columns_inserted_and_deleted_are_saved(body: Body) {
    let cases: [TableEdit; 4] = [
        (
            "insert row",
            |doc| {
                doc.insert_row(&ctx(), &cell(0, 0), true).unwrap();
            },
            &["Cell A1|Cell B1", "|", "Cell A2|Cell B2"],
        ),
        (
            "delete row",
            |doc| {
                doc.delete_row(&ctx(), &docx_edit::TableRange::cell(cell(0, 1)))
                    .unwrap();
            },
            &["Cell A2|Cell B2"],
        ),
        (
            "insert column",
            |doc| {
                doc.insert_column(&ctx(), &cell(0, 0), false).unwrap();
            },
            &["|Cell A1|Cell B1", "|Cell A2|Cell B2"],
        ),
        (
            "delete column",
            |doc| {
                doc.delete_column(&ctx(), &docx_edit::TableRange::cell(cell(1, 1)))
                    .unwrap();
            },
            &["Cell A1", "Cell A2"],
        ),
    ];
    for (name, edit, rows) in cases {
        let (original, doc) = opened(body);
        edit(&doc);
        let saved = save_keeping_rest(&original, &doc, &TABLE_PARAGRAPHS);
        assert_eq!(table_rows(&saved), rows, "{name}");
        let columns = rows[0].matches('|').count() + 1;
        assert_eq!(
            part(&saved, "word/document.xml")
                .matches("<w:gridCol ")
                .count(),
            columns,
            "{name}"
        );
        assert_eq!(text(&reopened(&saved), PLAIN), PLAIN_TEXT, "{name}");
    }
}

fn a_new_table_and_a_deleted_table_are_saved(body: Body) {
    let (original, doc) = opened(body);
    doc.delete_table(&ctx(), &docx_edit::TableLocator::new("body", 0))
        .unwrap();
    doc.insert_table(&ctx(), at(&doc, "body", RUNS, 0), 1, 3)
        .unwrap();
    let saved = save_keeping_rest(&original, &doc, &TABLE_PARAGRAPHS);
    assert_eq!(table_rows(&saved), ["||"]);
    let document = part(&saved, "word/document.xml");
    let table = document.find("<w:tbl>").unwrap();
    let runs = document.find(&format!(r#"w14:paraId="{RUNS}""#)).unwrap();
    let heading = document
        .find(&format!(r#"w14:paraId="{HEADING}""#))
        .unwrap();
    assert!(heading < table && table < runs, "{document}");
    assert_eq!(text(&reopened(&saved), RUNS), "Alpha bold and italic end.");
}

fn text_typed_beside_a_new_column_is_saved(body: Body) {
    let (original, doc) = opened(body);
    doc.insert_column(&ctx(), &cell(0, 0), true).unwrap();
    doc.insert_text(
        &ctx(),
        at(&doc, "body", HEADING, 0),
        "New ",
        FormatPolicy::Inherit,
    )
    .unwrap();
    let saved = super::save(&doc, &original).unwrap();
    assert_eq!(
        table_rows(&saved.bytes),
        ["Cell A1||Cell B1", "Cell A2||Cell B2"]
    );
    assert!(text(&reopened(&saved.bytes), HEADING).starts_with("New "));
}

fn cell_text_typed_beside_a_new_table_is_saved(body: Body) {
    let (original, doc) = opened(body);
    doc.insert_table(&ctx(), at(&doc, "body", RUNS, 0), 1, 1)
        .unwrap();
    doc.insert_text(
        &ctx(),
        at(&doc, "body:t0:r0c0", CELL, 0),
        "New ",
        FormatPolicy::Inherit,
    )
    .unwrap();
    let saved = save_keeping_rest(&original, &doc, &[CELL]);
    assert_eq!(
        table_rows(&saved),
        ["", "New Cell A1|Cell B1", "Cell A2|Cell B2"]
    );
}

fn page_and_column_breaks_before_paragraphs_are_saved(body: Body) {
    let (original, doc) = opened(body);
    let page = r#"<w:br w:type="page"/>"#;
    let column = r#"<w:br w:type="column"/>"#;
    let edits = [
        (HEADING, "pageBreak", page, "Heading one"),
        (RUNS, "columnBreak", column, "bold"),
    ];
    for (para, kind, _, _) in edits {
        doc.insert_embed(&ctx(), at(&doc, "body", para, 0), kind, Vec::new())
            .unwrap();
    }
    let saved = save_keeping_rest(&original, &doc, &[HEADING, RUNS]);
    let document = part(&saved, "word/document.xml");
    for (para, _, element, text) in edits {
        let start = document.find(&format!(r#"w14:paraId="{para}""#)).unwrap();
        let paragraph = &document[start..start + document[start..].find("</w:p>").unwrap()];
        assert!(
            paragraph.find(element).unwrap() < paragraph.find(text).unwrap(),
            "{paragraph}"
        );
        assert_eq!(document.matches(element).count(), 1, "{document}");
    }
}

macro_rules! on_both_bodies {
    ($($name:ident,)*) => {
        mod spliced_body {
            $(#[test]
            fn $name() {
                super::$name(super::Body::Spliced);
            })*
        }
        mod rewritten_body {
            $(#[test]
            fn $name() {
                super::$name(super::Body::Rewritten);
            })*
        }
    };
}

fn text_typed_at_the_start_of_a_paragraph_joins_its_first_run(body: Body) {
    let (original, doc) = opened(body);
    doc.insert_text(
        &ctx(),
        at(&doc, "body", RUNS, 0),
        "S",
        FormatPolicy::Inherit,
    )
    .unwrap();
    let saved = save_keeping_rest(&original, &doc, &[RUNS]);
    let runs = runs(&paragraph(&reopened(&saved), RUNS));
    assert_eq!(runs[0].0, "SAl", "{runs:?}");
}

fn underline_a_style_gives_is_turned_off_explicitly(body: Body) {
    let (original, doc) = opened(body);
    doc.toggle_format(
        &ctx(),
        word_range(&doc, INLINE, 24, 28),
        SimpleFormat::Underline,
    )
    .unwrap();
    let saved = save_keeping_rest(&original, &doc, &[INLINE]);
    let inline = paragraph(&reopened(&saved), INLINE);
    let link = inline["content"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["type"] == "hyperlink")
        .unwrap_or_else(|| panic!("the link is kept: {inline}"));
    let run = &link["children"][0];
    assert_eq!(run["content"][0]["text"], json!("link"), "{link}");
    assert_eq!(
        run["formatting"]["underline"]["style"],
        json!("none"),
        "{link}"
    );
}

fn range_in(doc: &EditingDoc, story: &str, para: &str, from: u32, to: u32) -> StoryRange {
    let start = at(doc, story, para, from);
    StoryRange::new(story, start.index, start.index + (to - from))
}

fn pieces(paragraph: &Value) -> Vec<String> {
    fn inner(nodes: &Value) -> String {
        let mut out = Vec::new();
        nodes
            .as_array()
            .unwrap()
            .iter()
            .for_each(|node| collect(node, &mut out));
        out.concat()
    }
    fn collect(node: &Value, out: &mut Vec<String>) {
        match node["type"].as_str() {
            Some("text") => out.push(node["text"].as_str().unwrap().to_owned()),
            Some("run") => node["content"]
                .as_array()
                .unwrap()
                .iter()
                .for_each(|content| collect(content, out)),
            Some("hyperlink") => out.push(format!(
                "link {} {}",
                node["href"].as_str().unwrap(),
                inner(&node["children"])
            )),
            Some(kind @ ("insertion" | "deletion")) => out.push(format!(
                "{kind} {} {}",
                node["info"]["author"].as_str().unwrap(),
                inner(&node["content"])
            )),
            Some("complexField" | "simpleField") => out.push(format!(
                "field {}",
                node["instruction"].as_str().unwrap().trim()
            )),
            Some("drawing") => out.push(format!("image {}", node["image"]["src"])),
            Some(kind @ ("footnoteRef" | "endnoteRef")) => {
                out.push(format!("{kind} {}", node["id"]))
            }
            Some(kind) => out.push(kind.to_owned()),
            None => {}
        }
    }
    let mut out = Vec::new();
    paragraph["content"]
        .as_array()
        .unwrap()
        .iter()
        .for_each(|node| collect(node, &mut out));
    out
}

fn part_text(saved: &[u8], part: &str, id: &str) -> String {
    let xml = String::from_utf8(entries(saved).remove(part).unwrap()).unwrap();
    let span = paragraph_spans(&xml)
        .into_iter()
        .find(|span| para_id(span) == Some(id))
        .unwrap_or_else(|| panic!("no paragraph {id} in {part}"))
        .to_owned();
    span.split("<w:t")
        .skip(1)
        .filter_map(|rest| {
            let open = rest.find('>')?;
            let attributes = &rest[..open];
            if attributes.ends_with('/') || attributes.starts_with(|c: char| c.is_alphabetic()) {
                return None;
            }
            let close = rest.find("</w:t>")?;
            Some(rest[open + 1..close].to_owned())
        })
        .collect()
}

fn a_link_set_on_text_is_saved_as_a_hyperlink(body: Body) {
    let (original, doc) = opened(body);
    let link = std::collections::HashMap::from([(
        "href".to_owned(),
        Any::from("https://offlet.example/"),
    )]);
    doc.set_hyperlink(
        &ctx(),
        word_range(&doc, RUNS, 22, 25),
        Some(Any::from(link)),
    )
    .unwrap();
    let saved = save_keeping_rest(&original, &doc, &[RUNS]);
    let pieces = pieces(&paragraph(&reopened(&saved), RUNS));
    assert!(
        pieces.contains(&"link https://offlet.example/ end".to_owned()),
        "{pieces:?}"
    );
}

#[test]
fn a_new_link_uses_the_hyperlink_style_and_adds_it_when_the_file_lacks_it() {
    let original = without_hyperlink_style(&fixture::docx(Body::Spliced));
    let doc = EditingDoc::new(1);
    docx_edit::seed_from_docx(&doc, &original).unwrap();
    let link = std::collections::HashMap::from([(
        "href".to_owned(),
        Any::from("https://offlet.example/"),
    )]);
    doc.set_hyperlink(
        &ctx(),
        word_range(&doc, RUNS, 22, 25),
        Some(Any::from(link)),
    )
    .unwrap();
    let saved = save_keeping_rest(&original, &doc, &[RUNS]);
    let document = part(&saved, "word/document.xml");
    let span = paragraph_spans(&document)
        .into_iter()
        .find(|span| para_id(span) == Some(RUNS))
        .unwrap()
        .to_owned();
    let hyperlink = &span[span.find("<w:hyperlink").unwrap()..];
    assert!(
        hyperlink.contains(r#"<w:rStyle w:val="Hyperlink"/>"#),
        "{span}"
    );
    let styles = part(&saved, "word/styles.xml");
    assert!(styles.contains(r#"w:styleId="Hyperlink""#), "{styles}");
}

fn without_hyperlink_style(bytes: &[u8]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, data) in entries(bytes) {
        let data = if name == "word/styles.xml" {
            let xml = String::from_utf8(data).unwrap();
            let start = xml.find(r#"<w:style w:type="character" w:styleId="Hyperlink""#).unwrap();
            let end = start + xml[start..].find("</w:style>").unwrap() + "</w:style>".len();
            [&xml[..start], &xml[end..]].concat().into_bytes()
        } else {
            data
        };
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        std::io::Write::write_all(&mut zip, &data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn a_removed_link_leaves_its_text_plain(body: Body) {
    let (original, doc) = opened(body);
    doc.set_hyperlink(&ctx(), word_range(&doc, INLINE, 24, 28), None)
        .unwrap();
    let saved = save_keeping_rest(&original, &doc, &[INLINE]);
    let pieces = pieces(&paragraph(&reopened(&saved), INLINE));
    assert_eq!(
        pieces[5..],
        ["marked ", "bookmarkEnd", "link", " tail"].map(str::to_owned)
    );
}

fn a_typed_tab_and_line_break_are_saved(body: Body) {
    let (original, doc) = opened(body);
    doc.insert_text(
        &ctx(),
        at(&doc, "body", RUNS, 2),
        "\t",
        FormatPolicy::Inherit,
    )
    .unwrap();
    doc.insert_hard_break(&ctx(), at(&doc, "body", RUNS, 7))
        .unwrap();
    let saved = save_keeping_rest(&original, &doc, &[RUNS]);
    let pieces = pieces(&paragraph(&reopened(&saved), RUNS));
    assert_eq!(
        pieces[..5],
        ["Al", "tab", "pha ", "break", "bold"].map(str::to_owned),
        "{pieces:?}"
    );
}

fn text_typed_beside_fields_pictures_and_note_marks_keeps_them(body: Body) {
    let (original, doc) = opened(body);
    for para in [FIELDS, PICTURE, NOTES] {
        doc.insert_text(
            &ctx(),
            at(&doc, "body", para, 0),
            "New ",
            FormatPolicy::Inherit,
        )
        .unwrap();
    }
    let saved = save_keeping_rest(&original, &doc, &[FIELDS, PICTURE, NOTES]);
    let (before, after) = (reopened(&original), reopened(&saved));
    for para in [FIELDS, PICTURE, NOTES] {
        let mut expected = pieces(&paragraph(&before, para));
        expected[0] = format!("New {}", expected[0]);
        assert_eq!(pieces(&paragraph(&after, para)), expected, "{para}");
    }
}

fn text_typed_in_headers_footers_and_notes_is_saved(body: Body) {
    let (original, doc) = opened(body);
    for (story, para, offset) in [
        ("hf:rIdHeader", HEADER, 0),
        ("hf:rIdFooter", FOOTER, 0),
        ("fn:1", FOOTNOTE, 0),
        ("en:1", ENDNOTE, 0),
    ] {
        doc.insert_text(
            &ctx(),
            at(&doc, story, para, offset),
            "New",
            FormatPolicy::Inherit,
        )
        .unwrap();
    }
    let saved = save_keeping_rest(&original, &doc, &[HEADER, FOOTER, FOOTNOTE, ENDNOTE]);
    assert_eq!(
        part_text(&saved, "word/header1.xml", HEADER),
        "NewHeader text"
    );
    assert_eq!(
        part_text(&saved, "word/footer1.xml", FOOTER),
        "NewFooter page 1"
    );
    assert_eq!(
        part_text(&saved, "word/footnotes.xml", FOOTNOTE),
        "New The footnote."
    );
    assert_eq!(
        part_text(&saved, "word/endnotes.xml", ENDNOTE),
        "New The endnote."
    );
}

fn text_typed_with_track_changes_is_saved_as_an_insertion(body: Body) {
    let (original, doc) = opened(body);
    doc.insert_text(
        &ctx().suggesting(),
        at(&doc, "body", PLAIN, TABLE_BEFORE_PLAIN),
        "Tracked ",
        FormatPolicy::Inherit,
    )
    .unwrap();
    let saved = save_keeping_rest(&original, &doc, &[PLAIN]);
    let pieces = pieces(&paragraph(&reopened(&saved), PLAIN));
    assert_eq!(
        pieces,
        ["insertion Offlet Tracked ", PLAIN_TEXT].map(str::to_owned)
    );
}

fn text_deleted_with_track_changes_is_saved_as_a_deletion(body: Body) {
    let (original, doc) = opened(body);
    doc.delete_range(
        &ctx().suggesting(),
        range_in(
            &doc,
            "body",
            PLAIN,
            TABLE_BEFORE_PLAIN,
            TABLE_BEFORE_PLAIN + 2,
        ),
    )
    .unwrap();
    let saved = save_keeping_rest(&original, &doc, &[PLAIN]);
    let pieces = pieces(&paragraph(&reopened(&saved), PLAIN));
    assert_eq!(
        pieces,
        ["deletion Offlet A ", &PLAIN_TEXT[2..]].map(str::to_owned)
    );
}

fn accepted_and_rejected_changes_are_saved_resolved(body: Body) {
    for (accept, expected) in [(true, "Kept added tail"), (false, "Kept gone tail")] {
        let (original, doc) = opened(body);
        let target = ChangeTarget::Range(range_in(&doc, "body", TRACKED, 0, 20));
        if accept {
            doc.accept_change(&ctx(), &target).unwrap();
        } else {
            doc.reject_change(&ctx(), &target).unwrap();
        }
        let saved = save_keeping_rest(&original, &doc, &[TRACKED]);
        assert_eq!(
            pieces(&paragraph(&reopened(&saved), TRACKED)).concat(),
            expected
        );
    }
}

fn an_inserted_image_is_saved_with_its_picture(body: Body) {
    let (original, doc) = opened(body);
    let picture = paragraph(&reopened(&original), PICTURE);
    let src = picture["content"][1]["content"][0]["image"]["src"]
        .as_str()
        .unwrap()
        .to_owned();
    doc.insert_embed(
        &ctx(),
        at(&doc, "body", RUNS, 2),
        "image",
        vec![
            ("src".to_owned(), Any::from(src.clone())),
            ("width".to_owned(), Any::from(20.0)),
            ("height".to_owned(), Any::from(20.0)),
        ],
    )
    .unwrap();
    let saved = save_keeping_rest(&original, &doc, &[RUNS]);
    let pieces = pieces(&paragraph(&reopened(&saved), RUNS));
    assert_eq!(
        pieces[..3],
        [
            "Al".to_owned(),
            format!("image {:?}", src),
            "pha ".to_owned()
        ]
    );
}

fn without_numbering(bytes: &[u8]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, data) in entries(bytes) {
        if name == "word/numbering.xml" {
            continue;
        }
        let data = match name.as_str() {
            "word/_rels/document.xml.rels" | "[Content_Types].xml" => {
                let xml = String::from_utf8(data).unwrap();
                xml.split('<')
                    .filter(|tag| !tag.contains("numbering"))
                    .collect::<Vec<_>>()
                    .join("<")
                    .into_bytes()
            }
            _ => data,
        };
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        std::io::Write::write_all(&mut zip, &data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn put_on_a_new_list(doc: &EditingDoc, para: &str, kind: ListKind) {
    let attrs = doc
        .ensure_list_definition(&ctx(), "body", para, kind)
        .unwrap();
    doc.set_paragraph_attrs(
        &ctx(),
        &select(para),
        &ParaAttrDelta {
            other: attrs
                .into_iter()
                .map(|(key, value)| (key, Some(value)))
                .collect(),
            ..ParaAttrDelta::default()
        },
    )
    .unwrap();
}

fn list_format(saved: &[u8], para: &str) -> (f64, String) {
    let paragraph = paragraph(&reopened(saved), para);
    (
        paragraph["formatting"]["numPr"]["numId"].as_f64().unwrap(),
        paragraph["listRendering"]["numFmt"]
            .as_str()
            .unwrap()
            .to_owned(),
    )
}

fn paragraphs_on_new_lists_get_their_own_list_definitions(body: Body) {
    let (original, doc) = opened(body);
    put_on_a_new_list(&doc, PLAIN, ListKind::Bullet);
    put_on_a_new_list(&doc, HEADING, ListKind::Numbered);
    let saved = save_keeping_rest(&original, &doc, &[PLAIN, HEADING]);
    let (bullet_list, bullet) = list_format(&saved, PLAIN);
    let (numbered_list, number) = list_format(&saved, HEADING);
    assert_eq!(bullet, "bullet");
    assert_eq!(number, "decimal");
    assert!(
        ![1.0, bullet_list].contains(&numbered_list) && bullet_list != 1.0,
        "{bullet_list} {numbered_list}"
    );
    assert_eq!(list_format(&saved, LIST_ONE), (1.0, "decimal".to_owned()));
    let numbering =
        String::from_utf8(entries(&saved).remove("word/numbering.xml").unwrap()).unwrap();
    let source =
        String::from_utf8(entries(&original).remove("word/numbering.xml").unwrap()).unwrap();
    let source_list =
        &source[source.find("<w:abstractNum ").unwrap()..source.find("</w:abstractNum>").unwrap()];
    assert!(numbering.contains(source_list), "{numbering}");
    let bullet_list = numbering
        .split("<w:abstractNum ")
        .find(|definition| definition.contains(r#"w:val="bullet""#))
        .unwrap();
    let bullet_level = &bullet_list[..bullet_list.find("</w:lvl>").unwrap()];
    assert!(
        bullet_level.contains(r#"w:ascii="Symbol""#),
        "{bullet_level}"
    );
}

#[test]
fn a_new_list_in_a_file_without_numbering_adds_the_numbering_part() {
    let original = without_numbering(&fixture::docx(Body::Spliced));
    let doc = EditingDoc::new(1);
    docx_edit::seed_from_docx(&doc, &original).unwrap();
    put_on_a_new_list(&doc, PLAIN, ListKind::Bullet);
    let saved = save_keeping_rest(&original, &doc, &[PLAIN]);
    assert_eq!(list_format(&saved, PLAIN).1, "bullet");
    let package = entries(&saved);
    assert!(
        String::from_utf8_lossy(&package["word/_rels/document.xml.rels"])
            .contains(r#"Target="numbering.xml""#)
    );
}

fn a_paragraph_moved_from_a_new_list_to_a_source_list_saves_on_the_source_list(body: Body) {
    let (original, doc) = opened(body);
    put_on_a_new_list(&doc, PLAIN, ListKind::Numbered);
    let num_pr = std::collections::HashMap::from([
        ("numId".to_owned(), Any::from(1.0)),
        ("ilvl".to_owned(), Any::from(0.0)),
    ]);
    doc.set_paragraph_attrs(
        &ctx(),
        &select(PLAIN),
        &ParaAttrDelta {
            other: BTreeMap::from([("numPr".to_owned(), Some(Any::from(num_pr)))]),
            ..ParaAttrDelta::default()
        },
    )
    .unwrap();
    let saved = save_keeping_rest(&original, &doc, &[PLAIN]);
    assert_eq!(list_format(&saved, PLAIN), (1.0, "decimal".to_owned()));
}

on_both_bodies! {
    page_and_column_breaks_before_paragraphs_are_saved,
    text_typed_beside_a_new_column_is_saved,
    cell_text_typed_beside_a_new_table_is_saved,
    table_rows_and_columns_inserted_and_deleted_are_saved,
    a_new_table_and_a_deleted_table_are_saved,
    a_section_break_ends_a_section_at_its_paragraph,
    section_margins_are_saved_beside_text_edits,
    final_section_margins_alone_are_saved,
    a_paragraph_moved_from_a_new_list_to_a_source_list_saves_on_the_source_list,
    paragraphs_on_new_lists_get_their_own_list_definitions,
    an_inserted_image_is_saved_with_its_picture,
    a_link_set_on_text_is_saved_as_a_hyperlink,
    a_removed_link_leaves_its_text_plain,
    a_typed_tab_and_line_break_are_saved,
    text_typed_beside_fields_pictures_and_note_marks_keeps_them,
    text_typed_in_headers_footers_and_notes_is_saved,
    text_typed_with_track_changes_is_saved_as_an_insertion,
    text_deleted_with_track_changes_is_saved_as_a_deletion,
    accepted_and_rejected_changes_are_saved_resolved,
    text_typed_at_the_start_of_a_paragraph_joins_its_first_run,
    underline_a_style_gives_is_turned_off_explicitly,
    a_save_without_edits_is_the_source_package,
    an_edit_the_save_cannot_write_is_refused,
    typed_text_lands_in_the_run_it_was_typed_into,
    bold_applied_to_a_range_splits_only_the_runs_it_covers,
    character_formatting_set_on_a_range_reaches_its_runs,
    formatting_removed_from_a_source_run_is_turned_off,
    paragraph_alignment_spacing_and_indent_are_written,
    paragraph_style_changes_are_written,
    a_paragraph_joins_the_numbered_list_above_it,
    a_list_item_taken_off_its_list_loses_its_numbering,
    split_paragraphs_save_with_new_word_paragraph_ids,
    a_paragraph_split_from_a_heading_keeps_the_heading_style,
    a_deleted_paragraph_is_gone_and_its_neighbours_keep_their_bytes,
    text_typed_in_a_table_cell_is_saved_in_that_cell,
    a_new_comment_and_its_reply_are_saved_on_their_range,
    resolving_a_comment_marks_it_done,
    a_deleted_comment_leaves_no_range_or_reference_behind,
}
