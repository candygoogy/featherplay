//! What the small windows share: Mini, Quick search and the desktop lyrics.
//! Each lies on one flat colour that the cover gives, with inks of the same
//! hue. Only while another song takes over does that colour run over them.

use std::sync::Arc;

use rune::{Color, El, Live, LiveShape, Shape, ShapeGradient, TextStyle, canvas_live, el};

use super::light::{self, Cells, Change, SIDE, cast};
use super::look::{Look, laid};
use super::motion::{Swell, Tick, speed};
use super::theme::{Theme, readable_at};
use crate::controls::{Pace, Run, Way, own};
use crate::{State, art};

pub(crate) const CORNER: f32 = 18.;
/// How far what is in a window travels when it opens and closes.
pub(crate) const RISE: f32 = 8.;

// Rune fades the entire Windows overlay, including its material. The probe
// draws the window on a page and needs to animate the exit itself.
const NATIVE_FADE: bool = cfg!(all(windows, not(feature = "probe")));

/// Let an entrance finish even if the native fade has already started.
/// A second fade inside the window would uncover the desktop's material.
pub(crate) fn reveal(amount: &mut Swell, open: bool, tick: Tick) {
    let shown = open || NATIVE_FADE;
    let pace = if shown { speed::REVEAL } else { speed::CLOSE };
    amount.step(shown, pace, tick, true);
}

/// Windows shows the overlay before Rune draws it. Let the compositor see
/// the panel first, or it can show the bare system material for one frame.
/// Queue changes in the same order, including a return to solid.
#[cfg(not(feature = "probe"))]
pub(crate) fn material<T>(handle: &rune::OverlayHandle<T>, backdrop: rune::WindowBackdrop) {
    handle.after_presented(move |_, outcome, tx| {
        if outcome.is_presented() {
            tx.set_window_backdrop(backdrop);
        }
    });
}

/// Keep the tint in place even on the first, solid frame on Windows.
/// Only the contents rise and fade in.
pub(crate) fn contents(panel: El, inside: El, opacity: &Live<f32>) -> El {
    if NATIVE_FADE {
        panel.child(inside.live_opacity(opacity))
    } else {
        panel.live_opacity(opacity).child(inside)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Mini,
    /// The desktop lyrics.
    Strip,
}

impl Kind {
    /// How much of the song's colour lies on the plain ground.
    fn share(self, dark: bool) -> f32 {
        match (self, dark) {
            (Self::Mini, true) => 0.82,
            (Self::Mini, false) => 0.66,
            (Self::Strip, true) => 0.76,
            (Self::Strip, false) => 0.58,
        }
    }

    /// How solid it is over the desktop's material.
    fn solid(self, dark: bool) -> f32 {
        crate::frosted::window(self == Self::Strip, dark)
    }
}

/// A window's colour and its three inks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Tone {
    pub ground: Color,
    pub inks: [Color; 3],
    pub lyrics: [Color; 3],
    /// The hue of the song's own colour, for what is on.
    song: [f32; 2],
    /// How solid the ground is over the desktop's material.
    solid: f32,
}

/// Lightness and chroma of the inks, for a cover with enough colour.
const DARK: [[f32; 2]; 3] = [[1., 0.], [0.83, 0.036], [0.77, 0.034]];
const LIGHT: [[f32; 2]; 3] = [[0.19, 0.03], [0.415, 0.038], [0.463, 0.042]];

fn mean(cells: &[[f32; 3]]) -> [f32; 3] {
    let sum = cells.iter().fold([0.; 3], |mut sum, cell| {
        for (sum, c) in sum.iter_mut().zip(cell) {
            *sum += c;
        }
        sum
    });
    sum.map(|v| v / cells.len().max(1) as f32)
}

