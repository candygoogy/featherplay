//! The two ends of the same view. All distances are in the window's own points.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Layout {
    pub width: f32,
    pub deck: f32,
    pub words: f32,
    pub cover: f32,
    pub art: [f32; 2],
    pub beside: [f32; 2],
    /// Bottom of a full two-line title above the artist.
    pub title: f32,
    pub ratings: f32,
    pub inset: [f32; 2],
    pub buttons: f32,
    pub steps: [f32; 2],
    pub edge: f32,
    pub volume: f32,
    pub fraction: f32,
}

impl Default for Layout {
    fn default() -> Self {
        Self::new(0.)
    }
}

impl Layout {
    pub fn new(fraction: f32) -> Self {
        let between = |small: f32, large: f32| small + (large - small) * fraction;
        Self {
            width: between(340., 384.),
            deck: between(170., super::DECK),
            words: between(162., 200.),
            cover: between(64., super::COVER),
            art: [between(14., 18.), between(24., 14.)],
            // Let the ratings drop below the second line before it widens.
            beside: [between(90., 156.), 164. + 46. * fraction.powi(2)],
            title: between(66., 81.),
            ratings: 93. - 37. * (1. - fraction).powi(4),
            inset: [between(6., 8.), between(2., 8.)],
            buttons: between(139., 172.),
            steps: [between(50., 52.), between(92., 96.)],
            edge: between(8., 10.),
            volume: between(150., 178.),
            fraction,
        }
    }

    pub fn size(self, words: bool) -> (f32, f32) {
        (self.width, self.deck + if words { self.words } else { 0. })
    }
}

#[cfg(test)]
mod tests {
    use super::Layout;

    #[test]
    fn the_end_of_a_full_second_line_clears_the_heart_throughout_a_resize() {
        for step in 0..=100 {
            let at = Layout::new(step as f32 / 100.);
            let [left, wide] = at.beside;
            // Each rating takes 36 points. Allow the 18-point sign and a gap.
            let heart = at.width - at.edge - 54.;
            assert!(
                heart - (left + wide) >= 12. || at.ratings - at.title >= 12.,
                "{step}%"
            );
        }
    }
}
