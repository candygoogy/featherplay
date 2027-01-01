//! The colours of the design, for the theme that is set. Screens that are
//! rebuilt take them from here, the others still use `Theme`.
//!
//! The default dark and light looks are the design's own numbers. For any
//! other theme the same parts are worked out from its colours, and whatever is
//! too faint is moved until it can be read.

use rune::{Color, El, Live, SelectionStyle, Shadow};

use super::Theme;
use super::light::Band;
use super::theme::{contrast, readable_at};

#[derive(Clone, Copy, Debug)]
pub(crate) struct Look {
    /// Under the library. `appearance::view` leaves it out over Mica.
    pub ground: Color,
    /// What lies on the ground, and what stands in for a page that is loading.
    pub raised: Color,
    /// What can be typed in.
    pub field: Color,
    /// Menus, desktop surfaces and messages keep the theme's own colours.
    pub float: Color,
    pub notice: Color,
    pub dialog: Color,
    /// The player bar, under the light.
    pub bar: Color,
    /// Where a cover is missing.
    pub no_cover: Color,
    /// The bars that keep the place of what is loading.
    pub still: Color,

    /// Titles and text, the second line, and what may be overlooked. The third
    /// is for plain surfaces, not for a tone.
    pub ink: Color,
    pub ink2: Color,
    pub ink3: Color,

    /// Lines between rows.
    pub hair: Color,
    /// Quiet buttons and what is chosen, and the same under the pointer.
    pub tone: Color,
    pub tone_hover: Color,
    /// Rows and plain buttons under the pointer.
    pub hover: Color,
    /// Play, and a switch that is on.
    pub solid: Color,
    pub on_solid: Color,
    /// Text on a control that is as bright as the ink.
    pub on_ink: Color,
    pub switch: Switch,
    pub answers: Answers,
    /// What is still to come on a slider.
    pub rail: Color,
    pub field_edge: Color,
    /// Behind a dialog.
    pub scrim: Color,
    /// A button over a cover, and its icon.
    pub over_cover: (Color, Color),

    #[cfg(test)]
    pub red: Color,
    /// The dot of what is playing: the user's Accent, red unless they chose
    /// another or let it follow the cover.
    pub accent: Color,

    /// Round a cover, so that a dark one ends somewhere.
    pub rim: Color,
    /// High contrast draws this round surfaces and controls, as it has no
    /// light, no tones to speak of and no shadows.
    pub edge: Option<Color>,

    pub light: OnLight,
}

/// Lighting belongs to the surface. The two shadows sit outside its own shape,
/// so a translucent fill never shows the contact shadow through the glass.
#[derive(Clone, Copy)]
pub(crate) struct Depth {
    top: Color,
    foot: Color,
    pub shadows: [Option<Shadow>; 2],
}

impl Depth {
    /// The edge sometimes lies above the artwork, on a separate element.
    pub(crate) fn rim(self, el: El) -> El {
        if self.shadows[0].is_none() {
            el.border(1., self.top)
        } else if self.top == self.foot {
            el.border(0.75, self.top)
        } else {
            el.border_gradient(0.75, self.top, self.foot)
        }
    }

    pub(crate) fn cast(self, el: El) -> El {
        match self.shadows {
            [Some(far), Some(near)] => el.box_shadow(far).box_shadow(near).shadow_outside(),
            _ => el,
        }
    }

    pub(crate) fn paint(self, el: El) -> El {
        self.rim(self.cast(el))
    }

    /// A folding drawer has one animated shadow. Rune can bind only the
    /// first shadow colour, so a second one would remain on the closed rail.
    pub(crate) fn folding(self, el: El, follow: impl FnOnce(Color) -> Live<Color>) -> El {
        match self.shadows[0] {
            Some(shadow) => el
                .box_shadow(shadow)
                .shadow_outside()
                .live_shadow(&follow(shadow.color)),
            None => el,
        }
    }

    /// HelpLook and a sliding drawer take a single edge colour.
    pub(crate) fn line(self) -> (f32, Color) {
        if self.shadows[0].is_none() {
            (1., self.top)
        } else {
            (0.75, self.top.mix(self.foot, 0.5))
        }
    }
}

impl Look {
    /// Offset, blur, spread and opacity in the dark and light looks.
    /// The broad shadow comes first so the queue can vary it with live_shadow.
    fn depth(&self, light: f32, near: [f32; 5], far: [f32; 5]) -> Depth {
        if let Some(edge) = self.edge {
            return Depth {
                top: edge,
                foot: edge,
                shadows: [None; 2],
            };
        }
        let dark = self.light.band.is_some_and(|band| band.dark());
        let rim = if dark { Color::WHITE } else { Color::BLACK };
        let [top, foot] = if dark { [0.21, 0.075] } else { [0.045, 0.105] };
        let shadows = [far, near].map(|[y, blur, spread, night, day]| {
            Some(Shadow {
                y,
                blur,
                spread,
                color: Color::BLACK.alpha(if dark { night } else { day }),
                ..Shadow::default()
            })
        });
        Depth {
            top: rim.alpha(top * light),
            foot: rim.alpha(foot * light),
            shadows,
        }
    }

    /// Covers, short tips and knobs close to the page.
    pub(crate) fn low(&self) -> Depth {
        self.depth(
            0.55,
            [1., 2.5, -0.5, 0.26, 0.115],
            [3., 6., -1.5, 0.22, 0.10],
        )
    }

    /// The player bar and the record on its page.
    pub(crate) fn lift(&self) -> Depth {
        self.depth(
            0.82,
            [1.5, 4., -0.5, 0.31, 0.095],
            [6., 18., -3., 0.31, 0.12],
        )
    }