impl Tone {
    pub(crate) fn new(t: &Theme, cover: Option<&Cells>, kind: Kind) -> Self {
        let look = Look::new(t);
        let Some(band) = look.light.band else {
            return Self {
                ground: look.ground,
                inks: [look.ink; 3],
                lyrics: [look.ink; 3],
                song: [0.; 2],
                solid: 1.,
            };
        };
        let dark = band.dark();
        let field = match cover {
            Some(cells) => light::bar(cells, band),
            None => cast(None, band),
        };
        // The part of the light that the player bar lies on.
        let [l, a, b] = mean(&field[SIDE * (SIDE - 3)..]);
        let l = if dark {
            l - 0.025
        } else {
            (l + 0.012).min(0.988)
        };
        let base = if t.themed {
            look.bar
        } else {
            Color::srgb(if dark { 0x141518 } else { 0xfafaf9 })
        };
        let song = Color::from_oklab_mapped([l, a, b, 1.]);
        let ground = laid(base, song.alpha(kind.share(dark)));
        let solid = kind.solid(dark);
        // Whatever lies behind the material.
        let grounds = [Color::BLACK, Color::WHITE].map(|c| laid(c, ground.alpha(solid)));
        let inks = if t.themed {
            [look.light.ink, look.light.ink2, look.light.ink3]
        } else {
            let [_, a, b] = mean(&field);
            let strong = a.hypot(b);
            let much = (strong / if dark { 0.04 } else { 0.02 }).min(1.);
            let hue = if strong > 1e-4 {
                [a / strong, b / strong]
            } else {
                [0.; 2]
            };
            (if dark { DARK } else { LIGHT }).map(|[l, c]| {
                let c = c * much;
                Color::from_oklab_mapped([l, hue[0] * c, hue[1] * c, 1.])
            })
        };
        Self {
            ground,
            inks: inks.map(|ink| readable_at(4.5, ink, dark, &grounds)),
            lyrics: super::look::lyric_inks(inks[0], inks[1], grounds[usize::from(dark)]),
            song: cover.map_or([0.; 2], |cells| own(cells, dark)),
            solid,
        }
    }

    /// The plain ground of a window that no cover colours.
    pub(crate) fn flat(t: &Theme) -> Self {
        let look = Look::new(t);
        let Some(band) = look.light.band else {
            return Self {
                ground: look.ground,
                inks: [look.ink; 3],
                lyrics: [look.ink; 3],
                song: [0.; 2],
                solid: 1.,
            };
        };
        let dark = band.dark();
        let ground = look.dialog;
        let ink2 = if t.themed {
            look.ink2
        } else if dark {
            Color::srgb(0xbcbcbf)
        } else {
            Color::srgb(0x505054)
        };
        let inks = [look.ink, ink2, ink2];
        let solid = Kind::Mini.solid(dark);
        // The row that is chosen has a veil of the ink over it.
        let veil = look.ink.alpha(if dark { 0.08 } else { 0.06 });
        let grounds = [Color::BLACK, Color::WHITE].map(|c| laid(c, ground.alpha(solid)));
        let [black, white] = grounds;
        let grounds = [black, white, laid(black, veil), laid(white, veil)];
        Self {
            ground,
            inks: inks.map(|ink| readable_at(4.5, ink, dark, &grounds)),
            lyrics: inks,
            song: [0.; 2],
            solid,
        }
    }

    /// The look of the theme with this window's ground and inks.
    pub(crate) fn look(&self, t: &Theme) -> Look {
        let mut look = Look::new(t);
        if look.edge.is_some() {
            return look;
        }
        let [ink, ink2, ink3] = self.inks;
        (look.ink, look.ink2, look.ink3) = (ink, ink2, ink3);
        (look.light.ink, look.light.ink2, look.light.ink3) = (ink, ink2, ink3);
        look.rail = ink2.alpha(0.32);
        look.light.rail = look.rail;
        look.ground = self.ground;
        // What floats over the window is a step nearer than it.
        look.float = laid(self.ground, look.tone);
        look
    }
}

const STOPS: usize = 12;

/// The light a new song spreads over. A skip can leave the middle and
/// the rim of the window at different points in the previous change.
#[derive(Clone, Copy)]
pub(crate) struct Start {
    ground: [[f32; 3]; STOPS + 1],
    song: [f32; 2],
}

impl Start {
    fn new(tone: &Tone) -> Self {
        let [l, a, b, _] = tone.ground.to_oklab();
        Self {
            ground: [[l, a, b]; STOPS + 1],
            song: tone.song,
        }
    }

    fn towards(&self, to: &Tone, way: Way) -> Self {
        let mut next = Self::new(to);
        for (i, end) in next.ground.iter_mut().enumerate() {
            let at = way.share(Change::PAGE, i as f32 / STOPS as f32);
            *end = Change::between(self.ground[i], *end, at);
        }
        next.song = self.mixed(to, way);
        next
    }

    /// The song's own hue on the way to the next one's, all of it at once.
    fn mixed(&self, to: &Tone, way: Way) -> [f32; 2] {
        let at = way.share(Change::PAGE, 0.5);
        std::array::from_fn(|i| self.song[i] + (to.song[i] - self.song[i]) * at)
    }

