//! Palette and accent selection. A colour theme has its own appearance,
//! independent of the desktop's resolved dark mode.

mod custom;
mod palette;

#[cfg(any(test, feature = "probe"))]
pub(crate) use custom::use_text;
pub use custom::{ThemeFile, clip, open_folder, read_themes, theme_files, use_themes};

use featherplay_store::{Accent, ColourTheme, Settings};
use rune::Color;

#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub bg: Color,
    pub panel: Color,
    pub raised: Color,
    pub text: Color,
    pub dim: Color,
    pub accent: Color,
    pub playback: Color,
    pub on_accent: Color,
    pub border: Color,
    pub active: Color,
    pub danger: Color,
    pub ok: Color,
    pub hover: Color,
    pub solid: Color,
    pub on_solid: Color,
    pub(crate) high_contrast: bool,
    pub(crate) dark: bool,
    pub(crate) hover_held: bool,
    pub(crate) themed: bool,
    /// One of the six colour palettes, including a file that only renames it.
    pub(crate) named: bool,
    /// The colours are the system's, from its own high contrast.
    pub(crate) system: bool,
    theme_accent: bool,
    tooltips: bool,
    own: palette::Own,
}

impl Theme {
    pub fn new(settings: &Settings, dark: bool) -> Self {
        let choice = settings.colour_theme;
        let selected = match choice {
            ColourTheme::Custom => settings.custom_theme.as_deref().and_then(custom::find),
            other => palette::built_in(other),
        };
        let high = choice.high_contrast();
        let theme_accent = high || (selected.is_some() && settings.theme_accent);
        let p = selected.unwrap_or_else(|| palette::default(dark));
        let ink = Color::srgb(p.ink);
        let bg = Color::srgb(p.bg);
        let panel = Color::srgb(p.panel);
        let raised = Color::srgb(p.raised);
        let strength = if high { 2. } else { 1. };
        // The opaque selection surface is mixed in linear light. Interaction
        // overlays are composited by Rune in sRGB over the actual surface.
        let selection = if p.dark { 0.024 } else { 0.065 };
        let accent = if theme_accent {
            Color::srgb(p.accent)
        } else {
            preset(settings, p.dark)
        };
        Self {
            bg,
            panel,
            raised,
            text: Color::srgb(p.text),
            dim: Color::srgb(if selected.is_some() {
                p.dim
            } else if dark {
                0xb8b8b6
            } else {
                0x575755
            }),
            accent,
            playback: accent,
            on_accent: Color::srgb(p.on_solid),
            border: ink.alpha(if high {
                0.65
            } else if p.dark {
                0.05
            } else {
                0.16
            }),
            active: panel.mix(ink, selection * 1.6 * strength),
            danger: readable(Color::srgb(p.danger), p.dark, &[bg, panel, raised]),
            ok: readable(Color::srgb(p.ok), p.dark, &[bg, panel, raised]),
            hover: ink.alpha(if p.dark { 0.09 } else { 0.071 } * strength),
            solid: Color::srgb(p.solid),
            on_solid: Color::srgb(p.on_solid),
            high_contrast: high,
            dark: p.dark,
            hover_held: false,
            themed: selected.is_some(),
            named: p.named,
            system: false,
            theme_accent,
            tooltips: settings.tooltips,
            own: if p.named { p.own } else { seen_with(bg, p.own) },
        }
        .with_accent(accent)
    }

    /// The main window's wheel gesture cannot suppress hover in another window.
    pub(crate) fn for_overlay(self) -> Self {
        Self {
            hover_held: false,
            ..self
        }
    }

    pub(crate) fn overlay(&self, dark: f32, light: f32) -> Color {
        let alpha = if self.dark { dark } else { light };
        self.hover.alpha(if self.high_contrast {
            2. * alpha
        } else {
            alpha
        })
    }

    /// What the theme's file sets, unless the system's own colours show.
    fn own(&self, colour: Option<u32>) -> Option<Color> {
        colour.filter(|_| !self.system).map(Color::srgb)
    }

    pub(crate) fn menu(&self) -> Option<Color> {
        self.own(self.own.menu)
    }

    pub(crate) fn toast(&self) -> Option<Color> {
        self.own(self.own.toast)
    }

    pub(crate) fn field(&self) -> Option<Color> {
        self.own(self.own.field)
    }

    pub(crate) fn no_cover(&self) -> Option<Color> {
        self.own(self.own.cover)
    }

    pub(super) fn text3(&self) -> Option<Color> {
        self.own(self.own.text3)
    }

    pub(crate) fn sidebar(&self) -> Color {
        if let Some(own) = self.own(self.own.sidebar) {
            own
        } else if self.themed {
            // The bar, unless no ink could be read there and on the ground.
            if reads(self.bg, self.panel) {
                self.panel
            } else {
                self.bg
            }
        } else if self.dark {
            Color::srgb(0x0a0a0b)
        } else {
            Color::srgb(0xf1f1ef)
        }
    }

    pub(crate) fn selected(&self) -> Color {
        self.overlay(0.129, 0.102)
    }

