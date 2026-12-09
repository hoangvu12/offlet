use std::path::Path;

use sha2::{Digest, Sha256};

use crate::app::Problem;

pub struct Source {
    pub text: String,
    pub read_only: bool,
    encoding: Encoding,
    endings: Vec<&'static str>,
    digest: [u8; 32],
}

#[derive(Clone, Copy, PartialEq)]
enum Encoding {
    Utf8 { bom: bool },
    Utf16Le,
    Utf16Be,
}

const UTF8_BOM: &[u8] = b"\xEF\xBB\xBF";

pub fn read(bytes: &[u8], _name: &str) -> Result<Source, Problem> {
    let (encoding, decoded) = if let Some(rest) = bytes.strip_prefix(UTF8_BOM) {
        (Encoding::Utf8 { bom: true }, decode_utf8(rest))
    } else if let Some(rest) = bytes.strip_prefix(b"\xFF\xFE") {
        (Encoding::Utf16Le, decode_utf16(rest, u16::from_le_bytes))
    } else if let Some(rest) = bytes.strip_prefix(b"\xFE\xFF") {
        (Encoding::Utf16Be, decode_utf16(rest, u16::from_be_bytes))
    } else {
        (Encoding::Utf8 { bom: false }, decode_utf8(bytes))
    };
    let (raw, read_only) = match decoded {
        Ok(text) => (text, false),
        Err(lossy) => (lossy, true),
    };
    let (text, endings) = split_endings(&raw);
    Ok(Source { text, read_only, encoding, endings, digest: Sha256::digest(bytes).into() })
}

fn decode_utf8(bytes: &[u8]) -> Result<String, String> {
    String::from_utf8(bytes.to_vec()).map_err(|_| String::from_utf8_lossy(bytes).into_owned())
}

fn decode_utf16(bytes: &[u8], unit: fn([u8; 2]) -> u16) -> Result<String, String> {
    let (pairs, odd_byte) = bytes.as_chunks::<2>();
    let units: Vec<u16> = pairs.iter().copied().map(unit).collect();
    match String::from_utf16(&units) {
        Ok(text) if odd_byte.is_empty() => Ok(text),
        _ => Err(String::from_utf16_lossy(&units)),
    }
}

fn split_endings(raw: &str) -> (String, Vec<&'static str>) {
    let mut text = String::with_capacity(raw.len());
    let mut endings = Vec::new();
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        let ending = match ch {
            '\r' if chars.next_if_eq(&'\n').is_some() => "\r\n",
            '\r' => "\r",
            '\n' => "\n",
            _ => {
                text.push(ch);
                continue;
            }
        };
        text.push('\n');
        endings.push(ending);
    }
    (text, endings)
}

#[cfg_attr(not(test), expect(dead_code, reason = "saving Markdown is wired up in M8"))]
pub fn encode(text: &str, like: &Source) -> Vec<u8> {
    let old: Vec<&str> = like.text.split('\n').collect();
    let new: Vec<&str> = text.split('\n').collect();
    let prefix = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let suffix = old.iter().rev().zip(new.iter().rev()).take(old.len().min(new.len()) - prefix).take_while(|(a, b)| a == b).count();
    let fallback = majority(&like.endings);

    let mut restored = String::with_capacity(text.len() + new.len());
    for (line, piece) in new.iter().enumerate() {
        restored.push_str(piece);
        if line + 1 == new.len() {
            break;
        }
        let original = if line < prefix {
            like.endings.get(line)
        } else if line >= new.len() - suffix {
            like.endings.get(line + old.len() - new.len())
        } else {
            None
        };
        restored.push_str(original.copied().unwrap_or(fallback));
    }

    match like.encoding {
        Encoding::Utf8 { bom } => [if bom { UTF8_BOM } else { b"" }, restored.as_bytes()].concat(),
        Encoding::Utf16Le => [0xFEFF].into_iter().chain(restored.encode_utf16()).flat_map(u16::to_le_bytes).collect(),
        Encoding::Utf16Be => [0xFEFF].into_iter().chain(restored.encode_utf16()).flat_map(u16::to_be_bytes).collect(),
    }
}