    /// Menus, messages and the card over the player.
    pub(crate) fn pop(&self) -> Depth {
        self.depth(1., [2., 4., -0.5, 0.32, 0.12], [10., 24., -4., 0.42, 0.16])
    }

    /// Up next casts across the page. Its long vertical edge catches the
    /// same light all the way down, even beside a dark cover.
    pub(crate) fn side_panel(&self) -> Depth {
        let mut panel = self.pop();
        if let [Some(far), Some(near)] = &mut panel.shadows {
            let dark = self.light.band.is_some_and(|band| band.dark());
            // On the dark page the shadow spans just eight steps of grey.
            // A broad blur stretches them into visible stripes.
            far.x = if dark { -3. } else { -5. };
            far.y = if dark { 4. } else { 6. };
            far.blur = if dark { 10. } else { 16. };
            far.spread = if dark { -1.5 } else { -3. };
            near.x = -1.;
            far.color = far.color.alpha(if dark { 0.40 } else { 0.12 });
            panel.top = panel.top.alpha(if dark { 0.09 } else { 0.06 });
            panel.foot = panel.top;
        }
        panel
    }

    pub(crate) fn menu(&self, base: El) -> El {
        self.pop().paint(base.fill(self.float))
    }

    /// Only small surfaces over the song borrow its hue. Leave room for
    /// colour on white and keep the contrast of both lines and the keys.
    pub(crate) fn tip(mut self, tone: Color) -> Self {
        let Some(band) = self.light.band else {
            return self;
        };
        let [_, a, b, _] = tone.to_oklab();
        if a.hypot(b) <= super::light::GREY {
            return self;
        }
        let old = self.float;
        let l = old.to_oklab()[0].min(0.98);
        let fill = Color::from_oklab_mapped([l, a * 0.5, b * 0.5, 1.]);
        let keep = |ink, was, now| readable_at(contrast(ink, was), ink, band.dark(), &[now]);
        let main = keep(self.ink, old, fill);
        let second = keep(self.ink2, old, fill);
        let (key, next) = (laid(old, self.tone), laid(fill, self.tone));
        let second = readable_at(contrast(self.ink2, key), second, band.dark(), &[next]);
        if contrast(main, fill) >= contrast(self.ink, old)
            && contrast(second, fill) >= contrast(self.ink2, old)
            && contrast(second, next) >= contrast(self.ink2, key)
        {
            self.float = fill;
            self.ink = main;
            self.ink2 = second;
        }
        self
    }

    /// Up next is a step lighter than the song's current colour on the bar.
    pub(crate) fn panel(&self, tone: Color) -> Color {
        let Some(band) = self.light.band else {
            return self.float;
        };
        let [l, a, b, _] = tone.to_oklab();
        let (lift, most, chroma) = if band.dark() {
            (0.035, 1., 0.9)
        } else {
            (0.024, 0.988, 0.6)
        };
        let chroma = chroma * band.panel_chroma(a, b);
        let light = (l + lift).min(most);
        let at = |l| Color::from_oklab_mapped([l, a * chroma, b * chroma, 1.]);
        let panel = at(light);
        // The title and artist sit on the row, the empty message on the panel
        // and its button on the same fills as the row. Keep the sleeve's hue.
        let artist = self.light.ink2.mix(self.light.ink, 0.5);
        let clear = |panel| {
            contrast(self.ink2, panel) >= 4.55
                && [self.tone, self.tone_hover].into_iter().all(|fill| {
                    let row = laid(panel, fill);
                    [self.ink, self.light.ink, artist]
                        .into_iter()
                        .all(|ink| contrast(ink, row) >= 4.55)
                })
        };
        if clear(panel) {
            return panel;
        }
        let mut near = light;
        let mut far = if band.dark() { 0. } else { 1. };
        let mut best = at(far);
        for _ in 0..8 {
            let mid = (near + far) * 0.5;
            let trial = at(mid);
            if clear(trial) {
                best = trial;
                far = mid;
            } else {
                near = mid;
            }
        }
        best
    }

    /// Dialogs and desktop windows.
    pub(crate) fn front(&self) -> Depth {
        self.depth(
            1.08,
            [2., 5., -0.5, 0.34, 0.13],
            [14., 32., -6., 0.46, 0.185],
        )
    }

    /// A song in the hand, or a sleeve on its way to a different place.
    pub(crate) fn held(&self) -> Depth {
        self.depth(
            1.08,
            [3., 6., -1., 0.38, 0.15],
            [12., 22., -3., 0.49, 0.225],
        )
    }

    pub(crate) fn carried(&self, row: El, ground: Color) -> El {
        let fill = match self.light.band {
            Some(band) => ground.mix(Color::WHITE, if band.dark() { 0.018 } else { 0.35 }),
            None => ground,
        };
        self.held().paint(row.fill(fill))
    }
}

impl Face {
    /// Knobs keep their contrast-tested ring outside the face. The short
    /// contact is all the room available inside a switch or a row of choices.
    pub(crate) fn paint(&self, el: El) -> El {
        let mut el = el.fill(self.ink[1]).gradient(self.ink[0], self.ink[1]);
        for (y, blur, spread, color) in [(1., 2., 0., self.shadow), (0., 0., 0.75, self.ring)] {
            if color.a > 0. {
                el = el.box_shadow(Shadow {
                    y,
                    blur,
                    spread,
                    color,
                    ..Shadow::default()
                });
            }
        }
        el
    }
}

/// A switch: the ground and the outline of one that is off, what fills it when it is on, and
/// the knob of each. Pairs go from top to bottom.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Switch {
    pub off: Color,
    /// The same under the pointer.
    pub over: Color,
    pub edge: Color,
    pub knob: Face,
    pub on: [Color; 2],
    /// Round one that is on, where its ground alone is too close to what it lies on.
    pub rim: Option<Color>,
    pub knob_on: Face,
}