    pub(crate) fn pressed(&self) -> Color {
        self.overlay(0.2, 0.169)
    }

    pub(super) fn tonal_states(&self) -> (Color, Color) {
        (self.overlay(0.18, 0.149), self.overlay(0.271, 0.22))
    }

    /// Themed solids mix 12% or 22% of the ground into the button.
    pub(crate) fn solid_states(&self) -> (Color, Color) {
        if self.themed || self.high_contrast {
            (self.bg.alpha(0.12), self.bg.alpha(0.22))
        } else if self.dark {
            (Color::srgb(0xE0E0E0), Color::srgb(0xC8C8C8))
        } else {
            (Color::srgb(0x2E2E2E), Color::srgb(0x474747))
        }
    }

    /// Button hints are optional. Keep labels and clipped text available.
    pub(crate) fn tooltip<'a>(&self, label: &'a str) -> &'a str {
        if self.tooltips { label } else { "" }
    }

    /// The artwork worker supplies a dominant sRGB colour. Late artwork
    /// must never override a fixed swatch or a high-contrast palette.
    pub fn with_cover(self, settings: &Settings, color: Color) -> Self {
        if self.theme_accent || settings.accent != Accent::Cover {
            return self;
        }
        let [_, a, b, _] = color.to_oklab();
        let c = a.hypot(b);
        let neutral = if self.themed { 0.02 } else { 0.03 };
        if c < neutral {
            return self.with_accent(Color::srgb(if self.dark { 0xE6E6E6 } else { 0x3A3A3A }));
        }
        if self.themed {
            return self.with_accent(capped(color));
        }

        // Only playback takes the sleeve's hue. The same words can stand
        // next to a song row and must keep the same ink as its byline.
        let warm = super::light::title_warmth(a, b);
        let light = if self.dark {
            0.70 + 0.094 * warm
        } else {
            0.50 - 0.02 * warm
        };
        let (sin, cos) = (-6. * warm).to_radians().sin_cos();
        let k = (1.1 * c).clamp(0.035, 0.13) * (1. - 0.05 * warm) / c;
        let accent =
            Color::from_oklab_mapped([light, (a * cos - b * sin) * k, (b * cos + a * sin) * k, 1.]);
        // Bound the lightest dark bar and darkest light bar after their
        // black and white overlays, including marks on the seek rail.
        let bar = Color::srgb(if self.dark { 0x303030 } else { 0xe4e4e4 });
        self.with_accent(readable(accent, self.dark, &[bar]))
    }

    fn with_accent(mut self, color: Color) -> Self {
        // In the colour themes the menu (dark) or frame (light) is the
        // furthest step from the page. A file can put these in any order.
        let limit = match (self.named, self.dark) {
            (true, true) => self.menu().unwrap_or(self.raised),
            (true, false) => self.sidebar(),
            _ => self.raised,
        };
        let surfaces = [self.bg, self.panel, limit, self.on_accent];
        self.accent = readable(color, self.dark, &surfaces);
        self.playback = self.accent;
        if contrast(self.on_accent, self.accent) < 4.5 {
            self.on_accent =
                if contrast(Color::WHITE, self.accent) > contrast(Color::BLACK, self.accent) {
                    Color::WHITE
                } else {
                    Color::BLACK
                };
        }
        self
    }
}

/// The ink that stands out most from a ground.
pub(super) fn end(ground: Color) -> Color {
    if contrast(Color::WHITE, ground) >= contrast(Color::BLACK, ground) {
        Color::WHITE
    } else {
        Color::BLACK
    }
}

/// Whether an ink that can be read on the ground can be read on this too.
fn reads(ground: Color, surface: Color) -> bool {
    contrast(end(ground), surface) >= 4.5
}

/// Surfaces on which no ink can be read that also reads on the ground are not
/// used.
fn seen_with(ground: Color, own: palette::Own) -> palette::Own {
    let clear = |surface: Option<u32>| surface.filter(|&s| reads(ground, Color::srgb(s)));
    palette::Own {
        sidebar: clear(own.sidebar),
        menu: clear(own.menu),
        toast: clear(own.toast),
        field: clear(own.field),
        ..own
    }
}

fn preset(settings: &Settings, dark: bool) -> Color {
    let (night, day) = match settings.accent {
        Accent::Cover | Accent::Red => (0xFF3B55, 0xCC1036),
        Accent::Rose => (0xFF6B9A, 0xC2185B),
        Accent::Amber => (0xFFB020, 0x9A5B00),
        Accent::Teal => (0x2DD4BF, 0x0F766E),
        Accent::Violet => (0xB69CFF, 0x6D4AE0),
        Accent::Custom => return capped(Color::srgb(settings.custom_accent.0)),
    };
    Color::srgb(if dark { night } else { day })
}

