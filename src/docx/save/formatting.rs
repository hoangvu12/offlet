use std::collections::BTreeMap;

use docx_parse::{ParagraphFormatting, TextFormatting};
use serde_json::{Map, Value, json};

pub type Attrs = BTreeMap<String, Value>;

const RUN_FLAGS: [&str; 8] = [
    "bold",
    "italic",
    "allCaps",
    "smallCaps",
    "emboss",
    "imprint",
    "hidden",
    "rtl",
];

const MARK_FIELDS: [(&str, &str, &str); 12] = [
    ("typography", "ligatures", "ligatures"),
    ("typography", "contextualAlternates", "contextualAlternates"),
    ("fontSize", "size", "fontSize"),
    ("fontSize", "sizeCs", "fontSizeCs"),
    ("characterSpacing", "spacing", "spacing"),
    ("characterSpacing", "position", "position"),
    ("characterSpacing", "scale", "scale"),
    ("characterSpacing", "kerning", "kerning"),
    ("emphasisMark", "type", "emphasisMark"),
    ("textEffect", "effect", "effect"),
    ("modernTextEffects", "effects", "modernEffects"),
    ("runStyle", "styleId", "styleId"),
];

pub fn present(value: Option<&Value>) -> Option<&Value> {
    value.filter(|value| !value.is_null())
}

fn without_nulls(value: &Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(_, value)| !value.is_null())
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// The `TextFormatting` fields story attributes resolve to: BetterOffice's
/// `mark_run_formatting`, which is crate-private.
pub fn resolved_run(attrs: &Attrs) -> Map<String, Value> {
    let mut formatting = Map::new();
    for (key, value) in attrs {
        if value.is_null() || *value == Value::Bool(false) {
            continue;
        }
        let field = |name: &str| present(value.get(name)).cloned();
        let (name, carried) = match key.as_str() {
            flag if RUN_FLAGS.contains(&flag) => (flag, Value::Bool(true)),
            "textShadow" => ("shadow", Value::Bool(true)),
            "textOutline" => ("outline", Value::Bool(true)),
            "superscript" | "subscript" => ("vertAlign", json!(key)),
            "underline" | "fontFamily" => (key.as_str(), without_nulls(value)),
            "textColor" => ("color", without_nulls(value)),
            "strike" if field("double") == Some(Value::Bool(true)) => {
                ("doubleStrike", Value::Bool(true))
            }
            "strike" => ("strike", Value::Bool(true)),
            "highlight" => match value {
                Value::Object(_) => match field("color") {
                    Some(color) => ("highlight", color),
                    None => continue,
                },
                Value::String(color) => match color.strip_prefix('#') {
                    Some(rgb) => ("shading", json!({"fill": {"rgb": rgb}})),
                    None => ("highlight", value.clone()),
                },
                _ => continue,
            },
            _ => {
                for &(_, from, to) in MARK_FIELDS.iter().filter(|(mark, ..)| *mark == key) {
                    if let Some(value) = field(from) {
                        formatting.insert(to.to_owned(), value);
                    }
                }
                continue;
            }
        };
        formatting.insert(name.to_owned(), carried);
    }
    formatting
}

fn off(key: &str) -> Option<Value> {
    Some(match key {
        "bold" | "italic" | "allCaps" | "smallCaps" | "emboss" | "imprint" | "hidden" | "rtl"
        | "shadow" | "outline" | "strike" | "doubleStrike" => Value::Bool(false),
        "vertAlign" => json!("baseline"),
        "underline" => json!({"style": "none"}),
        "color" => json!({"auto": true}),
        "highlight" => json!("none"),
        _ => return None,
    })
}

pub fn rebase_run(
    direct: &Map<String, Value>,
    was: &Map<String, Value>,
    wanted: &Map<String, Value>,
) -> Map<String, Value> {
    let mut formatting = direct.clone();
    let keys: std::collections::BTreeSet<&String> = was.keys().chain(wanted.keys()).collect();
    for key in keys {
        if was.get(key) == wanted.get(key) {
            continue;
        }
        match wanted.get(key) {
            Some(value) => {
                formatting.insert(key.clone(), value.clone());
            }
            None if direct.contains_key(key) && !was.contains_key(key) => {}
            None => match off(key) {
                Some(value) => {
                    formatting.insert(key.clone(), value);
                }
                None => {
                    formatting.remove(key);
                }
            },
        }
    }
    formatting
}