    /// The ground of a window while its colour goes over to the next one,
    /// out of the middle of the cover. `span` is the top and the height of one
    /// that is still growing.
    pub(crate) fn spread(
        &self,
        to: &Tone,
        way: Way,
        frame: Frame,
        [top, high]: [f32; 2],
        cover: [f32; 2],
        shape: Shape,
    ) -> Shape {
        let [w, h] = frame.size;
        let far = cover[0].max(w - cover[0]).hypot(cover[1].max(h - cover[1]));
        let solid = if frame.glass { to.solid } else { 1. };
        let now = self.towards(to, way);
        let stops: [(f32, Color); STOPS + 1] = std::array::from_fn(|i| {
            let [l, a, b] = now.ground[i];
            (
                i as f32 / STOPS as f32,
                Color::from_oklab_mapped([l, a, b, solid]),
            )
        });
        shape.view_box(w, h).rounded_rect_gradient(
            [0., top, w, high],
            frame.corner(),
            ShapeGradient::radial(cover, far, stops),
        )
    }
}

/// The song's clock in a window, from the last time it was told.
#[derive(Clone, Copy, Default)]
pub(crate) struct Clock {
    pub ms: f64,
    pub since: f64,
    /// None while it stands.
    pub speed: Option<f64>,
}

impl Clock {
    pub(crate) fn at(&self, now: f64) -> f64 {
        let speed = self.speed.unwrap_or(0.);
        self.ms + (now - self.since).max(0.) * 1000. * speed
    }
}

/// One song's colour giving way to the next one's.
#[derive(Default)]
pub(crate) struct Turn {
    tone: Option<Tone>,
    /// The colour that gives way to `tone`.
    last: Option<Start>,
    run: Run,
    way: Way,
}

impl Turn {
    /// Whether no colour has been shown yet.
    pub(crate) fn fresh(&self) -> bool {
        self.tone.is_none()
    }

    /// The colour of the last song, while it is still seen.
    pub(crate) fn leaves(&self) -> Option<&Start> {
        self.last.as_ref()
    }

    pub(crate) fn way(&self) -> Way {
        self.way
    }

    /// The song's own hue as it is now.
    pub(crate) fn song(&self) -> [f32; 2] {
        match (&self.last, self.tone) {
            (Some(last), Some(tone)) => last.mixed(&tone, self.way),
            (_, tone) => tone.map_or([0.; 2], |tone| tone.song),
        }
    }

    /// Whether the view changed. `plain` takes the new colour at once.
    pub(crate) fn poll(
        &mut self,
        (tone, pace): (Tone, Pace),
        plain: bool,
        reduced: bool,
        tick: Tick,
    ) -> bool {
        let old = self.tone.replace(tone);
        let mut dirty = false;
        if old != Some(tone) {
            dirty = true;
            let from = match (&self.last, old) {
                (Some(last), Some(old)) => Some(last.towards(&old, self.way)),
                (_, old) => old.as_ref().map(Start::new),
            };
            self.last = from.filter(|_| !plain);
            self.run = Run::new(if reduced { pace.whole() } else { pace }, tick.now);
            self.way = Way::default();
        }
        if self.last.is_some() {
            match self.run.step(tick) {
                Some(way) => self.way = way,
                None => {
                    self.last = None;
                    dirty = true;
                }
            }
        }
        dirty
    }
}

/// How large a window is, and what lies behind it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Frame {
    pub size: [f32; 2],
    /// The desktop's material is there, and Windows draws the corners.
    pub glass: bool,
    /// Its corners, where nothing else draws them.
    pub round: f32,
}

/// The colour that a window has from the playing cover.
pub(crate) struct Toned {
    sleeve: Option<Arc<str>>,
    theme: [Color; 3],
    pub(crate) tone: Tone,
    /// How it came in the place of the last one.
    pub(crate) pace: Pace,
}

impl Toned {
    /// Take the colour that the big player has from the cover, when it takes
    /// it. With nothing new there is nothing to take.
    pub(crate) fn take(s: &State, old: Option<&Self>, kind: Kind) -> Option<Self> {
        let look = s.theme.for_overlay();
        let theme = [look.bg, look.panel, look.text];
        let flow = &s.controls.flow;
        let mut sleeve = flow.sleeve().cloned();
        let mut pace = Pace::default();
        match old {
            None => sleeve = sleeve.or_else(|| art::sleeve(s)),
            Some(old) if old.sleeve != sleeve => pace = flow.pace(),
            Some(old) if old.theme == theme => return None,
            Some(_) => {}
        }
        let cells = sleeve
            .as_deref()
            .and_then(|url| art::light_cells(s, url, true));
        Some(Self {
            sleeve,
            theme,
            tone: Tone::new(&look, cells.as_ref(), kind),
            pace,
        })
    }