/// A few answers side by side: the ground of a switch that is off, and its knob under the
/// chosen one.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Answers {
    pub ground: Color,
    pub edge: Color,
    pub knob: Face,
    /// The name on the knob.
    pub ink: Color,
    /// The knob while none of them can be chosen, and the name on it. The ground is [`FADED`].
    pub knob_faded: Color,
    pub ink_faded: Color,
}

/// How much is left of a switch or of answers that can't be used now.
pub(crate) const FADED: f32 = 0.42;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Face {
    pub ink: [Color; 2],
    pub shadow: Color,
    pub ring: Color,
}

impl Switch {
    fn flat(off: Color, knob: Color, on: Color, knob_on: Color, edge: Color) -> Self {
        let face = |ink| Face {
            ink: [ink; 2],
            shadow: Color::TRANSPARENT,
            ring: Color::TRANSPARENT,
        };
        Self {
            off,
            over: off,
            edge,
            knob: face(knob),
            on: [on; 2],
            rim: Some(edge),
            knob_on: face(knob_on),
        }
    }

    /// `own` is the design's own look, dark or not, whose steps are given. The steps of any
    /// other theme are as small, and smaller where they would cost its colours their contrast.
    fn soft(
        own: Option<bool>,
        dark: bool,
        [off, over]: [Color; 2],
        ink: Color,
        [solid, on_solid]: [Color; 2],
        grounds: &[Color],
    ) -> Self {
        let seen = |c: Color| grounds.iter().all(|&g| contrast(c, g) >= 3.);
        // What the knob of one that is off stands on, with its outline.
        let around = |ring: Color, c: Color| {
            let mut under = grounds.iter().flat_map(|&g| [laid(g, off), laid(g, over)]);
            under.all(|g| contrast(c, laid(g, ring)) >= 3.)
        };
        let alone = |c: Color| around(Color::TRANSPARENT, c);
        let step = |c: Color, by: [f32; 2], clear: &dyn Fn(Color) -> bool| {
            let [l, a, b, alpha] = c.to_oklab();
            let lit = |by: f32| Color::from_oklab_mapped([(l + by).clamp(0., 1.), a, b, alpha]);
            [1., 0.5]
                .map(|k| by.map(|by| lit(by * k)))
                .into_iter()
                .find(|pair| pair.iter().all(|&c| clear(c)))
                .unwrap_or([c; 2])
        };
        let (knob, on, knob_on) = match own.map(usize::from) {
            Some(i) => {
                let pick = |both: [[u32; 2]; 2]| both[i].map(Color::srgb);
                (
                    pick([[0xffffff, 0xf4f4f3], [0xf4f4f3, 0xd3d3d2]]),
                    pick([[0x0e0e0e, 0x262624], [0xe9e9e8, 0xfbfbfa]]),
                    pick([[0xffffff, 0xebebea], [0x343437, 0x1a1a1c]]),
                )
            }
            None => {
                let on = step(solid, [-0.035, 0.025], &|c| {
                    contrast(c, on_solid) >= 4. && (seen(c) || !seen(solid))
                });
                let knob = if dark {
                    let ink = if alone(ink) { ink } else { Color::WHITE };
                    step(ink, [0., -0.1], &alone)
                } else {
                    step(Color::WHITE, [0., -0.03], &|_| true)
                };
                // A light one has no room to go up.
                let up = if on_solid.to_oklab()[0] > 0.7 {
                    0.
                } else {
                    0.05
                };
                let knob_on = step(on_solid, [up, -0.05], &|c| {
                    on.iter().all(|&on| contrast(c, on) >= 3.)
                });
                (knob, on, knob_on)
            }
        };
        let (end, from) = if dark {
            (Color::WHITE, 0.3)
        } else {
            (Color::BLACK, 0.49)
        };
        let edge = faintest(end, from, |edge| {
            grounds.iter().all(|&g| contrast(laid(g, edge), g) >= 3.)
        })
        .unwrap_or(end);
        // A light knob does not stand out from a light ground by itself.
        let ring = if knob.iter().all(|&c| alone(c)) {
            Color::TRANSPARENT
        } else {
            faintest(Color::BLACK, 0.4, |ring| {
                knob.iter().all(|&c| around(ring, c))
            })
            .unwrap_or(Color::BLACK)
        };
        let shade = |a: u32| Color::srgba(a);
        Self {
            off,
            over,
            edge,
            knob: Face {
                ink: knob,
                shadow: shade(if dark { 0x59 } else { 0x40 }),
                ring,
            },
            on,
            rim: (!on.iter().all(|&c| seen(c))).then_some(ink),
            knob_on: Face {
                ink: knob_on,
                shadow: shade(if dark { 0x59 } else { 0x4d }),
                ring: Color::TRANSPARENT,
            },
        }
    }
}

/// The line of this colour that is as faint as it can be and still `clear`.
fn faintest(end: Color, from: f32, clear: impl Fn(Color) -> bool) -> Option<Color> {
    (0..36)
        .map(|i| end.alpha((from + 0.02 * i as f32).min(1.)))
        .find(|&line| clear(line))
}

/// What stands on the song's light, and how bright that light may be.
#[derive(Clone, Copy, Debug)]
pub(crate) struct OnLight {
    /// The cover colour that leaves the least contrast for the ink.
    pub hardest: Color,
    /// None in high contrast: the song lies on the plain ground there.
    pub band: Option<Band>,
    pub ink: Color,
    pub ink2: Color,
    /// For large text and icons only.
    pub ink3: Color,
    pub rail: Color,
    /// The line across the player bar and the hardest ground under its order buttons.
    pub seek: Color,
    pub order: Option<Color>,
}

