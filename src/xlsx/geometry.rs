use betteroffice_xlsx::GridMeta;

pub const COLUMN_HEADER_HEIGHT: f32 = 22.;
pub const ROW_HEADER_WIDTH: f32 = 44.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Track {
    pub index: u32,
    pub start: f32,
    pub size: f32,
}

pub fn columns(grid: &GridMeta) -> impl Iterator<Item = Track> + '_ {
    tracks(grid.start_col, grid.col_indices.as_deref(), &grid.col_offsets, &grid.col_sizes)
}

pub fn rows(grid: &GridMeta) -> impl Iterator<Item = Track> + '_ {
    tracks(grid.start_row, grid.row_indices.as_deref(), &grid.row_offsets, &grid.row_sizes)
}

fn tracks<'a>(start: u32, indices: Option<&'a [u32]>, offsets: &'a [f32], sizes: &'a [f32]) -> impl Iterator<Item = Track> + 'a {
    let count = offsets.len().saturating_sub(1).min(if sizes.is_empty() { usize::MAX } else { sizes.len() });
    (0..count).map(move |i| {
        let size = sizes.get(i).copied().unwrap_or_else(|| offsets[i + 1] - offsets[i]);
        Track { index: indices.map_or(start + i as u32, |v| v[i]), start: offsets[i + 1] - size, size }
    })
}

pub fn track_at(mut tracks: impl Iterator<Item = Track>, at: f32) -> Option<Track> {
    tracks.find(|t| at >= t.start && at < t.start + t.size)
}

pub fn column_name(mut col: u32) -> String {
    let mut name = Vec::new();
    loop {
        name.push(b'A' + (col % 26) as u8);
        if col < 26 {
            break;
        }
        col = col / 26 - 1;
    }
    name.reverse();
    String::from_utf8(name).unwrap_or_default()
}

pub fn cell_name(row: u32, col: u32) -> String {
    format!("{}{}", column_name(col), row + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_columns_like_excel() {
        assert_eq!(column_name(0), "A");
        assert_eq!(column_name(25), "Z");
        assert_eq!(column_name(26), "AA");
        assert_eq!(column_name(701), "ZZ");
        assert_eq!(column_name(702), "AAA");
        assert_eq!(cell_name(6, 5), "F7");
    }
}
