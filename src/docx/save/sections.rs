use std::collections::HashMap;

use docx_edit::{EditingDoc, SectionInfo};
use docx_parse::SectionProperties;
use docx_parse::serializer::{SectionEdit, SectionEdits};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use super::SourceParagraph;
use super::verify::normal;

const FINAL: &str = "final";
const WRITABLE: [&str; 11] = [
    "sectionStart",
    "orientation",
    "pageWidth",
    "pageHeight",
    "marginTop",
    "marginBottom",
    "marginLeft",
    "marginRight",
    "headerDistance",
    "footerDistance",
    "gutter",
];

pub fn section_edits(
    doc: &EditingDoc,
    baseline: &EditingDoc,
    body_order: &[String],
    sources: &HashMap<String, SourceParagraph>,
    document_xml: &[u8],
) -> Result<Option<SectionEdits>, String> {
    let (was, now) = (baseline.list_sections()?, doc.list_sections()?);
    let closing: HashMap<&str, &SectionInfo> = was
        .iter()
        .map(|section| (section.closing_paragraph_id.as_str(), section))
        .collect();
    let mut edits = Vec::new();
    for (index, section) in now.iter().enumerate() {
        let donor = now[index..]
            .iter()
            .find_map(|later| closing.get(later.closing_paragraph_id.as_str()))
            .ok_or("a section has no source section to copy")?;
        let properties = changed_properties(&donor.authored, &section.authored)?;
        if donor.closing_paragraph_id == section.closing_paragraph_id && properties.is_empty() {
            continue;
        }
        let paragraph = match section.closing_paragraph_id.as_str() {
            FINAL => None,
            key => Some(
                body_order
                    .iter()
                    .position(|body_key| body_key == key)
                    .ok_or_else(|| format!("section paragraph {key} is not in the body"))?,
            ),
        };
        let donor = match donor.closing_paragraph_id.as_str() {
            FINAL => None,
            key => Some(
                sources
                    .get(key)
                    .ok_or_else(|| format!("section paragraph {key} has no source"))?
                    .ordinal as usize,
            ),
        };
        edits.push(SectionEdit {
            paragraph,
            body_paragraphs: paragraph.map(|_| body_order.len()),
            donor,
            properties: Value::Object(properties),
        });
    }
    Ok((!edits.is_empty()).then(|| SectionEdits {
        only_sections: false,
        sha256: format!("{:x}", Sha256::digest(document_xml)),
        edits,
    }))
}

pub fn properties(value: Option<&Value>) -> Result<Option<SectionProperties>, String> {
    value
        .filter(|value| value.is_object())
        .map(|value| {
            serde_json::from_value(value.clone())
                .map_err(|error| format!("section properties: {error}"))
        })
        .transpose()
}

pub fn final_properties(doc: &EditingDoc) -> Result<Option<SectionProperties>, String> {
    properties(doc.list_sections()?.last().map(|section| &section.authored))
}

fn changed_properties(was: &Value, now: &Value) -> Result<Map<String, Value>, String> {
    let (was, now) = (
        normal(was).unwrap_or_default(),
        normal(now).unwrap_or_default(),
    );
    let keys: std::collections::BTreeSet<&String> = was
        .as_object()
        .into_iter()
        .chain(now.as_object())
        .flat_map(|map| map.keys())
        .collect();
    let mut changed = Map::new();
    for key in keys {
        let value = now.get(key);
        if value == was.get(key) {
            continue;
        }
        if !WRITABLE.contains(&key.as_str()) {
            return Err(format!(
                "a change to a section's {key} has no Word form here"
            ));
        }
        changed.insert(
            key.clone(),
            value
                .cloned()
                .ok_or_else(|| format!("removing a section's {key} has no Word form here"))?,
        );
    }
    Ok(changed)
}