/// Keep the unsung words at least 6:1 against the hardest background, with
/// room for rounding. A theme with little contrast spends what is left on
/// the voice.
pub(crate) fn lyric_inks(voice: Color, second: Color, ground: Color) -> [Color; 3] {
    let dark = contrast(Color::WHITE, ground) > contrast(Color::BLACK, ground);
    let [_, a, b, _] = second.to_oklab();
    let at = |l, floor| {
        let ink = Color::from_oklab_mapped([l, a, b, 1.]);
        readable_at(floor, ink, dark, &[ground])
    };
    let ahead = at(if dark { 0.74 } else { 0.45 }, 6.15);
    let near = at(if dark { 0.69 } else { 0.49 }, 4.7);
    let voice = readable_at(contrast(ahead, ground) * 1.9, voice, dark, &[ground]);
    [voice, ahead, near]
}

/// When the theme leaves less contrast than the ordinary word highlight,
/// mark the sung part with an underline as well.
pub(crate) fn underline_lyrics(voice: Color, ahead: Color) -> bool {
    contrast(voice, ahead) < 1.65
}

struct Alphas {
    hair: f32,
    tone: f32,
    tone_hover: f32,
    hover: f32,
    rail: f32,
    /// On the light the rail has to be seen against any cover.
    light_rail: f32,
}

const DARK: Alphas = Alphas {
    hair: 0.078,
    tone: 0.102,
    tone_hover: 0.169,
    hover: 0.059,
    rail: 0.22,
    light_rail: 0.42,
};

const LIGHT: Alphas = Alphas {
    hair: 0.071,
    tone: 0.063,
    tone_hover: 0.11,
    hover: 0.039,
    rail: 0.18,
    light_rail: 0.502,
};

/// The page in the default look, light and dark.
pub(super) const PAGE: [u32; 2] = [0xffffff, 0x161617];
/// The grounds that the song's light was made for.
const HOME: [u32; 2] = [0xfdfdfc, 0x0f0f10];

/// What a theme decides. The rest of a look follows from it.
struct Base {
    dark: bool,
    ground: Color,
    raised: Color,
    field: Color,
    float: Color,
    notice: Color,
    bar: Color,
    no_cover: Color,
    inks: [Color; 3],
    solid: Color,
    on_solid: Color,
    /// What tones and lines are a little of.
    veil: Color,
    band: Option<Band>,
    on_light: [Color; 3],
}

impl Look {
    /// Selected text, as readable while another window is in front.
    pub(crate) fn selection(&self) -> SelectionStyle {
        SelectionStyle::new(self.solid)
            .ink(self.on_solid)
            .inactive(self.solid, Some(self.on_solid))
    }

    pub(crate) fn new(t: &Theme) -> Self {
        let base = if t.themed || t.high_contrast {
            Base::themed(t)
        } else {
            Base::plain(t)
        };
        Self::build(t, base)
    }

