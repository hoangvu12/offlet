use std::collections::HashMap;

use docx_edit::EditingDoc;
use docx_parse::comments::Comment;
use serde_json::{Map, Value};

use super::formatting::{self, Attrs};
use super::lists::{self, NumIds};
use super::paragraph::{Item, StoryParagraph};
use super::tables;
use super::{Stories, js_number};

pub fn same_content(
    edited: &EditingDoc,
    baseline: &Stories,
    saved: &[u8],
    num_ids: &NumIds,
) -> Result<(), String> {
    let reread = EditingDoc::new(3);
    docx_edit::seed_from_docx(&reread, saved)
        .map_err(|error| format!("the saved file does not open: {error}"))?;
    let mut want = cells_by_position(Stories::read(edited)?)?;
    let got = cells_by_position(Stories::read(&reread)?)?;
    lists::point_at_written_lists(&mut want, num_ids);
    let mut differences = Vec::new();
    let stories: std::collections::BTreeSet<&String> =
        want.order.keys().chain(got.order.keys()).collect();
    for story in stories {
        let paragraphs = |stories: &'_ Stories| -> Vec<StoryParagraph> {
            stories
                .order
                .get(story)
                .into_iter()
                .flatten()
                .map(|key| stories.paragraphs[key].clone())
                .collect()
        };
        let (want, got) = (paragraphs(&want), paragraphs(&got));
        if want.len() != got.len() {
            differences.push(format!(
                "{story} has {} paragraphs, the saved file {}",
                want.len(),
                got.len()
            ));
            continue;
        }
        for (index, (want, got)) in want.iter().zip(&got).enumerate() {
            let was = baseline.paragraphs.get(&want.key).map(|was| &was.mark);
            if let Some(difference) = paragraph_difference(want, got, was) {
                differences.push(format!(
                    "{story} paragraph {index} ({:?}): {difference}",
                    want.text()
                ));
            }
        }
    }
    differences.extend(comment_differences(edited, &reread, &want, &got)?);
    differences.extend(section_differences(edited, &reread)?);
    if differences.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "the saved file differs from the edited document:\n{}",
            differences.join("\n")
        ))
    }
}

fn cells_by_position(mut stories: Stories) -> Result<Stories, String> {
    let names = tables::positional_story_names(&stories)?;
    stories.order = std::mem::take(&mut stories.order)
        .into_iter()
        .map(|(story, keys)| (names.get(&story).cloned().unwrap_or(story), keys))
        .collect();
    Ok(stories)
}

/// Paragraph values the editor derives once and does not refresh when the
/// style or list they come from changes.
fn stale_after_edit(key: &str, want: &Attrs, was: Option<&Attrs>) -> bool {
    let Some(was) = was else {
        return formatting::present(want.get(key)).is_none()
            && formatting::STYLE_CONTROLLED.contains(&key);
    };
    let changed =
        |key: &str| formatting::present(want.get(key)) != formatting::present(was.get(key));
    let unchanged = !changed(key);
    (changed("pStyle") && unchanged && formatting::STYLE_CONTROLLED.contains(&key))
        || (changed("numPr") && unchanged && formatting::INDENTS.contains(&key))
}

const DERIVED_KEYS: [&str; 2] = ["spacingExplicit", "numPrFromStyle"];
const PAGE_BREAK_BEFORE_RUN: &str = "pageBreakBeforeRun";

/// Word needs a reference mark for every comment, which the editor does not
/// hold for the comments it adds and keeps for the ones it removes.
fn is_comment_reference(item: &Item) -> bool {
    matches!(item, Item::Embed { kind, payload } if kind == "field"
        && payload.get("modelKind").and_then(Value::as_str) == Some("commentReference"))
}

fn content(paragraph: &StoryParagraph) -> Vec<(&Item, &Attrs)> {
    paragraph
        .units
        .iter()
        .filter(|unit| !is_comment_reference(&unit.item))
        .map(|unit| (&unit.item, &*unit.attrs))
        .collect()
}

fn content_offset(paragraph: &StoryParagraph, offset: u32) -> u32 {
    let at = paragraph.unit_at_story_offset(offset);
    let references = paragraph.units[..at]
        .iter()
        .filter(|unit| is_comment_reference(&unit.item))
        .count() as u32;
    offset - references
}