    /// The colour of the song that is on, for a window that shows its name and
    /// its cover at once. It waits for no other window, only for the cover.
    pub(crate) fn song(s: &State, old: Option<&Self>, kind: Kind) -> Option<Self> {
        let look = s.theme.for_overlay();
        let theme = [look.bg, look.panel, look.text];
        let kept = || old.filter(|_| art::awaited(s))?.sleeve.clone();
        let sleeve = art::sleeve(s).or_else(kept);
        if old.is_some_and(|old| (&old.sleeve, old.theme) == (&sleeve, theme)) {
            return None;
        }
        let cells = sleeve
            .as_deref()
            .and_then(|url| art::light_cells(s, url, true));
        Some(Self {
            sleeve,
            theme,
            tone: Tone::new(&look, cells.as_ref(), kind),
            pace: Pace::default(),
        })
    }

    /// The same for a view, which keeps nothing.
    pub(crate) fn of(s: &State, kept: Option<&Self>, kind: Kind) -> (Tone, Pace) {
        let both = |t: &Self| (t.tone, t.pace);
        kept.map(both)
            .or_else(|| Self::take(s, None, kind).as_ref().map(both))
            .expect("a first colour is always taken")
    }
}

impl Frame {
    /// The desktop clips its material after composition. Rounding the tint
    /// inside it would expose the bare material, especially at larger zooms.
    pub(crate) fn corner(&self) -> f32 {
        if self.glass { 0. } else { self.round }
    }

    /// The colour of the window, or what draws that while it changes. Each has
    /// a place of its own, since Rune lets the colour of an element that stays
    /// run into its next.
    pub(crate) fn ground(
        &self,
        tone: &Tone,
        turn: Option<&LiveShape>,
        shaped: impl Fn(El) -> El,
    ) -> El {
        let [w, h] = self.size;
        let all = || el().absolute(0., 0.).size(w, h);
        let solid = if self.glass { tone.solid } else { 1. };
        let plain = || {
            let ground = tone.ground.alpha(solid);
            shaped(all().radius(self.corner()).fill(ground))
        };
        let turn = turn.map(|shape| {
            let colour = canvas_live(shape).absolute(0., 0.);
            colour.size(w, h).a11y_hidden()
        });
        all()
            .inert()
            .child(all().children(turn.is_none().then(plain)))
            .child(all().children(turn))
    }

    /// The light that falls on its edge, over all that its colour is made of.
    pub(crate) fn light(&self, look: &Look) -> El {
        let [w, h] = self.size;
        let ground = el().absolute(0., 0.).size(w, h).inert();
        if self.glass {
            // Keep the slot when the desktop supplies the border.
            ground
        } else {
            look.front().rim(ground.radius(self.round))
        }
    }
}