pub(crate) fn contrast(a: Color, b: Color) -> f32 {
    let (a, b) = (a.luminance(), b.luminance());
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// Keep custom and cover colours within the player's 0.20 OKLCH chroma limit.
fn capped(color: Color) -> Color {
    let [l, a, b, alpha] = color.to_oklab();
    let chroma = a.hypot(b);
    if chroma <= 0.2 {
        return color;
    }
    let factor = 0.2 / chroma;
    Color::from_oklab_mapped([l, a * factor, b * factor, alpha])
}

/// Preserve the original swatch if possible. Otherwise find the closest
/// readable lightness along its hue, mapping back into the sRGB gamut.
fn readable(color: Color, dark: bool, surfaces: &[Color]) -> Color {
    readable_at(4.5, color, dark, surfaces)
}

pub(super) fn readable_at(floor: f32, color: Color, dark: bool, surfaces: &[Color]) -> Color {
    let passes = |c| surfaces.iter().all(|&bg| contrast(c, bg) >= floor);
    if passes(color) {
        return color;
    }
    let [mut near, a, b, alpha] = color.to_oklab();
    let mut far = if dark { 1. } else { 0. };
    let mut best = if dark { Color::WHITE } else { Color::BLACK };
    for _ in 0..10 {
        let mid = (near + far) * 0.5;
        let candidate = Color::from_oklab_mapped([mid, a, b, alpha]);
        if passes(candidate) {
            best = candidate;
            far = mid;
        } else {
            near = mid;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use featherplay_store::AccentColour;

    #[test]
    fn built_in_surfaces_keep_text_and_accents_readable() {
        for colour_theme in ColourTheme::ALL {
            for dark in [false, true] {
                for accent in Accent::ALL {
                    let settings = Settings {
                        colour_theme,
                        accent,
                        theme_accent: false,
                        custom_accent: AccentColour(if dark { 0x010101 } else { 0xFEFEFE }),
                        ..Settings::default()
                    };
                    let t =
                        Theme::new(&settings, dark).with_cover(&settings, Color::srgb(0x652020));
                    let floor = if colour_theme.high_contrast() {
                        7.
                    } else {
                        4.5
                    };
                    for bg in [t.bg, t.panel, t.raised] {
                        for fg in [t.text, t.dim, t.accent, t.danger] {
                            assert!(
                                contrast(fg, bg) >= floor,
                                "{colour_theme:?}: {fg:?} on {bg:?}"
                            );
                        }
                        // A dot beside words that say the same.
                        assert!(contrast(t.ok, bg) >= 3., "{colour_theme:?}: {bg:?}");
                    }
                    assert!(contrast(t.text, t.active) >= floor);
                    assert!(contrast(t.dim, t.active) >= floor);
                    assert!(contrast(t.accent, t.active) >= 3.);
                    assert!(contrast(t.on_accent, t.accent) >= floor);
                    assert!(contrast(t.on_solid, t.solid) >= floor);
                }
            }
        }
    }

    #[test]
    fn cover_keeps_secondary_text_neutral_and_colours_playback() {
        let settings = Settings::default();
        for dark in [false, true] {
            let plain = Theme::new(&settings, dark);
            let t = plain.with_cover(&settings, Color::srgb(0xd32f35));
            let [l, a, b, _] = t.playback.to_oklab();
            assert!((l - if dark { 0.70 } else { 0.50 }).abs() < 0.002);
            assert!((a.hypot(b) - 0.13).abs() < 0.002);
            let ink = crate::ui::look::Look::new(&plain).ink2;
            assert_eq!(plain.dim, ink);
            assert_eq!(t.dim, ink);
            assert_eq!(plain.with_cover(&settings, Color::srgb(0xf0d94e)).dim, ink);
            let [_, red_a, red_b, _] = Color::srgb(0xd32f35).to_oklab();
            assert!(a * red_a + b * red_b > 0.);
            let fixed = Settings {
                accent: Accent::Teal,
                ..Settings::default()
            };
            let preset = Theme::new(&fixed, dark);
            let unchanged = preset.with_cover(&fixed, Color::srgb(0xd32f35));
            assert_eq!(unchanged.dim, preset.dim);
            assert_eq!(unchanged.playback, preset.playback);
            let neutral = plain.with_cover(&settings, Color::srgb(0x909090));
            assert_eq!(neutral.dim, plain.dim);
            assert_eq!(
                neutral.playback,
                Color::srgb(if dark { 0xe6e6e6 } else { 0x3a3a3a })
            );
        }
    }

    #[test]
    fn palette_controls_appearance_and_has_priority_over_cover_art() {
        let mut settings = Settings {
            colour_theme: ColourTheme::CatppuccinLatte,
            ..Settings::default()
        };
        let theme = Theme::new(&settings, true);
        assert_eq!(theme.bg, Color::srgb(0xEFF1F5));
        assert_eq!(
            theme.with_cover(&settings, Color::srgb(0x00FFFF)).accent,
            Color::srgb(0x7C3DD4)
        );
        settings.theme_accent = false;
        settings.colour_theme = ColourTheme::HighContrastDark;
        let high = Theme::new(&settings, false);
        assert_eq!(
            high.with_cover(&settings, Color::srgb(0x00FFFF)).accent,
            Color::srgb(0xFFD60A)
        );
    }
}