    fn build(t: &Theme, base: Base) -> Self {
        let dark = base.dark;
        let a = if dark { DARK } else { LIGHT };
        let strength = if t.high_contrast { 2. } else { 1. };
        let over = |alpha: f32| base.veil.alpha(alpha * strength);
        let dialog = if !t.themed && !t.high_contrast && dark {
            Color::srgb(0x343436)
        } else {
            base.float
        };
        let [ink, ink2, ink3] = base.inks;
        let rail = over(a.rail);
        // Marks need 3:1, against everything they can lie on.
        let mut grounds = vec![base.ground, base.raised, base.float, base.bar];
        grounds.extend([base.field, base.notice, dialog]);
        let hardest = base.band.map(|band| band.hardest());
        grounds.extend(hardest);
        let mark = |colour| readable_at(3., colour, dark, &grounds);
        let switch = if t.high_contrast {
            let (off, knob) = if dark || t.system {
                (rail, ink)
            } else {
                (Color::srgb(0x8a8a87), Color::WHITE)
            };
            let on = if t.system { base.solid } else { t.accent };
            Switch::flat(off, knob, on, base.on_solid, t.border)
        } else {
            let ground = [0.078, 0.16].map(|a| over(if dark { a } else { a * 0.67 }));
            let own = (!t.themed).then_some(dark);
            let fill = if t.named {
                [t.accent, t.on_accent]
            } else {
                [base.solid, base.on_solid]
            };
            Switch::soft(own, dark, ground, ink, fill, &grounds)
        };
        // As faint as 3:1 allows. The ink by itself has more than that.
        let field_edge = [0.78, 0.86, 0.94]
            .map(|alpha| ink3.alpha(alpha))
            .into_iter()
            .find(|&edge| {
                let clear = |s| contrast(laid(s, edge), s) >= 3.;
                clear(base.ground) && clear(base.raised) && clear(base.field)
            })
            .unwrap_or(ink3);
        let end = if dark { Color::WHITE } else { Color::BLACK };
        // A theme can put the light nearer the middle of the scale than the
        // default design. Leave a little room for rounding on the bar.
        let limit = hardest.filter(|_| t.themed && !t.high_contrast);
        let seek = limit.map_or_else(
            || end.alpha(a.light_rail),
            |bg| {
                faintest(end, a.light_rail, |line| {
                    contrast(bg, laid(bg, line)) >= 3.08
                })
                .unwrap_or(end)
            },
        );
        let order = limit.map(|bg| {
            let hover = laid(bg, over(a.hover));
            if contrast(end, hover) < contrast(end, bg) {
                hover
            } else {
                bg
            }
        });
        // A theme's solid button need not look like its ink. The ink can be
        // read on every surface, and so a surface on the ink.
        let floor = if t.high_contrast { 7. } else { 4.5 };
        let on_ink = if contrast(base.on_solid, ink) >= floor {
            base.on_solid
        } else {
            base.float
        };
        let answers = {
            let (ground, edge, mut knob) = if t.high_contrast {
                let flat = Face {
                    ink: [base.solid; 2],
                    ..switch.knob
                };
                (Color::TRANSPARENT, t.border, flat)
            } else {
                // The names lie on it, and the ink can be read on every tone.
                let clear = |&off: &Color| {
                    let mut under = grounds.iter().map(|&g| laid(g, off));
                    under.all(|under| contrast(ink2, under) >= 4.5)
                };
                let ground = Some(switch.off).filter(clear);
                let ground = ground.unwrap_or_else(|| over(a.tone));
                (ground, switch.edge, switch.knob)
            };
            let least = |ink: Color, on: &[Color]| {
                let all = on.iter().map(|&on| contrast(ink, on));
                all.fold(f32::INFINITY, f32::min)
            };
            // Its line has to be seen on the ground, and not only beside the knob.
            let seen = |ring: Color| {
                grounds.iter().map(|&g| laid(g, ground)).all(|under| {
                    let ring = contrast(laid(under, ring), under);
                    ring.max(least(under, &knob.ink)) >= 3.
                })
            };
            knob.ring = [Color::BLACK, Color::WHITE]
                .into_iter()
                .find_map(|end| faintest(end, knob.ring.a, seen))
                .unwrap_or(knob.ring);
            let pick = |inks: &[Color], floor: f32, on: &[Color]| {
                let ends = [Color::BLACK, Color::WHITE];
                let best = ends
                    .into_iter()
                    .max_by(|a, b| least(*a, on).total_cmp(&least(*b, on)));
                let good = inks.iter().copied().find(|&ink| least(ink, on) >= floor);
                good.or(best).unwrap_or(ink)
            };
            // As much of it as of the ground would be a grey that no ink is clear on.
            let knob_faded = knob.ink[1].alpha(0.32);
            let faded = grounds.iter().map(|&g| {
                let g = laid(g, ground.alpha(ground.a * FADED));
                laid(g, knob_faded)
            });
            Answers {
                ground,
                edge,
                knob,
                ink: pick(&[ink, on_ink, base.on_solid], floor, &knob.ink),
                knob_faded,
                ink_faded: pick(&[ink3, ink2, ink], 4.5, &faded.collect::<Vec<_>>()),
            }
        };
        Self {
            ground: base.ground,
            raised: base.raised,
            field: base.field,
            float: base.float,
            notice: base.notice,
            dialog,
            bar: base.bar,
            no_cover: base.no_cover,
            // Let the surface, including any cover light, show through.
            still: if dark {
                Color::WHITE.alpha(0.07)
            } else {
                Color::BLACK.alpha(0.08)
            },
            ink,
            ink2,
            ink3,
            hair: if t.high_contrast {
                t.border
            } else {
                over(a.hair)
            },
            tone: over(a.tone),
            tone_hover: over(a.tone_hover),
            hover: over(a.hover),
            solid: base.solid,
            on_solid: base.on_solid,
            on_ink,
            switch,
            answers,
            rail,
            field_edge,
            scrim: Color::BLACK.alpha(match dark {
                _ if t.high_contrast => 0.6,
                true => 0.44,
                false => 0.32,
            }),
            over_cover: (Color::srgba(0x111112e6), Color::WHITE),
            #[cfg(test)]
            red: if t.system {
                ink
            } else {
                mark(Color::srgb(if dark { 0xff3b55 } else { 0xcc1036 }))
            },
            accent: if t.system {
                t.playback
            } else if t.themed && !t.high_contrast {
                // A playing name can also be selected. It is text on that fill.
                let chosen = laid(base.ground, over(a.tone));
                readable_at(
                    4.55,
                    mark(t.playback),
                    dark,
                    &[base.ground, chosen, laid(base.ground, over(a.hover))],
                )
            } else {
                mark(t.playback)
            },
            rim: end.alpha(if dark { 0.08 } else { 0.06 }),
            edge: t.high_contrast.then_some(t.border),
            light: OnLight {
                hardest: hardest.unwrap_or(base.bar),
                band: base.band,
                ink: base.on_light[0],
                ink2: base.on_light[1],
                ink3: base.on_light[2],
                rail: end.alpha(a.light_rail),
                seek,
                order,
            },
        }
    }
}

impl Base {
    fn plain(theme: &Theme) -> Self {
        let dark = theme.dark;
        let pick = |night: u32, day: u32| Color::srgb(if dark { night } else { day });
        Self {
            dark,
            ground: pick(PAGE[1], PAGE[0]),
            raised: pick(0x212123, 0xf3f3f1),
            field: pick(0x212123, 0xf3f3f1),
            float: pick(0x303032, 0xffffff),
            notice: pick(0x303032, 0xffffff),
            bar: pick(0x1d1d1f, 0xf4f4f2),
            no_cover: pick(0x2f2f31, 0xe3e3e0),
            inks: [
                pick(0xf4f4f3, 0x161615),
                // Both need 4.5:1 on a dialog, the second even on a toned row.
                theme.dim,
                pick(0x9c9c9a, 0x6b6b68),
            ],
            solid: pick(0xf7f7f6, 0x171716),
            on_solid: pick(0x111112, 0xffffff),
            veil: pick(0xffffff, 0x000000),
            band: Some(Band::plain(dark)),
            on_light: [
                pick(0xffffff, 0x131312),
                pick(0xbfbfbd, 0x525250),
                pick(0x979795, 0x747471),
            ],
        }
    }

