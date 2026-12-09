use std::collections::HashMap;

use docx_edit::{CreatedListDefinition, EditingDoc, ListKind};
use docx_parse::numbering::NumberingDefinitions;
use serde_json::{Value, json};

use super::Stories;
use super::formatting::Attrs;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const NUMBERING_TYPE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering";
const NUMBERING_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml";
const BULLET_FONTS: [&str; 3] = ["Symbol", "Courier New", "Wingdings"];

pub type NumIds = HashMap<String, f64>;

pub fn write_created_lists(
    doc: &EditingDoc,
    parts: &mut Vec<(String, Vec<u8>)>,
    document_path: &str,
    numbering: &NumberingDefinitions,
) -> Result<NumIds, String> {
    let in_use = doc.list_definition_keys_in_use();
    let created: Vec<CreatedListDefinition> = doc
        .created_list_definitions()
        .into_iter()
        .filter(|definition| in_use.contains(&definition.key))
        .collect();
    if created.is_empty() {
        return Ok(NumIds::new());
    }
    let next = |ids: &mut dyn Iterator<Item = f64>| ids.fold(0.0, f64::max) + 1.0;
    let first_abstract = next(&mut numbering.abstract_nums.iter().map(|it| it.abstract_num_id));
    let referenced = parts
        .iter()
        .filter_map(|(_, data)| std::str::from_utf8(data).ok())
        .flat_map(|xml| xml.split(r#"<w:numId w:val=""#).skip(1))
        .filter_map(|rest| rest.split('"').next()?.parse::<f64>().ok());
    let first_num = next(&mut numbering.nums.iter().map(|it| it.num_id).chain(referenced));

    let mut num_ids = NumIds::new();
    let (mut abstracts, mut nums) = (String::new(), String::new());
    for (index, definition) in created.into_iter().enumerate() {
        let (abstract_num_id, num_id) = (first_abstract + index as f64, first_num + index as f64);
        abstracts.push_str(&abstract_numbering(abstract_num_id, &definition));
        nums.push_str(&format!(
            r#"<w:num w:numId="{num_id}"><w:abstractNumId w:val="{abstract_num_id}"/></w:num>"#
        ));
        num_ids.insert(definition.key, num_id);
    }

    let folder = document_path
        .rsplit_once('/')
        .map_or("", |(folder, _)| folder);
    let numbering_part = format!("{folder}/numbering.xml")
        .trim_start_matches('/')
        .to_owned();
    match parts.iter_mut().find(|(name, _)| *name == numbering_part) {
        Some((_, data)) => *data = spliced(&numbering_part, data, &abstracts, &nums)?.into_bytes(),
        None => {
            parts.push((
                numbering_part.clone(),
                format!(
                    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:numbering xmlns:w="{W}">{abstracts}{nums}</w:numbering>"#
                )
                .into_bytes(),
            ));
            let document_name = document_path.rsplit('/').next().unwrap_or(document_path);
            let rels = format!("{folder}/_rels/{document_name}.rels")
                .trim_start_matches('/')
                .to_owned();
            let id = unused_relationship_id(parts, &rels);
            insert_before(
                parts,
                &rels,
                "</Relationships>",
                &format!(
                    r#"<Relationship Id="{id}" Type="{NUMBERING_TYPE}" Target="numbering.xml"/>"#
                ),
            )?;
            insert_before(
                parts,
                "[Content_Types].xml",
                "</Types>",
                &format!(
                    r#"<Override PartName="/{numbering_part}" ContentType="{NUMBERING_CONTENT_TYPE}"/>"#
                ),
            )?;
        }
    }
    Ok(num_ids)
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn abstract_numbering(abstract_num_id: f64, definition: &CreatedListDefinition) -> String {
    let levels: String = definition
        .level_formats()
        .iter()
        .zip(&definition.level_texts)
        .enumerate()
        .map(|(level, (format, text))| {
            let fonts = match definition.kind {
                ListKind::Bullet => {
                    let font = BULLET_FONTS[level % BULLET_FONTS.len()];
                    format!(
                        r#"<w:rPr><w:rFonts w:ascii="{font}" w:hAnsi="{font}" w:hint="default"/></w:rPr>"#
                    )
                }
                ListKind::Numbered => String::new(),
            };
            format!(
                r#"<w:lvl w:ilvl="{level}"><w:start w:val="1"/><w:numFmt w:val="{format}"/><w:lvlText w:val="{}"/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="{}" w:hanging="360"/></w:pPr>{fonts}</w:lvl>"#,
                escaped(text),
                (level + 1) * 720
            )
        })
        .collect();
    format!(
        r#"<w:abstractNum w:abstractNumId="{abstract_num_id}"><w:multiLevelType w:val="hybridMultilevel"/>{levels}</w:abstractNum>"#
    )
}

fn spliced(part: &str, source: &[u8], abstracts: &str, nums: &str) -> Result<String, String> {
    let source = std::str::from_utf8(source).map_err(|error| error.to_string())?;
    let end = source
        .rfind("</w:numbering>")
        .filter(|_| source.contains(&format!(r#"xmlns:w="{W}""#)))
        .ok_or_else(|| format!("{part} cannot take the lists the editor created"))?;
    let first_num = source.find("<w:num ").unwrap_or(end);
    Ok([
        &source[..first_num],
        abstracts,
        &source[first_num..end],
        nums,
        &source[end..],
    ]
    .concat())
}

fn unused_relationship_id(parts: &[(String, Vec<u8>)], rels: &str) -> String {
    let taken = parts
        .iter()
        .find(|(name, _)| name == rels)
        .map(|(_, data)| String::from_utf8_lossy(data).into_owned())
        .unwrap_or_default();
    (1..)
        .map(|index| format!("rIdNumbering{index}"))
        .find(|id| !taken.contains(&format!(r#"Id="{id}""#)))
        .unwrap_or_default()
}

fn insert_before(
    parts: &mut [(String, Vec<u8>)],
    part: &str,
    end_tag: &str,
    entry: &str,
) -> Result<(), String> {
    let (_, data) = parts
        .iter_mut()
        .find(|(name, _)| name == part)
        .ok_or_else(|| format!("the package has no {part}"))?;
    let xml = String::from_utf8_lossy(data).into_owned();
    let at = xml
        .rfind(end_tag)
        .ok_or_else(|| format!("{part} has no {end_tag}"))?;
    *data = [&xml[..at], entry, &xml[at..]].concat().into_bytes();
    Ok(())
}

fn created_list_key(mark: &Attrs) -> Option<String> {
    let reference = mark.get(docx_edit::LIST_DEF)?;
    let recorded = reference.get("numId").and_then(Value::as_f64)?;
    let carried = mark
        .get("numPr")
        .and_then(|num_pr| num_pr.get("numId"))
        .and_then(Value::as_f64);
    (carried == Some(recorded))
        .then(|| reference.get("key")?.as_str().map(str::to_owned))
        .flatten()
}

pub fn point_at_written_lists(stories: &mut Stories, num_ids: &NumIds) {
    for paragraph in stories.paragraphs.values_mut() {
        let Some(key) = created_list_key(&paragraph.mark) else {
            paragraph.mark.remove(docx_edit::LIST_DEF);
            continue;
        };
        let Some(num_id) = num_ids.get(&key) else {
            continue;
        };
        if let Some(num_pr) = paragraph.mark.get_mut("numPr") {
            num_pr["numId"] = json!(num_id);
        }
        paragraph.mark.remove(docx_edit::LIST_DEF);
    }
}