/// The least width that breaks a text into no more rows than `width` does, so
/// that none of them is left with a single word.
pub(crate) fn balanced(value: &str, style: TextStyle, width: f32) -> f32 {
    let measure = |max: f32| rune::text::measure(value, &[], style, Some(max));
    let (_, high) = measure(width);
    let (one, low) = rune::text::measure(value, &[], style, None);
    if high <= low * 1.5 {
        return one.ceil().min(width);
    }
    let (mut least, mut most) = (width * 0.4, width);
    for _ in 0..7 {
        let mid = (least + most) * 0.5;
        // A word that has to break would be worse.
        let (wide, tall) = measure(mid);
        if tall <= high + 0.5 && wide <= mid + 0.5 {
            most = mid;
        } else {
            least = mid;
        }
    }
    most.ceil().min(width)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme::contrast;
    use featherplay_store::{ColourTheme, Settings};

    #[cfg(all(windows, not(feature = "probe")))]
    #[test]
    fn the_material_waits_for_a_visible_panel() {
        use rune::{OverlayHandle, PresentedOutcome, Tx, WindowBackdrop};

        for outcome in [
            PresentedOutcome::Discarded,
            PresentedOutcome::Presented(None),
        ] {
            let (window, handle) = OverlayHandle::pending();
            material(&handle, WindowBackdrop::Mica);
            assert_eq!(window.core.requests.lock().unwrap().window_backdrop, None);
            let mut tx = Tx::default();
            for callback in window.after_presented.lock().unwrap().take() {
                callback(&mut (), outcome, &mut tx);
            }
            assert_eq!(
                tx.cold().and_then(|c| c.window_backdrop),
                outcome.is_presented().then_some(WindowBackdrop::Mica)
            );
        }
    }

    #[test]
    fn skipping_again_keeps_the_colour_at_each_distance_from_the_cover() {
        let tone = |rgb| Tone {
            ground: Color::srgb(rgb),
            inks: [Color::WHITE; 3],
            lyrics: [Color::WHITE; 3],
            song: [0.; 2],
            solid: 1.,
        };
        let (a, b) = (tone(0x261e48), tone(0x2e2d01));
        let mut turn = Turn::default();
        let step = |turn: &mut Turn, tone, now| {
            turn.poll(
                (tone, Pace::default()),
                false,
                false,
                Tick { now, frame: 0 },
            );
        };
        step(&mut turn, a, 0.);
        step(&mut turn, b, 0.1);
        step(&mut turn, b, 0.2);
        let shown = |turn: &Turn| {
            let last = turn.leaves().unwrap();
            last.towards(&turn.tone.unwrap(), turn.way()).ground
        };
        let before = shown(&turn);
        assert_ne!(before[0], before[STOPS]);
        step(&mut turn, a, 0.2);
        assert_eq!(shown(&turn), before);
    }

    #[test]
    fn mini_takes_the_bars_hue_on_a_monochrome_cover() {
        for colour_theme in [ColourTheme::CatppuccinMocha, ColourTheme::CatppuccinLatte] {
            let t = Theme::new(
                &Settings {
                    colour_theme,
                    ..Settings::default()
                },
                true,
            );
            let look = Look::new(&t);
            let cover = [[0.5, 0., 0.]; SIDE * SIDE];
            let light = light::bar(&cover, look.light.band.unwrap());
            let [l, a, b] = mean(&light[SIDE * (SIDE - 3)..]);
            let l = if t.dark {
                l - 0.025
            } else {
                (l + 0.012).min(0.988)
            };
            let tint = Color::from_oklab_mapped([l, a, b, 1.]);
            let mini = Tone::new(&t, Some(&cover), Kind::Mini);
            assert_eq!(
                mini.ground,
                laid(look.bar, tint.alpha(Kind::Mini.share(t.dark)))
            );
        }
    }

    /// The hardest covers, on every theme, with black and with white behind.
    #[test]
    fn every_ink_can_be_read_on_its_window() {
        let cells = |rgb: u32| -> Cells {
            let [l, a, b, _] = Color::srgb(rgb).to_oklab();
            [[l, a, b]; SIDE * SIDE]
        };
        let covers = [
            0xffffff, 0x000000, 0x8a8a8a, 0xff1744, 0x00ff00, 0xfff3b0, 0x0b1f5c,
        ];
        for colour_theme in ColourTheme::ALL {
            for dark in [true, false] {
                let settings = Settings {
                    colour_theme,
                    ..Settings::default()
                };
                let theme = Theme::new(&settings, dark);
                let flat = Tone::flat(&theme);
                for behind in [Color::BLACK, Color::WHITE] {
                    let ground = laid(behind, flat.ground.alpha(flat.solid));
                    for ink in flat.inks {
                        let found = contrast(ink, ground);
                        assert!(found >= 4.5, "{colour_theme:?} {dark}, plain: {found}");
                    }
                }
                for cover in covers.map(cells).iter().map(Some).chain([None]) {
                    for kind in [Kind::Mini, Kind::Strip] {
                        let tone = Tone::new(&theme, cover, kind);
                        for behind in [Color::BLACK, Color::WHITE] {
                            let ground = laid(behind, tone.ground.alpha(tone.solid));
                            let [voice, ahead, next] = tone.lyrics;
                            if !theme.themed && !theme.high_contrast {
                                assert!(contrast(ahead, ground) >= 6.);
                                assert!(contrast(voice, ahead) >= 1.65);
                            }
                            assert!(contrast(ahead, ground) >= contrast(next, ground));
                            for ink in tone.inks {
                                let found = contrast(ink, ground);
                                assert!(found >= 4.5, "{colour_theme:?} {dark}: {found}");
                            }
                            if kind == Kind::Strip {
                                continue;
                            }
                            // Quick search has the song's colour under its foot.
                            let foot = crate::quick::foot_colour(Some(tone.ground));
                            let ground = laid(behind, flat.ground.alpha(flat.solid));
                            for ink in flat.inks {
                                let found = contrast(ink, laid(ground, foot));
                                assert!(found >= 4.5, "{colour_theme:?} {dark}, foot: {found}");
                            }
                        }
                    }
                }
            }
        }
    }
}