    fn themed(t: &Theme) -> Self {
        let ground = t.bg;
        // A theme file can call itself dark and not be.
        let dark = contrast(Color::WHITE, ground) >= contrast(Color::BLACK, ground);
        let end = if dark { Color::WHITE } else { Color::BLACK };
        let a = if dark { DARK } else { LIGHT };
        let (floor, strength) = if t.high_contrast { (7., 2.) } else { (4.5, 1.) };
        // A surface no ink can be read on together with the ground is not used.
        let near = |surface: Color| {
            if contrast(end, surface) >= floor {
                surface
            } else {
                ground
            }
        };
        let (raised, bar) = (near(t.raised), near(t.panel));
        let float = t.menu().unwrap_or(if dark { raised } else { ground });
        let notice = t.toast().unwrap_or(float);
        let field = t.field().unwrap_or(raised);
        let surfaces = [ground, raised, float, bar, field, notice, near(t.sidebar())];
        let home = Color::srgb(HOME[usize::from(dark)]);
        let band = (!t.high_contrast).then(|| Band::on(ground, home, dark));
        // On a middling ground a tone in the ink's colour would drown the ink.
        let deepest = t.hover.alpha(a.tone_hover * strength);
        let veil = if surfaces
            .into_iter()
            .chain(band.map(|band| band.hardest()))
            .all(|s| contrast(end, laid(s, deepest)) >= 4.5)
        {
            t.hover
        } else if dark {
            Color::BLACK
        } else {
            Color::WHITE
        };
        // The system's own colours are the user's choice, down to the last.
        let on = |floor: f32, colour: Color, grounds: &[Color]| {
            if t.system {
                colour
            } else {
                readable_at(floor, colour, dark, grounds)
            }
        };
        // Every tone by itself: rounding can put a fainter one a hair past a
        // stronger one.
        let toned = |alphas: &[f32]| -> Vec<Color> {
            let on = |&s: &Color| {
                alphas
                    .iter()
                    .map(move |a| laid(s, veil.alpha(a * strength)))
            };
            surfaces.iter().flat_map(on).collect()
        };
        let ink = on(floor, t.text, &surfaces);
        let ink = on(4.5, ink, &toned(&[a.hover, a.tone, a.tone_hover]));
        let ink2 = on(floor, t.dim, &surfaces);
        let ink2 = on(4.5, ink2, &toned(&[a.hover, a.tone]));
        let ink3 = if t.high_contrast {
            ink2
        } else {
            let ink3 = t.text3().unwrap_or(t.dim.mix(ground, 0.3));
            on(floor, ink3, &surfaces)
        };
        let on_light = band.map_or([ink, ink2, ink3], |band| {
            let worst = band.hardest();
            let grounds = [ground, worst, laid(worst, veil.alpha(a.tone))];
            // The next lyric uses ink2 for all three rows. Leave room on a
            // custom ground for the grain and for rounding both colours to bytes.
            let lyric_floor = if t.named { 4.5 } else { 4.7 };
            [
                on(4.5, ink, &grounds),
                on(lyric_floor, ink2, &grounds),
                on(if t.named { 4.5 } else { 3. }, ink3, &grounds),
            ]
        });
        // The label of a button goes by the button, not by the theme.
        let paper = contrast(Color::WHITE, t.solid) >= contrast(Color::BLACK, t.solid);
        Self {
            dark,
            ground,
            raised,
            field,
            float,
            notice,
            bar,
            no_cover: t.no_cover().unwrap_or(raised),
            inks: [ink, ink2, ink3],
            solid: t.solid,
            on_solid: if t.system {
                t.on_solid
            } else {
                readable_at(floor, t.on_solid, paper, &[t.solid])
            },
            veil,
            band,
            on_light,
        }
    }
}