fn paragraph_difference(
    want: &StoryParagraph,
    got: &StoryParagraph,
    was: Option<&Attrs>,
) -> Option<String> {
    let leading = |paragraph: &StoryParagraph| -> Vec<String> {
        let opens_on_page_break =
            paragraph.mark.get(PAGE_BREAK_BEFORE_RUN) == Some(&Value::Bool(true));
        paragraph
            .leading
            .iter()
            .map(|(kind, _)| kind.clone())
            .chain(opens_on_page_break.then(|| "pageBreak".to_owned()))
            .collect()
    };
    if leading(want) != leading(got) {
        return Some(format!(
            "blocks before it {:?} became {:?}",
            leading(want),
            leading(got)
        ));
    }
    let (want_items, got_items) = (content(want), content(got));
    let text = |items: &[(&Item, &Attrs)]| -> String {
        items
            .iter()
            .map(|(item, _)| match item {
                Item::Char(ch) => *ch,
                Item::Embed { .. } => '\u{fffc}',
            })
            .collect()
    };
    if text(&want_items) != text(&got_items) {
        return Some(format!("its text became {:?}", text(&got_items)));
    }
    for (index, ((want_item, want_attrs), (got_item, got_attrs))) in
        want_items.iter().zip(&got_items).enumerate()
    {
        if let (Item::Embed { kind, payload: a }, Item::Embed { payload: b, .. }) =
            (want_item, got_item)
        {
            let (a, b) = (normal_attrs(a), normal_attrs(b));
            if a.iter().any(|(key, value)| b.get(key) != Some(value)) {
                return Some(format!(
                    "its {kind} at {index} {} became {}",
                    Value::Object(a),
                    Value::Object(b)
                ));
            }
        }
        let a = normal_attrs(want_attrs);
        let b = without_added_link_style(&a, normal_attrs(got_attrs));
        let unformatted = a.keys().all(|key| REVISION_KEYS.contains(&key.as_str()));
        let revisions =
            |attrs: &Map<String, Value>| REVISION_KEYS.map(|key| attrs.get(key).cloned());
        let differs = if unformatted {
            revisions(&a) != revisions(&b)
        } else {
            a != b
        };
        if differs {
            return Some(format!(
                "character {index} formatting {} became {}",
                Value::Object(a),
                Value::Object(b)
            ));
        }
    }
    let (a, b) = (normal_attrs(&want.mark), normal_attrs(&got.mark));
    let keys: std::collections::BTreeSet<&String> = a.keys().chain(b.keys()).collect();
    let changed: Vec<String> = keys
        .into_iter()
        .filter(|key| {
            a.get(*key) != b.get(*key)
                && (!key.starts_with("list") || *key == docx_edit::LIST_DEF)
                && !DERIVED_KEYS.contains(&key.as_str())
                && *key != PAGE_BREAK_BEFORE_RUN
                && !stale_after_edit(key, &want.mark, was)
        })
        .map(|key| format!("{key}: {:?} became {:?}", a.get(key), b.get(key)))
        .collect();
    (!changed.is_empty()).then(|| format!("its paragraph properties {}", changed.join("; ")))
}

const REVISION_KEYS: [&str; 2] = ["ins", "del"];

const IDENTITY_KEYS: [&str; 6] = ["id", "rId", "paraId", "docPr", "commentId", "src"];

/// BetterOffice copies a style's complex-script bold and italic onto runs
/// when it restyles a paragraph but not when it seeds one, so these never
/// read back the way they were edited.
const STYLE_ONLY_KEYS: [&str; 2] = ["boldCs", "italicCs"];

pub fn normal(value: &Value) -> Option<Value> {
    match value {
        Value::Null | Value::Bool(false) => None,
        Value::Number(number) => number
            .as_f64()
            .and_then(serde_json::Number::from_f64)
            .map(Value::Number),
        Value::Array(items) => Some(Value::Array(
            items
                .iter()
                .map(|item| normal(item).unwrap_or(Value::Null))
                .collect(),
        )),
        Value::Object(map) => {
            let map = normal_map(map.iter());
            (!map.is_empty()).then_some(Value::Object(map))
        }
        other => Some(other.clone()),
    }
}

fn normal_map<'a>(entries: impl Iterator<Item = (&'a String, &'a Value)>) -> Map<String, Value> {
    entries
        .filter(|(key, _)| {
            !key.starts_with('_') && !IDENTITY_KEYS.contains(&key.as_str()) && !STYLE_ONLY_KEYS.contains(&key.as_str())
        })
        .filter_map(|(key, value)| normal(value).map(|value| (key.clone(), value)))
        .collect()
}

