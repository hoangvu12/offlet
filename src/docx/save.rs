use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Read;
use std::sync::Arc;

use docx_edit::{CommentInfo, EditingDoc, ParagraphRef, SplicedPart};
use docx_parse::block::BlockContent;
use docx_parse::comments::Comment;
use docx_parse::paragraph::Paragraph;
use docx_parse::relationships::resolve_relative_path;
use docx_parse::serializer::paragraph_ids::{S13TouchedPart, S13WholePart};
use docx_parse::serializer::{
    S13ParagraphId, S13ParagraphIds, S13PatchedPart, S13SaveOptions, S13SaveReport, S13SaveRequest,
    S13SpliceAnchor, S13SplicedPart, SectionEdits, SerializerDeterminism,
    write_docx_s13_parts_with_report,
};
use docx_parse::table::TableCell;
use docx_parse::{HeaderFooter, Note, S9PackageWire};
use sha2::{Digest, Sha256};

use paragraph::{CommentMark, CommentMarkKind, Ids, Rebuild, StoryParagraph};

mod formatting;
mod lists;
mod paragraph;
mod sections;
mod styles;
mod tables;
mod verify;

#[cfg(test)]
pub(crate) mod fixture;
#[cfg(test)]
mod tests;

pub struct Saved {
    pub bytes: Vec<u8>,
    /// What the writer reports it dropped from parts it had to write whole.
    pub dropped: Vec<String>,
}

/// Writes `doc`, opened from `original`, as a .docx that rewrites only what
/// its edits changed, and checks that the written file reads back as `doc`.
pub fn save(doc: &EditingDoc, original: &[u8]) -> Result<Saved, String> {
    let baseline = EditingDoc::new(2);
    docx_edit::seed_from_docx(&baseline, original)?;
    let (bytes, report, comments, num_ids) = write(doc, &baseline, original)?;
    verify::same_content(doc, &Stories::read(&baseline)?, &bytes, &num_ids)?;
    verify::same_comments(&comments, &bytes)?;
    Ok(Saved {
        bytes,
        dropped: report
            .structure_dropped
            .iter()
            .map(|dropped| format!("{}: {}", dropped.part, dropped.dropped.join(", ")))
            .collect(),
    })
}

fn used_para_ids(parts: &[(String, Vec<u8>)]) -> HashSet<u32> {
    parts
        .iter()
        .filter_map(|(_, data)| std::str::from_utf8(data).ok())
        .flat_map(|xml| xml.split("w14:paraId=\"").skip(1))
        .filter_map(|rest| u32::from_str_radix(rest.get(..8)?, 16).ok())
        .collect()
}

fn write(
    doc: &EditingDoc,
    baseline: &EditingDoc,
    original: &[u8],
) -> Result<(Vec<u8>, S13SaveReport, Vec<Comment>, lists::NumIds), String> {
    let mut parts = unzip(original)?;
    let package = parse(original)?;
    let document_path = docx_parse::relationships::office_document_path(
        &parts,
        &mut docx_parse::xml::ParseBudget::new(&docx_parse::xml::ParseLimits::default()),
    )
    .map_err(|error| error.to_string())?;
    let mut model = Model {
        package,
        document_path,
    };
    let (request, num_ids, table_splice) = model.request(doc, baseline, &mut parts, original)?;
    let comments = model.package.document.comments.unwrap_or_default();
    let (mut bytes, report) = write_docx_s13_parts_with_report(request, &parts, Some(original))
        .map_err(|error| error.to_string())?;
    if let Some(placed) = table_splice {
        let source = parts
            .iter()
            .find(|(name, _)| *name == model.document_path)
            .and_then(|(_, data)| std::str::from_utf8(data).ok())
            .ok_or("the document part is not text")?;
        bytes = tables::with_source_around_tables(&bytes, &model.document_path, source, &placed)?;
    }
    let bytes = styles::with_hyperlink_style(bytes, &model.document_path)?;
    Ok((bytes, report, comments, num_ids))
}

fn parse(bytes: &[u8]) -> Result<S9PackageWire, String> {
    Ok(docx_parse::parse_docx_s9_wire(
        bytes,
        docx_parse::S9ParseOptions {
            detect_variables: false,
            source_ordinals: true,
            ..Default::default()
        },
    )
    .map_err(|error| error.to_string())?
    .document
    .package)
}

