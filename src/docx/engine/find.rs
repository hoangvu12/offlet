use docx_edit::{Loc, StoryRange};

use super::{Change, Engine, Layout, edit_ctx};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Query {
    pub text: String,
    pub match_case: bool,
    pub whole_word: bool,
}

fn fold(unit: u16) -> u16 {
    let lower = char::from_u32(u32::from(unit)).and_then(|c| {
        let mut lower = c.to_lowercase();
        let first = lower.next()?;
        (lower.next().is_none()).then(|| u16::try_from(u32::from(first)).ok()).flatten()
    });
    lower.unwrap_or(unit)
}

fn is_word(unit: Option<&u16>) -> bool {
    unit.and_then(|unit| char::from_u32(u32::from(*unit))).is_some_and(|c| c.is_alphanumeric() || c == '_')
}

impl Query {
    fn units(&self) -> Vec<u16> {
        self.text.encode_utf16().map(|unit| if self.match_case { unit } else { fold(unit) }).collect()
    }

    fn matches_in(&self, text: &[u16]) -> Vec<(usize, usize)> {
        let wanted = self.units();
        if wanted.is_empty() || wanted.len() > text.len() {
            return Vec::new();
        }
        let text: Vec<u16> = if self.match_case { text.to_vec() } else { text.iter().copied().map(fold).collect() };
        let mut found = Vec::new();
        let mut at = 0;
        while at + wanted.len() <= text.len() {
            let end = at + wanted.len();
            let whole = !self.whole_word || !is_word(at.checked_sub(1).and_then(|before| text.get(before))) && !is_word(text.get(end));
            if text[at..end] == wanted[..] && whole {
                found.push((at, end));
                at = end;
            } else {
                at += 1;
            }
        }
        found
    }
}

impl Layout {
    pub fn find(&self, query: &Query) -> Vec<(Loc, Loc)> {
        self.outline
            .0
            .iter()
            .flat_map(|paragraph| {
                query.matches_in(&paragraph.text).into_iter().map(|(start, end)| (paragraph.loc(start as u64), paragraph.loc(end as u64)))
            })
            .collect()
    }
}

impl Engine {
    pub fn replace(&mut self, query: &Query, targets: Vec<(Loc, Loc)>, with: &str) -> Result<(), String> {
        self.flush()?;
        let current = self.layout.find(query);
        let mut targets: Vec<_> = targets.into_iter().filter(|target| current.contains(target)).collect();
        targets.sort_by(|a, b| self.layout.order(&a.0, &b.0));
        let Some(first) = targets.first().cloned() else { return Ok(()) };
        self.history.add_undo_barrier();
        let doc = self.engine.doc();
        let ctx = edit_ctx();
        for (from, to) in targets.iter().rev() {
            let range = StoryRange::new(from.story.clone(), self.locate(from)?.index, self.locate(to)?.index);
            doc.replace_range(&ctx, range, with).map_err(|e| e.to_string())?;
        }
        self.change = Some(Change::Edited);
        self.relayout()?;
        let after = Loc { offset: first.0.offset + with.encode_utf16().count() as u32, ..first.0 };
        let remaining = self.layout.find(query);
        let next = remaining.iter().find(|(from, _)| self.layout.order(from, &after).is_ge()).or(remaining.first());
        self.selection = Some(next.cloned().unwrap_or((after.clone(), after)));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::Engine;
    use super::Query;

    fn texts(engine: &Engine) -> Vec<String> {
        engine.layout().outline.0.iter().map(|paragraph| String::from_utf16_lossy(&paragraph.text)).collect()
    }

    fn query(text: &str, match_case: bool, whole_word: bool) -> Query {
        Query { text: text.to_owned(), match_case, whole_word }
    }

    #[test]
    fn find_honours_case_and_whole_words_and_replace_all_is_one_undo_step() {
        let body = r#"<w:p><w:r><w:t>Cat cat concat CAT</w:t></w:r></w:p><w:p><w:r><w:t>the cat_x sat on a cat</w:t></w:r></w:p>"#;
        let mut engine = Engine::open(&crate::docx::sample::docx(body)).unwrap();
        let count = |engine: &Engine, query: &Query| engine.layout().find(query).len();

        assert_eq!(count(&engine, &query("cat", false, false)), 6);
        assert_eq!(count(&engine, &query("cat", true, false)), 4);
        assert_eq!(count(&engine, &query("cat", false, true)), 4);
        assert_eq!(count(&engine, &query("Cat", true, true)), 1);

        let whole = query("cat", false, true);
        let targets = engine.layout().find(&whole);
        engine.replace(&whole, targets, "dog").unwrap();
        assert_eq!(texts(&engine), ["dog dog concat dog", "the cat_x sat on a dog"]);
        let (anchor, head) = engine.selection().unwrap();
        assert_eq!((anchor.offset, head.offset), (3, 3), "the caret sits after the first replacement");

        assert!(engine.undo(false).unwrap());
        assert_eq!(texts(&engine), ["Cat cat concat CAT", "the cat_x sat on a cat"]);
        assert_eq!(engine.depth(), 0);
    }

    #[test]
    fn replacing_skips_a_match_whose_text_changed() {
        let body = r#"<w:p><w:r><w:t>one two one</w:t></w:r></w:p>"#;
        let mut engine = Engine::open(&crate::docx::sample::docx(body)).unwrap();
        let one = query("one", true, false);
        let stale = engine.layout().find(&one);
        let after_first = stale[0].1.clone();
        engine.insert(&after_first, "x").unwrap();

        engine.replace(&one, stale, "1").unwrap();
        assert_eq!(texts(&engine), ["1x two one"]);
        let (anchor, head) = engine.selection().unwrap();
        assert_eq!((anchor.offset, head.offset), (7, 10), "the next match is selected");
    }
}