/// A see-through colour on a solid one, mixed in sRGB as the window does it.
pub(crate) fn laid(ground: Color, veil: Color) -> Color {
    let (under, over) = (ground.premul_srgb(1.), veil.alpha(1.).premul_srgb(1.));
    let [r, g, b] = std::array::from_fn(|i| {
        let mixed = under[i] + (over[i] - under[i]) * veil.a;
        (mixed * 255.).round().clamp(0., 255.) as u8
    });
    Color::srgb_u8(r, g, b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use featherplay_store::{Accent, AccentColour, ColourTheme, Settings};

    #[test]
    fn the_side_panel_has_one_even_edge_and_casts_only_outwards() {
        for colour_theme in [
            ColourTheme::Default,
            ColourTheme::HighContrastDark,
            ColourTheme::HighContrastLight,
        ] {
            for dark in [true, false] {
                let settings = Settings {
                    colour_theme,
                    ..Settings::default()
                };
                let look = Look::new(&Theme::new(&settings, dark));
                let panel = look.side_panel().paint(rune::el());
                assert_eq!(panel.border_bottom_color(), None);
                let paint = panel.vis.cold.rare_get();
                if let Some(edge) = look.edge {
                    assert_eq!(panel.vis.border(), edge);
                    assert!(paint.is_none_or(|p| p.shadows.is_empty()));
                } else {
                    let paint = paint.unwrap();
                    assert!(paint.shadow_outside);
                    let [far, near] = &paint.shadows[..] else {
                        panic!("expected two shadows")
                    };
                    assert!(far.x < near.x && near.x < 0.);
                    assert!(
                        near.blur < far.blur && far.blur <= look.pop().shadows[0].unwrap().blur
                    );
                }
            }
        }
    }

    #[test]
    fn depth_keeps_the_corners_and_leaves_glass_clear() {
        for colour_theme in ColourTheme::ALL {
            let settings = Settings {
                colour_theme,
                ..Settings::default()
            };
            for dark in [true, false] {
                let look = Look::new(&Theme::new(&settings, dark));
                for depth in [
                    look.low(),
                    look.lift(),
                    look.pop(),
                    look.front(),
                    look.held(),
                ] {
                    let panel = depth.paint(rune::el().radius(16.));
                    assert_eq!(panel.vis.radius, 16.);
                    let paint = panel.vis.cold.rare_get();
                    if let Some(edge) = look.edge {
                        assert_eq!(panel.vis.border(), edge);
                        assert_eq!(panel.border_bottom_color(), None);
                        assert!(paint.is_none_or(|p| p.shadows.is_empty()));
                    } else {
                        let paint = paint.unwrap();
                        assert!(paint.shadow_outside);
                        assert_eq!(paint.shadows.len(), 2);
                        assert!(paint.shadows[0].blur > paint.shadows[1].blur);
                        assert_ne!(panel.vis.border(), panel.border_bottom_color().unwrap());
                    }
                }
            }
        }
    }

    fn check(look: &Look, high: bool, what: &str) {
        let dark = contrast(Color::WHITE, look.ground) >= contrast(Color::BLACK, look.ground);
        let paint = if dark {
            Color::WHITE.alpha(0.07)
        } else {
            Color::BLACK.alpha(0.08)
        };
        assert_eq!(look.still, paint, "{what}");
        assert_eq!(look.edge.is_some(), high, "{what}");
        let floor = if high { 7. } else { 4.5 };
        let surfaces = [
            look.ground,
            look.raised,
            look.float,
            look.bar,
            look.field,
            look.notice,
            look.dialog,
        ];
        let expect = |floor: f32, name: &str, ink: Color, ground: Color| {
            let found = contrast(ink, ground);
            assert!(
                found >= floor,
                "{what}: {name} has {found}:1, {ink:?} on {ground:?}"
            );
        };
        for ground in surfaces {
            expect(floor, "ink", look.ink, ground);
            expect(floor, "ink2", look.ink2, ground);
            expect(floor, "ink3", look.ink3, ground);
            expect(3., "red", look.red, ground);
            expect(3., "accent", look.accent, ground);
            for tone in [look.hover, look.tone, look.tone_hover] {
                expect(4.5, "ink on a tone", look.ink, laid(ground, tone));
            }
            for tone in [look.hover, look.tone] {
                expect(4.5, "ink2 on a tone", look.ink2, laid(ground, tone));
            }
        }
        for front in [true, false] {
            let (ground, ink) = look.selection().pick(front);
            expect(4.5, "selected text", ink.unwrap_or(look.ink), ground);
        }
        for ground in [look.ground, look.raised, look.field] {
            expect(3., "field edge", laid(ground, look.field_edge), ground);
        }
        let turn = &look.switch;
        for ground in surfaces {
            expect(3., "a switch", laid(ground, turn.edge), ground);
            for off in [turn.off, turn.over].map(|off| laid(ground, off)) {
                for knob in turn.knob.ink {
                    let ring = contrast(knob, laid(off, turn.knob.ring));
                    let found = contrast(knob, off).max(ring);
                    assert!(
                        found >= 3.,
                        "{what}: the knob of one that is off, {found}:1"
                    );
                }
            }
            for on in turn.on {
                let on = turn.rim.map_or(on, |rim| laid(on, rim));
                expect(3., "a switch that is on", on, ground);
            }
        }
        for (on, knob) in turn.on.iter().zip(turn.knob_on.ink) {
            expect(3., "the knob of one that is on", knob, *on);
        }
        let of = &look.answers;
        for ground in surfaces {
            expect(3., "answers", laid(ground, of.edge), ground);
            let under = laid(ground, of.ground);
            expect(4.5, "the name of an answer", look.ink2, under);
            for knob in of.knob.ink {
                // A light one on a light ground has a line round it.
                let ring = contrast(laid(under, of.knob.ring), under);
                let found = contrast(knob, under).max(ring);
                assert!(found >= 3., "{what}: the chosen answer, {found}:1");
            }
            let faded = laid(ground, of.ground.alpha(of.ground.a * FADED));
            let faded = laid(faded, of.knob_faded);
            expect(3., "the chosen answer, faded", of.ink_faded, faded);
        }
        for knob in of.knob.ink {
            expect(floor, "the name of the chosen answer", of.ink, knob);
        }
        expect(floor, "on solid", look.on_solid, look.solid);
        expect(floor, "on ink", look.on_ink, look.ink);
        let l = &look.light;
        let worst = l.band.map_or(look.ground, |band| band.hardest());
        expect(4.5, "ink on the light", l.ink, laid(worst, look.tone));
        expect(4.5, "ink2 on the light", l.ink2, laid(worst, look.tone));
        expect(3., "ink3 on the light", l.ink3, worst);
        expect(3., "red on the light", look.red, worst);
        expect(3., "accent on the light", look.accent, worst);
    }

    #[test]
    fn mocha_keeps_the_third_ink_on_a_selected_or_toned_menu_row() {
        let settings = Settings {
            colour_theme: ColourTheme::CatppuccinMocha,
            ..Settings::default()
        };
        let theme = Theme::new(&settings, true);
        let look = Look::new(&theme);
        for veil in [theme.selected(), look.tone] {
            assert!(contrast(look.ink3, laid(look.float, veil)) >= 4.5);
        }
    }

    #[test]
    fn every_theme_and_accent_can_be_read() {
        for colour_theme in ColourTheme::ALL {
            for accent in Accent::ALL {
                for dark in [true, false] {
                    for theme_accent in [true, false] {
                        for cover in [None, Some(0xfff3b0), Some(0x0a0a0b), Some(0xff1744)] {
                            let settings = Settings {
                                colour_theme,
                                accent,
                                theme_accent,
                                custom_accent: AccentColour(if dark { 0x010101 } else { 0xfefefe }),
                                ..Settings::default()
                            };
                            let mut theme = Theme::new(&settings, dark);
                            if let Some(cover) = cover {
                                theme = theme.with_cover(&settings, Color::srgb(cover));
                            }
                            check(
                                &Look::new(&theme),
                                colour_theme.high_contrast(),
                                &format!("{colour_theme:?} {accent:?} {cover:06x?} {dark}"),
                            );
                        }
                    }
                }
            }
        }
    }

    /// A theme file can hold any colours. Whatever it says, the text is there.
    #[test]
    fn a_theme_file_cannot_make_the_text_unreadable() {
        // Enough different colours for the job, and the same every time.
        let mut seed = 0x2545_f491_u32;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            Color::srgb(seed >> 8)
        };
        // Start from a file, so the field and menu follow the random grounds
        // below instead of staying fixed at Nord's built-in dark colours.
        super::super::theme::use_text("random", "extends = 'nord'\ndark = true");
        let settings = Settings {
            colour_theme: ColourTheme::Custom,
            custom_theme: Some("random".into()),
            ..Settings::default()
        };
        let mut theme = Theme::new(&settings, true);
        for i in 0..4000 {
            theme.dark = i % 2 == 0;
            theme.bg = if i % 8 == 0 {
                // The grounds that leave the least room either way.
                Color::from_oklab([0.52 + i as f32 / 4000. * 0.1, 0., 0., 1.])
            } else {
                next()
            };
            (theme.panel, theme.raised) = (next(), next());
            (theme.text, theme.dim, theme.playback) = (next(), next(), next());
            (theme.solid, theme.on_solid) = (next(), next());
            theme.hover = next().alpha(0.09);
            check(&Look::new(&theme), false, &format!("file {i}: {theme:?}"));
        }
    }

    /// The seven that the other colours do not stand for, apart from `ok`, in which
    /// nothing is drawn.
    #[test]
    fn every_colour_that_a_file_sets_is_drawn() {
        let settings = Settings {
            colour_theme: ColourTheme::Custom,
            custom_theme: Some("own".into()),
            ..Settings::default()
        };
        let file = "extends = 'nord'\nsidebar = '#0D1117'\nmenu = '#101820'\n\
                    toast = '#203040'\nfield = '#0A0F14'\ncover-empty = '#334455'\n\
                    text3 = '#C0FFEE'\nok = '#00FF00'";
        super::super::theme::use_text("own", file);
        let theme = Theme::new(&settings, false);
        let look = Look::new(&theme);
        for (drawn, set) in [
            (theme.sidebar(), 0x0D1117),
            (look.float, 0x101820),
            (look.notice, 0x203040),
            (look.field, 0x0A0F14),
            (look.no_cover, 0x334455),
            (look.ink3, 0xC0FFEE),
        ] {
            assert_eq!(drawn, Color::srgb(set));
        }
        check(&look, false, "own");
        // Without them the theme that it extends looks as it does by itself.
        super::super::theme::use_text("own", "extends = 'nord'");
        let nord = Settings {
            colour_theme: ColourTheme::Nord,
            ..Settings::default()
        };
        let [own, nord] =
            [&settings, &nord].map(|s| format!("{:?}", Look::new(&Theme::new(s, true))));
        assert_eq!(own, nord);
    }

    #[test]
    fn the_systems_high_contrast_is_taken_as_it_is() {
        let mut theme = Theme::new(&Settings::default(), true);
        let colors = rune::SystemContrast {
            window: Color::srgb(0x202020),
            text: Color::srgb(0xffd700),
            link: Color::srgb(0x75e9fc),
            highlight: Color::srgb(0x8ee3f0),
            highlight_text: Color::srgb(0x263b50),
            disabled: Color::srgb(0x808080),
            button: Color::srgb(0x202020),
            button_text: Color::srgb(0xffd700),
        };
        crate::appearance::force_colors(&mut theme, colors);
        let look = Look::new(&theme);
        for surface in [look.ground, look.raised, look.float, look.bar] {
            assert_eq!(surface, colors.window);
        }
        for ink in [look.ink, look.ink2, look.ink3, look.light.ink2] {
            assert_eq!(ink, colors.text);
        }
        assert_eq!((look.solid, look.on_solid), (theme.solid, theme.on_solid));
        assert!(look.edge.is_some() && look.light.band.is_none());
    }

    /// The design's colours are only right as long as nobody adjusts them.
    #[test]
    fn the_default_looks_are_the_colours_of_the_design() {
        for (dark, inks, on_light) in [
            (
                true,
                [0xf4f4f3, 0xb8b8b6, 0x9c9c9a],
                [0xffffff, 0xbfbfbd, 0x979795],
            ),
            (
                false,
                [0x161615, 0x575755, 0x6b6b68],
                [0x131312, 0x525250, 0x747471],
            ),
        ] {
            let look = Look::new(&Theme::new(&Settings::default(), dark));
            assert_eq!([look.ink, look.ink2, look.ink3], inks.map(Color::srgb));
            let l = look.light;
            assert_eq!([l.ink, l.ink2, l.ink3], on_light.map(Color::srgb));
            assert_eq!(look.ground, Color::srgb(PAGE[usize::from(dark)]));
            assert_eq!(look.ground, Theme::new(&Settings::default(), dark).bg);
            let red = if dark { 0xff3b55 } else { 0xcc1036 };
            assert_eq!(
                (look.red, look.accent),
                (Color::srgb(red), Color::srgb(red))
            );
        }
    }
}
