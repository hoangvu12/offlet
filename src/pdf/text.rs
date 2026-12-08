#[derive(Clone, Debug, PartialEq)]
pub struct Glyph {
    pub text: String,
    pub bounds: [f32; 4],
    pub origin: (f32, f32),
    pub end: (f32, f32),
    pub em: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageText {
    pub chars: Vec<char>,
    pub boxes: Vec<[f32; 4]>,
}

fn fold(c: char) -> char {
    if c.is_whitespace() { ' ' } else { c.to_lowercase().next().unwrap_or(c) }
}

impl PageText {
    pub fn from_glyphs(glyphs: Vec<Glyph>) -> Self {
        let mut page = Self::default();
        let mut previous: Option<&Glyph> = None;
        for glyph in &glyphs {
            if let Some(prev) = previous {
                let (dx, dy) = (prev.end.0 - prev.origin.0, prev.end.1 - prev.origin.1);
                let length = (dx * dx + dy * dy).sqrt().max(f32::EPSILON);
                let (ux, uy) = (dx / length, dy / length);
                let (ox, oy) = (glyph.origin.0 - prev.origin.0, glyph.origin.1 - prev.origin.1);
                let across = (ux * oy - uy * ox).abs();
                let em = prev.em.min(glyph.em).max(f32::EPSILON);
                let gap = ux * (glyph.origin.0 - prev.end.0) + uy * (glyph.origin.1 - prev.end.1);
                let spaced = page.chars.last().is_some_and(|c| c.is_whitespace()) || glyph.text.starts_with(char::is_whitespace);
                if across > em * 0.5 {
                    page.push_break('\n', prev.bounds);
                } else if (gap > em * 0.15 || gap < -em) && !spaced {
                    let [x, y, _, h] = prev.bounds;
                    let right = x + prev.bounds[2];
                    page.push_break(' ', [right, y, (glyph.bounds[0] - right).max(0.), h]);
                }
            }
            for c in glyph.text.chars() {
                page.chars.push(c);
                page.boxes.push(glyph.bounds);
            }
            previous = Some(glyph);
        }
        page
    }

    fn push_break(&mut self, c: char, at: [f32; 4]) {
        match self.chars.last_mut() {
            Some(last) if last.is_whitespace() => *last = c,
            _ => {
                self.chars.push(c);
                self.boxes.push(at);
            }
        }
    }

    pub fn find(&self, query: &str) -> Vec<(usize, usize)> {
        let needle: Vec<char> = query.split_whitespace().collect::<Vec<_>>().join(" ").chars().map(fold).collect();
        if needle.is_empty() || needle.len() > self.chars.len() {
            return Vec::new();
        }
        let haystack: Vec<char> = self.chars.iter().copied().map(fold).collect();
        let mut found = Vec::new();
        let mut at = 0;
        while at + needle.len() <= haystack.len() {
            if haystack[at..at + needle.len()] == needle[..] {
                found.push((at, at + needle.len()));
                at += needle.len();
            } else {
                at += 1;
            }
        }
        found
    }

    pub fn caret_at(&self, x: f32, y: f32) -> Option<usize> {
        let distance = |b: &[f32; 4]| {
            let dx = (b[0] - x).max(x - (b[0] + b[2])).max(0.);
            let dy = (b[1] - y).max(y - (b[1] + b[3])).max(0.);
            dy * 4. + dx
        };
        let (index, b) = self
            .boxes
            .iter()
            .enumerate()
            .filter(|(i, _)| !self.chars[*i].is_whitespace())
            .min_by(|a, b| distance(a.1).total_cmp(&distance(b.1)))?;
        Some(if x > b[0] + b[2] / 2. { index + 1 } else { index })
    }

    pub fn slice(&self, start: usize, end: usize) -> String {
        self.chars[start.min(self.chars.len())..end.min(self.chars.len())].iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str, x: f32, y: f32) -> Vec<Glyph> {
        text.chars()
            .enumerate()
            .map(|(i, c)| {
                let left = x + i as f32 * 10.;
                Glyph { text: c.to_string(), bounds: [left, y - 8., 10., 12.], origin: (left, y), end: (left + 10., y), em: 12. }
            })
            .collect()
    }

    #[test]
    fn words_and_lines_come_out_as_read() {
        let mut glyphs = line("Hà", 0., 20.);
        glyphs.extend(line("Nội", 25., 20.));
        glyphs.extend(line("phở", 0., 40.));
        assert_eq!(PageText::from_glyphs(glyphs).chars.iter().collect::<String>(), "Hà Nội\nphở");
    }

    #[test]
    fn search_ignores_case_and_matches_across_a_line_break() {
        let mut glyphs = line("Thủ đô", 0., 20.);
        glyphs.extend(line("HÀ NỘI", 0., 40.));
        let page = PageText::from_glyphs(glyphs);
        assert_eq!(page.find("đô  hà nội"), vec![(4, 13)]);
        assert_eq!(page.slice(7, 13), "HÀ NỘI");
        assert!(page.find("hanoi").is_empty());
    }

    #[test]
    fn caret_lands_before_or_after_the_nearest_character() {
        let page = PageText::from_glyphs(line("abc", 0., 20.));
        assert_eq!(page.caret_at(12., 15.), Some(1));
        assert_eq!(page.caret_at(18., 15.), Some(2));
        assert_eq!(page.caret_at(500., 15.), Some(3));
    }
}