fn unzip(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut archive =
        zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|error| error.to_string())?;
    let mut parts = Vec::with_capacity(archive.len());
    for index in 0..archive.len() {
        let mut file = archive.by_index(index).map_err(|error| error.to_string())?;
        if file.is_dir() {
            continue;
        }
        let mut data = Vec::new();
        file.read_to_end(&mut data)
            .map_err(|error| error.to_string())?;
        let name = file.name().map_err(|error| error.to_string())?.into_owned();
        parts.push((name, data));
    }
    Ok(parts)
}

pub fn js_number(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        format!("{}", value as i64)
    } else {
        value.to_string()
    }
}

fn now_iso() -> String {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64);
    let (days, rest) = (millis.div_euclid(86_400_000), millis.rem_euclid(86_400_000));
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        rest / 3_600_000,
        rest / 60_000 % 60,
        rest / 1000 % 60,
        rest % 1000
    )
}

struct Stories {
    paragraphs: HashMap<String, StoryParagraph>,
    order: BTreeMap<String, Vec<String>>,
}

impl Stories {
    fn read(doc: &EditingDoc) -> Result<Self, String> {
        let mut stories = Stories {
            paragraphs: HashMap::new(),
            order: BTreeMap::new(),
        };
        for story in doc.list_stories().stories {
            let segments = doc
                .story_segments(&story.story)
                .map_err(|error| error.to_string())?;
            let paragraphs = paragraph::story_paragraphs(segments);
            stories.order.insert(
                story.story.clone(),
                paragraphs
                    .iter()
                    .map(|paragraph| paragraph.key.clone())
                    .collect(),
            );
            for paragraph in paragraphs {
                stories.paragraphs.insert(paragraph.key.clone(), paragraph);
            }
        }
        Ok(stories)
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct SourceParagraph {
    part: String,
    ordinal: u32,
}

fn sources(doc: &EditingDoc) -> HashMap<String, SourceParagraph> {
    doc.paragraph_identities()
        .paragraphs
        .into_iter()
        .filter_map(|identity| match (identity.paragraph, identity.source) {
            (ParagraphRef::Session { para_id, .. }, Some(source)) => Some((
                para_id,
                SourceParagraph {
                    part: source
                        .part_uri
                        .strip_prefix('/')
                        .unwrap_or(&source.part_uri)
                        .to_owned(),
                    ordinal: source.paragraph_ordinal,
                },
            )),
            _ => None,
        })
        .collect()
}

struct Model {
    package: S9PackageWire,
    document_path: String,
}

enum Anchor {
    After(u32),
    Before(u32),
}

impl Model {
    fn roots(&mut self, part: &str) -> Vec<&mut Vec<BlockContent>> {
        let S9PackageWire {
            document,
            header_entries,
            footer_entries,
            footnotes,
            endnotes,
            footnote_separators,
            endnote_separators,
            relationship_entries,
            ..
        } = &mut self.package;
        if part == self.document_path {
            return vec![&mut document.content];
        }
        let document_path = &self.document_path;
        let in_part = |id: &str| {
            relationship_entries
                .iter()
                .find(|(entry, _)| entry == id)
                .and_then(|(_, relationship)| {
                    resolve_relative_path(document_path, &relationship.target).ok()
                })
                .is_some_and(|path| path == part)
        };
        let mut roots: Vec<&mut Vec<BlockContent>> = header_entries
            .iter_mut()
            .flatten()
            .chain(footer_entries.iter_mut().flatten())
            .filter(|(id, _)| in_part(id))
            .map(|(_, story): &mut (String, HeaderFooter)| &mut story.content)
            .collect();
        let notes = if part.ends_with("footnotes.xml") {
            Some((footnote_separators, footnotes))
        } else if part.ends_with("endnotes.xml") {
            Some((endnote_separators, endnotes))
        } else {
            None
        };
        if let Some((separators, notes)) = notes {
            roots.extend(
                separators
                    .iter_mut()
                    .flatten()
                    .chain(notes.iter_mut().flatten())
                    .map(|note: &mut Note| &mut note.content),
            );
        }
        roots
    }

    fn find(&mut self, part: &str, ordinal: u32) -> Option<Paragraph> {
        self.roots(part)
            .into_iter()
            .find_map(|root| find(root, ordinal).cloned())
    }

    fn max_revision_id(&self) -> f64 {
        fn visit(value: &serde_json::Value, max: &mut f64) {
            match value {
                serde_json::Value::Object(map) => {
                    if let Some(id) = map.get("info").and_then(|info| info["id"].as_f64()) {
                        *max = max.max(id);
                    }
                    map.values().for_each(|value| visit(value, max));
                }
                serde_json::Value::Array(items) => items.iter().for_each(|value| visit(value, max)),
                _ => {}
            }
        }
        let mut max = 0.0;
        visit(
            &serde_json::to_value(&self.package).unwrap_or_default(),
            &mut max,
        );
        max
    }

    fn request(
        &mut self,
        doc: &EditingDoc,
        baseline: &EditingDoc,
        parts: &mut Vec<(String, Vec<u8>)>,
        original: &[u8],
    ) -> Result<(S13SaveRequest, lists::NumIds, Option<Vec<tables::Placed>>), String> {
        let mut plan = doc.paragraph_save_plan();
        let num_ids =
            lists::write_created_lists(doc, parts, &self.document_path, &self.package.numbering)?;
        let mut edited = Stories::read(doc)?;
        lists::point_at_written_lists(&mut edited, &num_ids);
        let before = Stories::read(baseline)?;
        let baseline_keys: HashMap<SourceParagraph, String> = sources(baseline)
            .into_iter()
            .map(|(key, at)| (at, key))
            .collect();
        let mut revisions = BTreeMap::new();
        let mut next_revision = self.max_revision_id() + 1.0;
        let mut ids = Ids {
            revisions: &mut revisions,
            next_revision: &mut next_revision,
        };
        let used = used_para_ids(parts);
        let comments = self.comments(doc, baseline)?;
        let mut new_paragraphs = NewParagraphs {
            edited: &edited,
            before: &before,
            baseline_keys: &baseline_keys,
            comments: &comments,
            para_ids: Box::new((1..0x8000_0000u32).filter(|id| !used.contains(id))),
            assigned: HashMap::new(),
        };

        let edited_sources = sources(doc);
        let document_planned = plan
            .spliced_parts
            .iter()
            .chain(&plan.whole_parts)
            .chain(&plan.section_spliced_parts)
            .map(|part| &part.part)
            .chain(plan.patched_parts.iter().map(|(part, _)| part))
            .any(|part| part.trim_start_matches('/') == self.document_path);
        let mut unplanned_document = (!document_planned).then(|| {
            unplanned_part(
                &self.document_path,
                &edited_sources,
                &baseline_keys,
                &edited,
                &before,
            )
        });
        let untouched_blocks = self.package.document.content.clone();

        let whole: BTreeSet<String> = plan
            .whole_parts
            .iter()
            .map(|part| part.part.clone())
            .collect();
        for part in plan
            .spliced_parts
            .iter_mut()
            .chain(plan.whole_parts.iter_mut())
            .chain(
                plan.section_spliced_parts
                    .iter_mut()
                    .filter(|part| !whole.contains(&part.part)),
            )
            .chain(unplanned_document.iter_mut())
        {
            for (ordinal, key) in &part.paragraphs {
                if comments.touched.contains(key) && !part.changed.contains(ordinal) {
                    part.changed.push(*ordinal);
                }
            }
            part.changed.sort_unstable();
            let keys: HashMap<&str, u32> = part
                .paragraphs
                .iter()
                .map(|(ordinal, key)| (key.as_str(), *ordinal))
                .collect();
            let mut rebuilt = Vec::new();
            for (ordinal, key) in &part.paragraphs {
                if !part.changed.contains(ordinal) {
                    continue;
                }
                let now = edited
                    .paragraphs
                    .get(key)
                    .ok_or_else(|| format!("paragraph {key} is not in its story"))?;
                let was = baseline_keys
                    .get(&SourceParagraph {
                        part: part.part.clone(),
                        ordinal: *ordinal,
                    })
                    .and_then(|key| before.paragraphs.get(key))
                    .ok_or_else(|| format!("paragraph {key} has no source to compare with"))?;
                let source = self
                    .find(&part.part, *ordinal)
                    .ok_or_else(|| format!("paragraph {key} is not in {}", part.part))?;
                let paragraph = paragraph::rebuild(
                    &Rebuild {
                        source: Some((&source, was)),
                        edited: now,
                        comments: comments.marks(key),
                    },
                    None,
                    &mut ids,
                )?;
                rebuilt.push((*ordinal, paragraph));
            }
            let mut inserted = Vec::new();
            for (story, order) in &edited.order {
                if !order.iter().any(|key| keys.contains_key(key.as_str())) {
                    continue;
                }
                for (anchor, group) in new_paragraph_groups(story, order, &keys, &edited)? {
                    let (Anchor::After(beside) | Anchor::Before(beside)) = anchor;
                    let template = self.find(&part.part, beside);
                    let mut paragraphs = Vec::new();
                    for key in group {
                        paragraphs.push(new_paragraphs.build(
                            &part.part,
                            &key,
                            template.as_ref(),
                            &mut ids,
                        )?);
                    }
                    inserted.push((anchor, paragraphs));
                }
            }
            let removed = part.removed.clone();
            let mut roots = self.roots(&part.part);
            for (ordinal, paragraph) in rebuilt {
                if !roots
                    .iter_mut()
                    .any(|root| replace(root, ordinal, &paragraph))
                {
                    return Err(format!("{} has no paragraph {ordinal}", part.part));
                }
            }
            for (anchor, paragraphs) in inserted {
                if !roots
                    .iter_mut()
                    .any(|root| insert(root, &anchor, &paragraphs))
                {
                    return Err(format!(
                        "{} has no paragraph to put new ones beside",
                        part.part
                    ));
                }
            }
            for ordinal in removed {
                if !roots.iter_mut().any(|root| remove(root, ordinal)) {
                    return Err(format!(
                        "{} has no paragraph {ordinal} to remove",
                        part.part
                    ));
                }
            }
        }
        let assigned = new_paragraphs.assigned.clone();
        let document_path = self.document_path.clone();
        let position_of = |blocks: &[BlockContent], key: &str| {
            blocks.iter().position(|block| match block {
                BlockContent::Paragraph(paragraph) => match edited_sources.get(key) {
                    Some(source) => {
                        source.part == document_path
                            && paragraph.source_ordinal == Some(source.ordinal)
                    }
                    None => assigned
                        .get(key)
                        .is_some_and(|id| paragraph.para_id.as_ref() == Some(id)),
                },
                _ => false,
            })
        };
        let mut cell_content = |story: &str, template: Option<&TableCell>| {
            let template = template.and_then(|cell| {
                cell.content.iter().find_map(|block| match block {
                    BlockContent::Paragraph(paragraph) => Some(&**paragraph),
                    _ => None,
                })
            });
            edited
                .order
                .get(story)
                .into_iter()
                .flatten()
                .map(|key| {
                    new_paragraphs
                        .build(&document_path, key, template, &mut ids)
                        .map(|paragraph| BlockContent::Paragraph(Arc::new(paragraph)))
                })
                .collect()
        };
        let anchor_ordinal = |key: &str| {
            edited_sources
                .get(key)
                .filter(|source| source.part == document_path)
                .map(|source| source.ordinal)
        };
        let placed = tables::rebuild_body_tables(
            &mut self.package.document.content,
            &edited,
            &before,
            &tables::Anchors {
                position: &position_of,
                ordinal: &anchor_ordinal,
            },
            &mut cell_content,
        )?;
        drop(new_paragraphs);
        let table_splice = placed
            .filter(|_| !document_planned)
            .filter(|_| {
                same_blocks_beside_tables(&untouched_blocks, &self.package.document.content)
            })
            .map(|placed| {
                tables::edited_tables_restructured(
                    placed,
                    &untouched_blocks,
                    &self.package.document.content,
                )
            });

        let to_json = |comments: &Option<Vec<Comment>>| serde_json::to_value(comments).ok();
        if to_json(&comments.model) != to_json(&self.package.document.comments) {
            plan.patched_parts
                .retain(|(part, _)| !part.ends_with("/comments.xml"));
        }
        self.package.document.comments = comments.model;

        let document_xml = parts
            .iter()
            .find(|(name, _)| *name == self.document_path)
            .map(|(_, data)| data.as_slice())
            .ok_or("the package has no document part")?;
        let section_edits = sections::section_edits(
            doc,
            baseline,
            edited.order.get("body").map_or(&[], Vec::as_slice),
            &sources(baseline),
            document_xml,
        )?;
        if section_edits.is_some() {
            self.package.document.final_section_properties = sections::final_properties(doc)?;
        }
        let paragraph_ids =
            paragraph_ids(plan, comments.removed, section_edits, &self.document_path);

        let package = &self.package;
        let mut body =
            serde_json::to_value(&package.document).map_err(|error| error.to_string())?;
        if let Some(body) = body.as_object_mut() {
            body.remove("sections");
        }
        let request = S13SaveRequest {
            determinism: SerializerDeterminism {
                seed: format!("{:x}", Sha256::digest(original)),
                now: now_iso(),
            },
            document: serde_json::from_value(body)
                .map_err(|error| format!("document body: {error}"))?,
            header_entries: package.header_entries.clone().unwrap_or_default(),
            footer_entries: package.footer_entries.clone().unwrap_or_default(),
            footnotes: package.footnotes.clone().unwrap_or_default(),
            endnotes: package.endnotes.clone().unwrap_or_default(),
            footnote_separators: package.footnote_separators.clone().unwrap_or_default(),
            endnote_separators: package.endnote_separators.clone().unwrap_or_default(),
            relationship_entries: package.relationship_entries.clone(),
            numbering: Some(package.numbering.clone()),
            options: S13SaveOptions {
                update_modified_date: false,
                modified_by: None,
            },
            selective: None,
            paragraph_ids: Some(paragraph_ids),
        };
        Ok((request, num_ids, table_splice))
    }

    fn comments(&self, doc: &EditingDoc, baseline: &EditingDoc) -> Result<Comments, String> {
        let model = self.package.document.comments.clone().unwrap_or_default();
        let live = doc.list_comments().map_err(|error| error.to_string())?;
        let was = baseline
            .list_comments()
            .map_err(|error| error.to_string())?;
        let mut numbers = BTreeMap::new();
        let mut next = model.iter().map(|comment| comment.id).fold(-1.0, f64::max) + 1.0;
        for comment in &live {
            let known = comment
                .id
                .parse::<f64>()
                .ok()
                .filter(|id| model.iter().any(|source| source.id == *id));
            let id = known.unwrap_or_else(|| {
                next += 1.0;
                next - 1.0
            });
            numbers.insert(comment.id.clone(), id);
        }
        let referenced: BTreeSet<String> = doc
            .list_stories()
            .stories
            .iter()
            .filter_map(|story| doc.story_segments(&story.story).ok())
            .flatten()
            .filter_map(|segment| match segment.content {
                docx_edit::SegmentContent::OtherEmbed { payload, .. } => {
                    payload.get("commentId").map(|id| match id {
                        yrs::Any::Number(number) => js_number(*number),
                        yrs::Any::BigInt(number) => number.to_string(),
                        other => other.to_string(),
                    })
                }
                _ => None,
            })
            .collect();
        let mut marks: HashMap<String, Vec<CommentMark>> = HashMap::new();
        for comment in &live {
            let id = numbers[&comment.id];
            for range in &comment.ranges {
                for (loc, kind) in [
                    (&range.start, CommentMarkKind::Start),
                    (&range.end, CommentMarkKind::End),
                ] {
                    marks
                        .entry(loc.para.clone())
                        .or_default()
                        .push(CommentMark {
                            id,
                            at: loc.offset,
                            kind,
                        });
                }
            }
            if !referenced.contains(&js_number(id))
                && let Some(last) = comment.ranges.last()
            {
                marks
                    .entry(last.end.para.clone())
                    .or_default()
                    .push(CommentMark {
                        id,
                        at: last.end.offset,
                        kind: CommentMarkKind::Reference,
                    });
            }
        }
        let baseline_sources = sources(baseline);
        let edited_sources = sources(doc);
        let mut was_marks: HashMap<SourceParagraph, Vec<Boundary>> = HashMap::new();
        for comment in &was {
            let Ok(id) = comment.id.parse::<f64>() else {
                continue;
            };
            for range in &comment.ranges {
                for (loc, kind) in [
                    (&range.start, CommentMarkKind::Start),
                    (&range.end, CommentMarkKind::End),
                ] {
                    if let Some(at) = baseline_sources.get(&loc.para) {
                        was_marks
                            .entry(at.clone())
                            .or_default()
                            .push((id, loc.offset, kind));
                    }
                }
            }
        }
        let sorted = |mut marks: Vec<Boundary>| {
            marks.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            marks
        };
        let mut touched = BTreeSet::new();
        for (key, found) in &marks {
            let now = sorted(
                found
                    .iter()
                    .filter(|mark| mark.kind != CommentMarkKind::Reference)
                    .map(|mark| (mark.id, mark.at, mark.kind))
                    .collect(),
            );
            let then = sorted(
                edited_sources
                    .get(key)
                    .and_then(|at| was_marks.get(at))
                    .cloned()
                    .unwrap_or_default(),
            );
            if now != then
                || found
                    .iter()
                    .any(|mark| mark.kind == CommentMarkKind::Reference)
            {
                touched.insert(key.clone());
            }
        }
        for at in was_marks.keys() {
            if let Some(key) = edited_sources
                .iter()
                .find_map(|(key, source)| (source == at).then_some(key))
                && !marks.contains_key(key)
            {
                touched.insert(key.clone());
            }
        }

        let mut comments = Vec::new();
        let mut removed = Vec::new();
        for source in &model {
            match live
                .iter()
                .find(|comment| numbers[&comment.id] == source.id)
            {
                Some(comment) => comments.push(updated_comment(
                    source,
                    comment,
                    was.iter().find(|seeded| seeded.id == comment.id),
                    &numbers,
                )),
                None => removed.push(js_number(source.id)),
            }
        }
        for comment in &live {
            let id = numbers[&comment.id];
            if !model.iter().any(|source| source.id == id) {
                comments.push(new_comment(id, comment, &numbers)?);
            }
        }
        Ok(Comments {
            model: (!comments.is_empty() || !model.is_empty()).then_some(comments),
            marks,
            touched,
            removed,
        })
    }
}

type Boundary = (f64, u32, CommentMarkKind);

struct Comments {
    model: Option<Vec<Comment>>,
    marks: HashMap<String, Vec<CommentMark>>,
    touched: BTreeSet<String>,
    removed: Vec<String>,
}

impl Comments {
    fn marks(&self, key: &str) -> Vec<CommentMark> {
        self.marks.get(key).cloned().unwrap_or_default()
    }
}

fn updated_comment(
    source: &Comment,
    live: &CommentInfo,
    seeded: Option<&CommentInfo>,
    numbers: &BTreeMap<String, f64>,
) -> Comment {
    let mut comment = source.clone();
    if seeded.is_none_or(|seeded| seeded.done != live.done) {
        comment.done = Some(live.done);
    }
    if seeded.is_none_or(|seeded| seeded.parent_id != live.parent_id) {
        comment.parent_id = live
            .parent_id
            .as_ref()
            .and_then(|parent| numbers.get(parent))
            .copied();
    }
    comment
}

fn new_comment(
    id: f64,
    live: &CommentInfo,
    numbers: &BTreeMap<String, f64>,
) -> Result<Comment, String> {
    let text = match &live.body {
        yrs::Any::String(text) => text.to_string(),
        yrs::Any::Null | yrs::Any::Undefined => String::new(),
        other => {
            return Err(format!(
                "comment {} has a body Offlet cannot write: {other:?}",
                live.id
            ));
        }
    };
    let initials: String = live
        .author
        .split_whitespace()
        .filter_map(|word| word.chars().next())
        .collect();
    let paragraph: Paragraph = serde_json::from_value(serde_json::json!({
        "type": "paragraph",
        "formatting": {"styleId": "CommentText"},
        "content": [{"type": "run", "content": [{"type": "text", "text": text, "preserveSpace": true}]}],
    }))
    .map_err(|error| error.to_string())?;
    Ok(Comment {
        id,
        author: live.author.clone(),
        initials: (!initials.is_empty()).then_some(initials),
        date: (!live.date.is_empty()).then(|| live.date.clone()),
        content: vec![paragraph],
        parent_id: live
            .parent_id
            .as_ref()
            .and_then(|parent| numbers.get(parent))
            .copied(),
        done: live.done.then_some(true),
        status: "active".to_owned(),
        author_id: None,
        durable_id: None,
        para_id: None,
        date_utc: None,
        palette_index: 0.0,
        block_content: Vec::new(),
    })
}

struct NewParagraphs<'a> {
    edited: &'a Stories,
    before: &'a Stories,
    baseline_keys: &'a HashMap<SourceParagraph, String>,
    comments: &'a Comments,
    para_ids: Box<dyn Iterator<Item = u32> + 'a>,
    assigned: HashMap<String, String>,
}

impl NewParagraphs<'_> {
    fn build(
        &mut self,
        part: &str,
        key: &str,
        template: Option<&Paragraph>,
        ids: &mut Ids,
    ) -> Result<Paragraph, String> {
        let now = self
            .edited
            .paragraphs
            .get(key)
            .ok_or_else(|| format!("paragraph {key} is not in its story"))?;
        let mut paragraph = paragraph::rebuild(
            &Rebuild {
                source: None,
                edited: now,
                comments: self.comments.marks(key),
            },
            template,
            ids,
        )?;
        let template_was = template
            .and_then(|template| template.source_ordinal)
            .and_then(|ordinal| {
                self.baseline_keys.get(&SourceParagraph {
                    part: part.to_owned(),
                    ordinal,
                })
            })
            .and_then(|key| self.before.paragraphs.get(key));
        if let (Some(template), Some(was)) = (template, template_was) {
            let mut was = was.mark.clone();
            was.remove("_originalFormatting");
            paragraph.formatting =
                formatting::rebase_paragraph(template.formatting.as_ref(), &was, &now.mark)?;
        }
        let id = self
            .para_ids
            .next()
            .ok_or("every Word paragraph ID is taken")?;
        let id = format!("{id:08X}");
        self.assigned.insert(key.to_owned(), id.clone());
        paragraph.para_id = Some(id);
        Ok(paragraph)
    }
}