fn without_added_link_style(
    want: &Map<String, Value>,
    mut got: Map<String, Value>,
) -> Map<String, Value> {
    let link_style = got
        .get("runStyle")
        .and_then(|style| style.get("styleId"))
        .and_then(Value::as_str)
        == Some(super::styles::HYPERLINK);
    if want.contains_key("hyperlink") && link_style {
        if !want.contains_key("runStyle") {
            got.remove("runStyle");
        }
        got.retain(|key, value| {
            want.contains_key(key) || value.get("inheritedHyperlink") != Some(&Value::Bool(true))
        });
    }
    got
}

fn normal_attrs(attrs: &Attrs) -> Map<String, Value> {
    let mut map = normal_map(attrs.iter());
    if let Some(color) = map
        .get("highlight")
        .and_then(|highlight| highlight.get("color"))
        .cloned()
    {
        map.insert("highlight".to_owned(), color);
    }
    map
}

/// Fails unless the comments `saved` holds are `expected`, by id, author,
/// thread, state and text. The editor holds no state for comments it seeded,
/// so this reads the saved file's comments part rather than a reseed.
pub fn same_comments(expected: &[Comment], saved: &[u8]) -> Result<(), String> {
    let summary = |comment: &Comment| {
        let text: String = comment
            .content
            .iter()
            .map(|paragraph| {
                serde_json::to_value(paragraph)
                    .ok()
                    .map(|value| texts(&value))
                    .unwrap_or_default()
            })
            .collect::<Vec<_>>()
            .join("\n");
        (
            js_number(comment.id),
            comment.author.clone(),
            comment.parent_id.map(js_number),
            comment.done == Some(true),
            text,
        )
    };
    let mut want: Vec<_> = expected.iter().map(summary).collect();
    let mut got: Vec<_> = super::parse(saved)?
        .document
        .comments
        .unwrap_or_default()
        .iter()
        .map(summary)
        .collect();
    want.sort();
    got.sort();
    if want == got {
        Ok(())
    } else {
        Err(format!("the saved comments {got:?} are not {want:?}"))
    }
}

fn texts(value: &Value) -> String {
    match value {
        Value::Object(map) if map.get("type") == Some(&Value::from("text")) => map
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        Value::Object(map) => map.values().map(texts).collect(),
        Value::Array(items) => items.iter().map(texts).collect(),
        _ => String::new(),
    }
}

fn section_differences(edited: &EditingDoc, reread: &EditingDoc) -> Result<Vec<String>, String> {
    let describe = |doc: &EditingDoc| -> Result<Vec<String>, String> {
        Ok(doc
            .list_sections()?
            .iter()
            .map(|section| {
                format!(
                    "paragraphs {}..{} {}",
                    section.first_paragraph,
                    section.last_paragraph,
                    normal(&section.authored).unwrap_or_default()
                )
            })
            .collect())
    };
    let (want, got) = (describe(edited)?, describe(reread)?);
    Ok(if want == got {
        Vec::new()
    } else {
        vec![format!("sections {want:?} became {got:?}")]
    })
}

fn comment_differences(
    edited: &EditingDoc,
    reread: &EditingDoc,
    want: &Stories,
    got: &Stories,
) -> Result<Vec<String>, String> {
    let describe = |doc: &EditingDoc, stories: &Stories| -> Result<Vec<String>, String> {
        let comments = doc.list_comments().map_err(|error| error.to_string())?;
        let place = |para: &str| -> String {
            stories
                .order
                .iter()
                .find_map(|(story, keys)| {
                    keys.iter()
                        .position(|key| key == para)
                        .map(|index| format!("{story}#{index}"))
                })
                .unwrap_or_else(|| "nowhere".to_owned())
        };
        let at = |loc: &docx_edit::Loc| match stories.paragraphs.get(&loc.para) {
            Some(paragraph) => format!(
                "{}@{}",
                place(&loc.para),
                content_offset(paragraph, loc.offset)
            ),
            None => "nowhere".to_owned(),
        };
        let ranges: HashMap<&str, String> = comments
            .iter()
            .map(|comment| {
                let ranges: Vec<String> = comment
                    .ranges
                    .iter()
                    .map(|range| format!("{}..{}", at(&range.start), at(&range.end)))
                    .collect();
                (comment.id.as_str(), ranges.join(","))
            })
            .collect();
        let mut described: Vec<String> = ranges.into_values().collect();
        described.sort();
        Ok(described)
    };
    let (a, b) = (describe(edited, want)?, describe(reread, got)?);
    Ok(if a == b {
        Vec::new()
    } else {
        vec![format!("comments {a:?} became {b:?}")]
    })
}
