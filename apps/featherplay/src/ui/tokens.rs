//! The measures and type of the design. Colours are in `look`, what depends on
//! the width of the window in `size`, movement in `motion`. Lyrics have their
//! own type and movement, with the lyrics.

use rune::{El, Family, TextStyle};

use super::{font, look::Look};

pub(crate) mod space {
    /// From the page name to tabs or the first row, and below the tabs.
    pub(crate) const PAGE_GAP: f32 = 14.;
    /// A centred tab already has ten points on either side in a tool row.
    pub(crate) const TOOL_GAP: f32 =
        PAGE_GAP - (super::height::LIST_HEAD - super::height::TAB) * 0.5;
    /// How far a row's ground, and a tab's, reaches past the page's text.
    pub(crate) const ROW_REACH: f32 = 10.;
    pub(crate) const TAB_REACH: f32 = 12.;
    /// A dialog and a menu keep this from the window's edges.
    #[cfg(feature = "probe")]
    pub(crate) const EDGE: f32 = 20.;
}

/// Heights of the parts that are built once.
pub(crate) mod height {
    pub(crate) const PAGE_TITLE: f32 = 34.;
    pub(crate) const SONG: f32 = 56.;
    /// A song on an album: its number stands where the cover would.
    pub(crate) const ALBUM_SONG: f32 = 48.;
    pub(crate) const MENU: f32 = 38.;
    /// A tab, a chip, or a value that opens a list.
    pub(crate) const TAB: f32 = 32.;
    pub(crate) const FIELD: f32 = 30.;
    /// A few answers side by side, a value and the buttons of a setting.
    pub(crate) const ANSWER: f32 = 30.;
    /// The head of a list, which stays at the top.
    pub(crate) const LIST_HEAD: f32 = 52.;
    /// The words under a card.
    pub(crate) const CARD_TEXT: f32 = 52.;
    pub(crate) const SWITCH: (f32, f32) = (42., 24.);
}

/// Fixed widths, and the sides of covers.
pub(crate) mod width {
    pub(crate) const ROW_COVER: f32 = 40.;
    pub(crate) const DIALOG: f32 = 440.;
    #[cfg(feature = "probe")]
    pub(crate) const NOTICE: f32 = 388.;
    /// A tip goes on to a second line from here.
    pub(crate) const TIP: f32 = 380.;
}

pub(crate) mod radius {
    pub(crate) const SURFACE: f32 = 14.;
    /// A row under the pointer, chosen or picked up.
    pub(crate) const ROW: f32 = 10.;
    pub(crate) const FIELD: f32 = 8.;

    /// The cover in the player bar.
    pub(crate) const BAR_COVER: f32 = 6.;

    /// Controls are fully round.
    pub(crate) fn control(height: f32) -> f32 {
        height * 0.5
    }

    /// Goes by the cover's own side, so its corners shrink with it.
    pub(crate) fn cover(side: f32) -> f32 {
        (side * 0.035).max(3.)
    }
}

/// What a text is for. The type follows from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Type {
    PageTitle,
    /// The name of a collection below 1040.
    SmallTitle,
    SongTitle,
    LongSongTitle,
    Section,
    /// The one line of an empty page.
    Empty,
    /// The name at the top of a small panel.
    PanelHead,
    RowTitle,
    /// The song in the player bar, and in a narrow one.
    BarTitle,
    SmallBarTitle,
    /// The name over a group of settings, and that of one.
    SettingGroup,
    SettingTitle,
    Text,
    SecondLine,
    Button,
    Label,
    Time,
    /// A time or number with no words.
    Clock,
}

impl Type {
    pub(crate) fn style(self) -> TextStyle {
        let title = |size: f32, leading: f32, tracking: f32| {
            TextStyle::new(size, 700.)
                .family(Family::Named("Manrope"))
                .lh(leading)
                .tracking(tracking * size)
        };
        match self {
            Self::PageTitle => title(28., height::PAGE_TITLE, -0.02),
            Self::SmallTitle => title(22., 27., -0.02),
            Self::SongTitle => title(26., 31., -0.02),
            Self::LongSongTitle => title(17., 22., -0.01),
            Self::Section => title(18., 24., -0.01),
            Self::Empty => title(20., 26., -0.01),
            Self::PanelHead => title(15., 20., -0.01),
            Self::RowTitle => font(14., 600.).lh(20.),
            Self::BarTitle => title(15., 22., -0.01),
            Self::SmallBarTitle => title(14.5, 22., -0.01),
            Self::SettingGroup => title(16., 22., -0.01),
            Self::SettingTitle => font(15., 600.).lh(21.),
            Self::Text => font(14., 400.).lh(20.),
            Self::SecondLine => font(13., 400.).lh(18.),
            Self::Button => font(13., 600.).lh(18.),
            Self::Label => font(12., 600.).lh(16.),
            Self::Time => font(12., 400.).lh(16.),
            Self::Clock => super::figures::style(Self::Time.style()),
        }
    }
}

/// The ring round what the keyboard is on. Rows and the buttons in the bar
/// have it inside, everything else 2 px clear of it.
pub(crate) fn ring(look: &Look, el: El, inside: bool) -> El {
    el.focus_ring(2., if inside { -2. } else { 2. }, look.ink)
}

/// A cover above the page.
pub(crate) fn lifted(look: &Look, el: El) -> El {
    look.lift().paint(el)
}

/// A small tile beside the edge of a list leaves little room for a shadow.
pub(crate) fn resting(look: &Look, el: El) -> El {
    look.low().paint(el)
}

pub(crate) fn floating(look: &Look, el: El) -> El {
    look.pop().paint(el)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_covers_corners_follow_its_size() {
        for (side, corner) in [(40., 3.), (56., 3.), (136., 4.76), (400., 14.)] {
            assert!((radius::cover(side) - corner).abs() < 0.001, "{side}");
        }
    }
}