fn majority(endings: &[&'static str]) -> &'static str {
    ["\r", "\r\n", "\n"].into_iter().max_by_key(|ending| endings.iter().filter(|e| *e == ending).count()).unwrap_or("\n")
}

#[cfg_attr(not(test), expect(dead_code, reason = "saving Markdown is wired up in M8"))]
pub fn changed_on_disk(path: &Path, source: &Source) -> bool {
    std::fs::read(path).map_or(true, |bytes| <[u8; 32]>::from(Sha256::digest(bytes)) != source.digest)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINES: [&str; 6] = ["# Tiêu đề", "", "Some **bold** text 🎉", "- item", "    code", "> quote"];
    const PATTERNS: [&[&str]; 5] = [&["\n"], &["\r\n"], &["\r"], &["\r\n", "\n"], &["\n", "\n", "\r\n", "\r"]];

    fn encoded(text: &str, encoding: Encoding) -> Vec<u8> {
        match encoding {
            Encoding::Utf8 { bom: false } => text.as_bytes().to_vec(),
            Encoding::Utf8 { bom: true } => [UTF8_BOM, text.as_bytes()].concat(),
            Encoding::Utf16Le => "\u{FEFF}".encode_utf16().chain(text.encode_utf16()).flat_map(u16::to_le_bytes).collect(),
            Encoding::Utf16Be => "\u{FEFF}".encode_utf16().chain(text.encode_utf16()).flat_map(u16::to_be_bytes).collect(),
        }
    }

    fn join(lines: &[&str], endings: &[&str], final_newline: bool) -> String {
        let mut text = String::new();
        for (i, line) in lines.iter().enumerate() {
            text.push_str(line);
            if i + 1 < lines.len() || final_newline {
                text.push_str(endings[i % endings.len()]);
            }
        }
        text
    }

    fn open(bytes: &[u8]) -> Source {
        read(bytes, "test.md").unwrap()
    }

    #[test]
    fn unedited_text_encodes_to_the_original_bytes() {
        for encoding in [Encoding::Utf8 { bom: false }, Encoding::Utf8 { bom: true }, Encoding::Utf16Le, Encoding::Utf16Be] {
            for endings in PATTERNS {
                for final_newline in [false, true] {
                    for count in 0..=LINES.len() {
                        let original = join(&LINES[..count], endings, final_newline);
                        let bytes = encoded(&original, encoding);
                        let source = open(&bytes);
                        assert!(!source.read_only);
                        assert_eq!(source.text, join(&LINES[..count], &["\n"], final_newline));
                        assert_eq!(encode(&source.text, &source), bytes, "{original:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn an_edited_line_keeps_every_other_line_ending() {
        let source = open(b"a\r\nb\nc\r\nd\ne\r\n");
        assert_eq!(encode("a\nb\nC!\nd\ne\n", &source), b"a\r\nb\nC!\r\nd\ne\r\n");
    }

    #[test]
    fn inserted_lines_take_the_majority_ending() {
        let source = open(b"a\r\nb\r\nc\nd\r\n");
        assert_eq!(encode("a\nb\nnew\nnewer\nc\nd\n", &source), b"a\r\nb\r\nnew\r\nnewer\r\nc\nd\r\n");
    }

    #[test]
    fn removed_lines_leave_the_rest_unchanged() {
        let source = open(b"a\nb\r\nc\rd\r\n");
        assert_eq!(encode("a\nd\n", &source), b"a\nd\r\n");
        assert_eq!(encode("a\nb\nc\n", &source), b"a\nb\r\nc\r");
    }

    #[test]
    fn edits_keep_the_bom_and_utf16() {
        let source = open(&encoded("x\r\ny\r\n", Encoding::Utf16Be));
        assert_eq!(encode("x\nz\nw\n", &source), encoded("x\r\nz\r\nw\r\n", Encoding::Utf16Be));
        let source = open(&encoded("x\ny", Encoding::Utf8 { bom: true }));
        assert_eq!(encode("é\ny", &source), encoded("é\ny", Encoding::Utf8 { bom: true }));
    }

    #[test]
    fn invalid_text_opens_read_only() {
        let latin1 = open(b"caf\xE9\r\nbar");
        assert!(latin1.read_only);
        assert_eq!(latin1.text, "caf\u{FFFD}\nbar");

        let odd_utf16 = open(b"\xFF\xFEa\x00b");
        assert!(odd_utf16.read_only);

        let lone_surrogate = open(b"\xFF\xFEa\x00\x00\xD8");
        assert!(lone_surrogate.read_only);
    }

    #[test]
    fn changed_on_disk_notices_any_other_write() {
        let dir = std::env::temp_dir().join(format!("offlet-doc-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("note.md");
        std::fs::write(&path, b"# Hi\r\n").unwrap();
        let source = open(&std::fs::read(&path).unwrap());

        assert!(!changed_on_disk(&path, &source));
        std::fs::write(&path, b"# Hi\n").unwrap();
        assert!(changed_on_disk(&path, &source));
        std::fs::remove_file(&path).unwrap();
        assert!(changed_on_disk(&path, &source));
        std::fs::remove_dir(&dir).unwrap();
    }
}