fn new_paragraph_groups(
    story: &str,
    order: &[String],
    keys: &HashMap<&str, u32>,
    edited: &Stories,
) -> Result<Vec<(Anchor, Vec<String>)>, String> {
    let mut groups: Vec<(Anchor, Vec<String>)> = Vec::new();
    let mut previous: Option<u32> = None;
    let mut pending: Vec<String> = Vec::new();
    for key in order {
        if let Some(ordinal) = keys.get(key.as_str()) {
            if !pending.is_empty() {
                groups.push((Anchor::Before(*ordinal), std::mem::take(&mut pending)));
            }
            previous = Some(*ordinal);
            continue;
        }
        let after_block = !edited.paragraphs[key].leading.is_empty();
        match previous {
            Some(ordinal) if pending.is_empty() && !after_block => match groups.last_mut() {
                Some((Anchor::After(last), group)) if *last == ordinal => group.push(key.clone()),
                _ => groups.push((Anchor::After(ordinal), vec![key.clone()])),
            },
            _ => pending.push(key.clone()),
        }
    }
    if !pending.is_empty() {
        return Err(format!(
            "{story} has new paragraphs with no source paragraph after them"
        ));
    }
    Ok(groups)
}

fn unplanned_part(
    part: &str,
    edited_sources: &HashMap<String, SourceParagraph>,
    baseline_keys: &HashMap<SourceParagraph, String>,
    edited: &Stories,
    before: &Stories,
) -> SplicedPart {
    let mut paragraphs: Vec<(u32, String)> = edited_sources
        .iter()
        .filter(|(_, source)| source.part == part)
        .map(|(key, source)| (source.ordinal, key.clone()))
        .collect();
    paragraphs.sort_unstable();
    let changed = paragraphs
        .iter()
        .filter(|(ordinal, key)| {
            let was = baseline_keys
                .get(&SourceParagraph {
                    part: part.to_owned(),
                    ordinal: *ordinal,
                })
                .and_then(|key| before.paragraphs.get(key));
            match (edited.paragraphs.get(key), was) {
                (Some(now), Some(was)) => now.units != was.units || now.mark != was.mark,
                _ => true,
            }
        })
        .map(|(ordinal, _)| *ordinal)
        .collect();
    let kept: HashSet<u32> = paragraphs.iter().map(|(ordinal, _)| *ordinal).collect();
    let mut removed: Vec<u32> = baseline_keys
        .keys()
        .filter(|source| source.part == part && !kept.contains(&source.ordinal))
        .map(|source| source.ordinal)
        .collect();
    removed.sort_unstable();
    SplicedPart {
        part: part.to_owned(),
        paragraphs,
        changed,
        removed,
        ..SplicedPart::default()
    }
}

