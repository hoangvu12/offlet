pub const PAD: f32 = 16.;
pub const GAP: f32 = 12.;
pub const MIN_ZOOM: f32 = 0.25;
pub const MAX_ZOOM: f32 = 4.;
const PX_PER_PT: f32 = 96. / 72.;
const STEPS: [f32; 16] = [0.25, 0.33, 0.5, 0.67, 0.75, 0.8, 0.9, 1., 1.1, 1.25, 1.5, 1.75, 2., 2.5, 3., 4.];

pub struct Layout {
    sizes: Vec<(f32, f32)>,
    above: Vec<f32>,
    widest: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

pub fn step(zoom: f32, up: bool) -> f32 {
    let next = if up { STEPS.iter().find(|s| **s > zoom + 0.001) } else { STEPS.iter().rev().find(|s| **s < zoom - 0.001) };
    next.copied().unwrap_or(zoom)
}

impl Layout {
    pub fn new(sizes: Vec<(f32, f32)>) -> Self {
        let mut above = Vec::with_capacity(sizes.len());
        let mut total = 0.;
        for (_, h) in &sizes {
            above.push(total);
            total += h;
        }
        above.push(total);
        let widest = sizes.iter().map(|s| s.0).fold(1., f32::max);
        Self { sizes, above, widest }
    }

    pub fn len(&self) -> usize {
        self.sizes.len()
    }

    pub fn size(&self, page: usize) -> (f32, f32) {
        self.sizes[page]
    }

    pub fn content(&self, zoom: f32) -> (f32, f32) {
        let k = zoom * PX_PER_PT;
        let gaps = GAP * (self.len().saturating_sub(1)) as f32;
        (self.widest * k + 2. * PAD, self.above[self.len()] * k + gaps + 2. * PAD)
    }

    pub fn frame(&self, page: usize, zoom: f32, view_width: f32) -> Frame {
        let k = zoom * PX_PER_PT;
        let (w, h) = self.sizes[page];
        let span = self.content(zoom).0.max(view_width);
        Frame { x: (span - w * k) / 2., y: PAD + self.above[page] * k + GAP * page as f32, w: w * k, h: h * k }
    }

    pub fn page_at(&self, y: f32, zoom: f32) -> usize {
        let k = zoom * PX_PER_PT;
        let below = |page: usize| PAD + self.above[page + 1] * k + GAP * page as f32 + GAP / 2.;
        let (mut lo, mut hi) = (0, self.len() - 1);
        while lo < hi {
            let mid = (lo + hi) / 2;
            if below(mid) <= y { lo = mid + 1 } else { hi = mid }
        }
        lo
    }

    pub fn fit_width(&self, view_width: f32) -> f32 {
        ((view_width - 2. * PAD - 1.) / (self.widest * PX_PER_PT)).clamp(MIN_ZOOM, MAX_ZOOM)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_point_of_a_page_belongs_to_that_page() {
        let layout = Layout::new(vec![(612., 792.), (792., 612.), (300., 400.)]);
        for zoom in [0.5, 1., 2.3] {
            for page in 0..3 {
                let f = layout.frame(page, zoom, 800.);
                assert_eq!(layout.page_at(f.y, zoom), page);
                assert_eq!(layout.page_at(f.y + f.h - 0.01, zoom), page);
            }
        }
    }

    #[test]
    fn pages_are_centred_and_stacked_with_a_gap() {
        let layout = Layout::new(vec![(600., 300.), (300., 300.)]);
        let (a, b) = (layout.frame(0, 0.75, 2000.), layout.frame(1, 0.75, 2000.));
        assert_eq!((a.x + a.w / 2., b.x + b.w / 2.), (1000., 1000.));
        assert_eq!(b.y - (a.y + a.h), GAP);
        assert_eq!(layout.content(0.75).1, b.y + b.h + PAD);
    }

    #[test]
    fn zoom_steps_through_presets_and_stops_at_the_ends() {
        assert_eq!(step(1., true), 1.1);
        assert_eq!(step(1.03, false), 1.);
        assert_eq!(step(MAX_ZOOM, true), MAX_ZOOM);
        assert_eq!(step(MIN_ZOOM, false), MIN_ZOOM);
    }
}