pub fn text_formatting(map: Map<String, Value>) -> Result<Option<TextFormatting>, String> {
    if map.is_empty() {
        return Ok(None);
    }
    serde_json::from_value(Value::Object(map))
        .map(Some)
        .map_err(|error| format!("run formatting: {error}"))
}

pub fn to_map<T: serde::Serialize>(value: Option<&T>) -> Map<String, Value> {
    match value.map(serde_json::to_value) {
        Some(Ok(Value::Object(map))) => map,
        _ => Map::new(),
    }
}

const DERIVED_KEYS: [&str; 5] = [
    "_originalRunBoundaries",
    "_originalFormatting",
    "bookmarks",
    "numPrFromStyle",
    "listDef",
];

const LIST_DISPLAY_PREFIX: &str = "list";

pub const STYLE_CONTROLLED: [&str; 20] = [
    "alignment",
    "spaceBefore",
    "spaceBeforeLines",
    "spaceAfterLines",
    "beforeAutospacing",
    "afterAutospacing",
    "spaceAfter",
    "lineSpacing",
    "lineSpacingRule",
    "indentLeft",
    "indentRight",
    "indentFirstLine",
    "hangingIndent",
    "contextualSpacing",
    "keepNext",
    "keepLines",
    "widowControl",
    "pageBreakBefore",
    "outlineLevel",
    "defaultTextFormatting",
];

pub const INDENTS: [&str; 4] = [
    "indentLeft",
    "indentRight",
    "indentFirstLine",
    "hangingIndent",
];

fn formatting_key(key: &str) -> &str {
    match key {
        "pStyle" => "styleId",
        "defaultTextFormatting" => "runProperties",
        key => key,
    }
}

fn is_property(key: &str) -> bool {
    !DERIVED_KEYS.contains(&key)
        && !(key.starts_with(LIST_DISPLAY_PREFIX) && key != "listLevelIndents")
        && key != "listLevelIndents"
        && !matches!(key, "sectPr" | "pPrIns" | "pPrDel" | "pPrChange")
}

pub fn rebase_paragraph(
    direct: Option<&ParagraphFormatting>,
    was: &Attrs,
    now: &Attrs,
) -> Result<Option<ParagraphFormatting>, String> {
    let mut formatting = to_map(direct);
    let originals = |values: &Attrs| match values.get("_originalFormatting") {
        Some(Value::Object(map)) => map.clone(),
        _ => Map::new(),
    };
    let (was_direct, now_direct) = (originals(was), originals(now));
    let mut handled = std::collections::BTreeSet::new();
    for key in was_direct.keys().chain(now_direct.keys()) {
        if was_direct.get(key) == now_direct.get(key) {
            continue;
        }
        handled.insert(key.clone());
        match present(now_direct.get(key)) {
            Some(value) => formatting.insert(key.clone(), value.clone()),
            None => formatting.remove(key),
        };
    }
    let restyled = present(was.get("pStyle")) != present(now.get("pStyle"));
    let renumbered = present(was.get("numPr")) != present(now.get("numPr"));
    let keys: std::collections::BTreeSet<&String> = was.keys().chain(now.keys()).collect();
    for key in keys {
        if !is_property(key) || present(was.get(key)) == present(now.get(key)) {
            continue;
        }
        let name = formatting_key(key);
        if handled.contains(name) {
            continue;
        }
        if restyled && STYLE_CONTROLLED.contains(&key.as_str()) {
            continue;
        }
        if renumbered && INDENTS.contains(&key.as_str()) {
            continue;
        }
        match present(now.get(key)) {
            Some(value) if key == "defaultTextFormatting" => {
                let was_run = present(was.get(key))
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                let now_run = value.as_object().cloned().unwrap_or_default();
                let direct = formatting
                    .get(name)
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                formatting.insert(
                    name.to_owned(),
                    Value::Object(rebase_run(&direct, &was_run, &now_run)),
                );
            }
            Some(value) => {
                formatting.insert(name.to_owned(), value.clone());
            }
            None => match off(name) {
                Some(value) => {
                    formatting.insert(name.to_owned(), value);
                }
                None => {
                    formatting.remove(name);
                }
            },
        }
    }
    if restyled {
        for key in STYLE_CONTROLLED {
            let name = formatting_key(key);
            if !handled.contains(name) && !now_direct.contains_key(name) {
                formatting.remove(name);
            }
        }
    }
    if formatting.is_empty() {
        return Ok(None);
    }
    serde_json::from_value(Value::Object(formatting))
        .map(Some)
        .map_err(|error| format!("paragraph formatting: {error}"))
}