fn same_blocks_beside_tables(was: &[BlockContent], now: &[BlockContent]) -> bool {
    let beside = |blocks: &[BlockContent]| -> Vec<Option<serde_json::Value>> {
        blocks
            .iter()
            .filter(|block| !matches!(block, BlockContent::Table(_)))
            .map(|block| serde_json::to_value(block).ok())
            .collect()
    };
    beside(was) == beside(now)
}

fn for_containers(
    blocks: &mut Vec<BlockContent>,
    visit: &mut impl FnMut(&mut Vec<BlockContent>) -> bool,
) -> bool {
    if visit(blocks) {
        return true;
    }
    blocks.iter_mut().any(|block| match block {
        BlockContent::Table(table) => Arc::make_mut(table)
            .rows
            .iter_mut()
            .flat_map(|row| row.cells.iter_mut())
            .any(|cell| for_containers(&mut cell.content, visit)),
        BlockContent::BlockSdt(sdt) => for_containers(&mut Arc::make_mut(sdt).content, visit),
        _ => false,
    })
}

fn position(blocks: &[BlockContent], ordinal: u32) -> Option<usize> {
    blocks.iter().position(|block| {
        matches!(block, BlockContent::Paragraph(paragraph) if paragraph.source_ordinal == Some(ordinal))
    })
}

fn find(blocks: &[BlockContent], ordinal: u32) -> Option<&Paragraph> {
    blocks.iter().find_map(|block| match block {
        BlockContent::Paragraph(paragraph) if paragraph.source_ordinal == Some(ordinal) => {
            Some(&**paragraph)
        }
        BlockContent::Table(table) => table
            .rows
            .iter()
            .flat_map(|row| &row.cells)
            .find_map(|cell| find(&cell.content, ordinal)),
        BlockContent::BlockSdt(sdt) => find(&sdt.content, ordinal),
        _ => None,
    })
}

fn replace(blocks: &mut Vec<BlockContent>, ordinal: u32, paragraph: &Paragraph) -> bool {
    for_containers(blocks, &mut |blocks| match position(blocks, ordinal) {
        Some(at) => {
            blocks[at] = BlockContent::Paragraph(Arc::new(paragraph.clone()));
            true
        }
        None => false,
    })
}

fn remove(blocks: &mut Vec<BlockContent>, ordinal: u32) -> bool {
    for_containers(blocks, &mut |blocks| match position(blocks, ordinal) {
        Some(at) => {
            blocks.remove(at);
            true
        }
        None => false,
    })
}

fn insert(blocks: &mut Vec<BlockContent>, anchor: &Anchor, paragraphs: &[Paragraph]) -> bool {
    let (ordinal, after) = match anchor {
        Anchor::After(ordinal) => (*ordinal, true),
        Anchor::Before(ordinal) => (*ordinal, false),
    };
    for_containers(blocks, &mut |blocks| match position(blocks, ordinal) {
        Some(at) => {
            let at = if after { at + 1 } else { at };
            for (offset, paragraph) in paragraphs.iter().enumerate() {
                blocks.insert(
                    at + offset,
                    BlockContent::Paragraph(Arc::new(paragraph.clone())),
                );
            }
            true
        }
        None => false,
    })
}

fn paragraph_ids(
    mut plan: docx_edit::ParagraphSavePlan,
    removed_comment_ids: Vec<String>,
    section_edits: Option<SectionEdits>,
    document_path: &str,
) -> S13ParagraphIds {
    let is_document = |part: &str| part.trim_start_matches('/') == document_path;
    if section_edits.is_some() {
        plan.patched_parts.retain(|(part, _)| !is_document(part));
    }
    let spliced_document = plan
        .spliced_parts
        .iter()
        .any(|part| is_document(&part.part));
    let section_edits = section_edits.filter(|_| spliced_document);
    let spliced = |part: SplicedPart| S13SplicedPart {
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
                docx_edit::SpliceAnchor::Before(ordinal) => S13SpliceAnchor::Before(ordinal),
                docx_edit::SpliceAnchor::After(ordinal) => S13SpliceAnchor::After(ordinal),
            })
            .collect(),
        removed: part.removed,
        paragraph_patches: part.paragraph_patches,
        legacy_paragraphs: part.legacy_paragraphs,
        table_patches: part.table_patches,
        format_only: part.format_only,
    };
    S13ParagraphIds {
        removed_comment_ids,
        section_edits,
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
        spliced_parts: plan.spliced_parts.into_iter().map(spliced).collect(),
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
