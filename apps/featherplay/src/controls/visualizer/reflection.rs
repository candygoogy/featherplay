//! In full screen the sound travels from the seek line to the cover.
//! The top of each bar follows the note. Its shorter reflection holds the peak.

use super::*;
use crate::{lyrics, song};
use rune::shape::Gradient;

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + t * (b - a)
}

#[derive(Clone, Copy)]
pub(super) struct Place {
    origin: f32,
    pub(super) size: [f32; 2],
    bar: [f32; 3],
    pub(super) away: bool,
    destination: [f32; 4],
    mirror: bool,
    colour: Color,
    light: Option<Color>,
    plain: bool,
}

pub(super) fn place(s: &State, cx: &Cx<State>, p: &Places, foot: f32, away: bool) -> Option<Place> {
    let running = s.controls.visualizer.running.as_ref();
    let drawing = running.and_then(|r| r.page.as_deref());
    if !lyrics::immersive(s) && drawing.is_none_or(Drawing::home) {
        return None;
    }
    let (w, h) = cx.window_size();
    let plain = s.theme.high_contrast || s.theme.system;
    let alone = lyrics::karaoke(s);
    let words = lyrics::showing(s);
    let m = song::measures(s, [w, h])[usize::from(words)][0];
    let [x, _, side] = m.cover;
    let small = p.class == Class::Narrow;
    let scale = (h / 800.).clamp(0.8, 1.7);
    let room = (h - m.title[1] - if words { 104. } else { 162. }).max(0.);
    let width = m.words.w - 2. * m.words.pads[0];
    // Both destinations are measured in the song's columns.
    let destination = if small || (words && !alone && room < 86.) {
        [w * 0.5, w - 64., 22., 17.]
    } else if alone {
        [w * 0.5, width.min(w * 0.78), 81. * scale, 60. * scale]
    } else if !words {
        [
            w * 0.5,
            (side * 1.8).min(w * 0.72),
            (room * 0.53).max(42.).min(0.21 * h),
            (room * 0.34).clamp(27., 95. * scale),
        ]
    } else {
        [
            x + side * 0.5,
            side,
            (room * 0.65).min(room - 64. * scale).max(40.),
            (room * 0.34).min(62. * scale),
        ]
    };
    let light = s.song.glow();
    let ink = s.look.light.ink;
    let colour = if plain {
        ink
    } else if s.theme.themed {
        s.look.accent
    } else {
        let source = if s.theme.dark {
            light.unwrap_or(ink)
        } else {
            s.song.inks().map_or(ink, |i| i.soft)
        };
        let [_, a, b, _] = source.to_oklab();
        let (l, c) = if s.theme.dark {
            (0.735, 1.12)
        } else {
            (0.46, 2.1)
        };
        Color::from_oklab_mapped([l, a * c, b * c, 1.])
    };
    // Bound the trip, including the glow, in window pixels. Rounding the
    // left edge in points instead would move the right edge at 150 %.
    let gap = ((w - p.width) * 0.5).floor();
    let pixels = cx.env().scale;
    let [center, span, rise, height] = destination;
    let start = gap + p.line.0;
    let left = (center - span).min(start - 0.5 * p.line.1) - 6.;
    let right = (center + span * 0.68).max(start + p.line.1 * 1.18) + 6.;
    let (left, right) = if alone {
        (0., w)
    } else {
        (left.max(0.), right.min(w))
    };
    let left = (left * pixels).floor() / pixels;
    let right = (right * pixels).ceil() / pixels;
    let tall = ((h * 0.39).clamp(204., 650.) * pixels).ceil() / pixels;
    Some(Place {
        origin: left - gap,
        size: [right - left, tall],
        bar: [p.line.0, foot, p.class.foot()],
        away,
        destination: [center - gap, span, rise, height],
        mirror: alone,
        colour,
        light,
        plain,
    })
}

impl Place {
    pub(super) fn bar_origin(self, height: f32) -> [f32; 2] {
        let [x, y, foot] = self.bar;
        [x - self.origin, self.size[1] - foot + y - height]
    }

    pub(super) fn canvas(self, live: &LiveShape) -> El {
        let [w, h] = self.size;
        canvas_live(live)
            .key("bar-visualizer")
            .absolute(self.origin, self.bar[2] - h)
            .size(w, h)
            .inert()
            .a11y_hidden()
    }
}

pub(super) struct Drawing {
    pub(super) card: Live<f32>,
    pub(super) travel: Motion,
    last: Option<[f32; 4]>,
    dye: Option<Color>,
    heights: [f32; 128],
    sound: f32,
    wave: [f32; 144],
    low: f32,
}

impl Default for Drawing {
    fn default() -> Self {
        Self {
            card: Live::new(1.),
            travel: Motion::paced(speed::EXPAND, speed::EXPAND),
            last: None,
            dye: None,
            heights: [0.; 128],
            sound: 0.,
            wave: [0.; 144],
            low: 0.,
        }
    }
}

fn sample(values: &[f32], u: f32) -> f32 {
    let p = u.clamp(0., 1.) * (values.len() - 1) as f32;
    let i = p as usize;
    mix(values[i], values[(i + 1).min(values.len() - 1)], p.fract())
}

fn low_pass(v: &[f32], u: f32) -> f32 {
    let d = 1. / v.len() as f32;
    (sample(v, u - 2. * d)
        + 4. * sample(v, u - d)
        + 6. * sample(v, u)
        + 4. * sample(v, u + d)
        + sample(v, u + 2. * d))
        / 16.
}

impl Drawing {
    pub(super) fn home(&self) -> bool {
        self.travel.value() == 0.
    }

    pub(super) fn resting(&self) -> bool {
        !self.travel.moving() && self.sound == 0.
    }

    pub(super) fn follow(&mut self, p: Place, sound: Sound, active: bool) {
        self.card
            .set(1. - smooth((self.travel.value() - 0.045) / 0.38));
        // Let the held peaks come down first, then lose the resting line.
        self.sound = (self.sound + if active { 0.35 } else { -0.12 }).clamp(0., 1.);
        let energy = match sound {
            Sound::Bars(scope) => {
                // Most of the attack comes straight from this frame's FFT.
                // Keep some of the slow fall so adjacent beats still join.
                for (i, (&level, out)) in scope.levels().iter().zip(&mut self.heights).enumerate() {
                    let fresh = scope.bands().get(i).copied().unwrap_or_default();
                    let v = mix(level, fresh, 0.68);
                    *out = mix(*out, v, if v > *out { 0.61 } else { 0.33 });
                    if *out < 0.002 {
                        *out = 0.;
                    }
                }
                ((scope.bass() - 0.25) / 0.65).clamp(0., 1.).powi(3)
            }
            Sound::Line(line) if !line.points.is_empty() => {
                let mut low = 0.;
                for i in 0..self.wave.len() {
                    let u = i as f32 / (self.wave.len() - 1) as f32;
                    let v = sample(&line.points, u);
                    self.wave[i] = mix(self.wave[i], v, 0.23);
                    low += self.wave[i].abs();
                }
                ((low - 4.) / 30.).clamp(0., 1.)
            }
            Sound::Line(_) => 0.,
        };
        self.low = mix(self.low, energy, 0.32);
        let dest = self.last.get_or_insert(p.destination);
        for (now, to) in dest.iter_mut().zip(p.destination) {
            *now = if (*now - to).abs() < 0.1 {
                to
            } else {
                mix(*now, to, 0.24)
            };
        }
        let colour = self.dye.get_or_insert(p.colour);
        *colour = colour.mix(p.colour, 0.23);
    }

    pub(super) fn draw(
        &self,
        shape: Shape,
        p: Place,
        area: Area,
        mut ink: Ink,
        sound: Sound,
    ) -> Shape {
        let h = p.size[1];
        if self.home() {
            return sound.bar(shape, area, ink);
        }
        let k = self.travel.value();
        ink.stands *= mix(1., self.sound, k);
        if ink.stands == 0. {
            return shape;
        }
        let [x, top] = area.origin;
        let y = top + area.height;
        let [center, span, rise, height] = self.last.unwrap_or(p.destination);
        let colour = self.dye.unwrap_or(p.colour);
        let center = center - p.origin;
        let spread = smooth((k - 0.32) / 0.68);
        let width = mix(area.span, span, spread);
        let left = mix(x, center - span * 0.5, spread);
        let (lift, start) = match sound {
            Sound::Line(_) => (area.height * 0.5, area.height - 2.),
            Sound::Bars(_) => (0., area.rise()),
        };
        // Cross under the last line of words, then rise beside it.
        let under = !p.mirror && center < x + area.span * 0.5 - 1.;
        let climb = if under { k * k * k } else { k };
        let axis = mix(y - lift, h - rise, climb) + 10. * (k * (1. - k) * 4.);
        let high = mix(start, height, k) * ink.stands;
        let share = (ink.to / area.span).clamp(0., 1.);
        let pen = Pen {
            left,
            width,
            axis,
            high,
            k,
            share,
            ink,
            area,
            colour,
            mirror: p.mirror,
            plain: p.plain,
        };
        let mut shape = shape;
        if let Some(light) = p.light.filter(|_| self.low > 0.015) {
            let at = if p.mirror { 0.5 } else { 0.32 };
            let c = left + width * at;
            let rx = width * if p.mirror { 0.68 } else { 0.82 };
            let ry = (height * 2.1).min(rise * 1.35);
            let tint = if light.a > 0.6 { light } else { colour };
            let intensity = light.a * ink.stands * self.low * k * 0.32;
            let stops =
                [0., 0.22, 0.5, 0.75, 1.].map(|u| (u, tint.alpha(intensity * (1. - smooth(u)))));
            shape = shape.rect_gradient(
                [c - rx, axis - ry, 2. * rx, 2. * ry],
                Gradient::radial([c, axis], [rx, ry], stops),
            );
        }
        match sound {
            Sound::Bars(scope) => pen.columns(
                shape,
                scope.levels(),
                &self.heights[..scope.levels().len()],
                scope.peaks(),
            ),
            Sound::Line(line) => pen.string(shape, &self.wave, line),
        }
    }
}

struct Pen {
    left: f32,
    width: f32,
    axis: f32,
    high: f32,
    k: f32,
    share: f32,
    ink: Ink,
    area: Area,
    colour: Color,
    mirror: bool,
    plain: bool,
}

impl Pen {
    fn distance(&self, u: f32) -> f32 {
        if self.mirror { (2. * u - 1.).abs() } else { u }
    }

    fn ink_at(&self, u: f32, loud: f32, half: f32) -> Color {
        let d = self.distance(u);
        let edge = if self.mirror { 1. - d } else { u.min(1. - u) };
        let before = smooth(0.5 + (self.share - d) * 5.);
        let shown = 0.56 + 0.44 * smooth(edge / 0.115);
        let near = (1. - ((self.share - d).abs() / 0.052).min(1.)).powi(2);
        let heat = 0.035 + 0.38 * before + 0.35 * near;
        let colour = self.colour.mix(self.ink.lit, heat.min(1.));
        let strength = if self.plain {
            0.52 + 0.48 * before
        } else {
            (0.59 + 0.29 * before + 0.12 * near) * shown
        };
        let colour = colour.alpha(strength * self.ink.stands * (0.6 + 0.4 * loud));
        if self.k == 1. {
            return colour;
        }
        let x = u * self.area.span;
        let start = self.ink.at(x, loud, self.area.shows(x, half));
        start.mix(colour, smooth((self.k - 0.21) / 0.52))
    }

    fn columns(&self, mut shape: Shape, levels: &[f32], heights: &[f32], peaks: &[f32]) -> Shape {
        let n = heights.len();
        let pitch = self.width / n as f32;
        let bar = mix((pitch * 0.5).max(3.), (pitch * 0.53).clamp(2., 4.3), self.k);
        let y = self.axis;
        for (i, &level) in levels.iter().enumerate() {
            let u = (i as f32 + 0.5) / n as f32;
            let d = self.distance(u);
            let fade = if self.mirror {
                smooth((1. - d) / 0.35)
            } else {
                smooth(u.min(1. - u) / 0.17)
            };
            let response = |bands: &[f32]| {
                let v = low_pass(bands, d);
                // Leave a slope at zero so a soft note can clear the baseline.
                let level = v * v + 0.48 * v * (1. - v).powi(2);
                (level * (1. + d * 0.95)).min(1.) * (0.18 + 0.82 * fade)
            };
            let live = response(heights);
            let held = response(peaks);
            let top = mix(level, live, self.k) * self.high;
            let under = held * self.high * 0.36 * self.k;
            let loud = mix((level / LOUD).min(1.), (live * 3.5).min(1.), self.k);
            let ink = self.ink_at(u, loud, bar * 0.5);
            if ink.a < 0.003 {
                continue;
            }
            let x = self.left + i as f32 * pitch + (pitch - bar) * 0.5;
            let above = top.max(2. - self.k);
            let below = under.max(self.k);
            shape = shape.rounded_rect([x, y - above, bar, above + below], bar * 0.5, ink);
        }
        self.mark(shape, |_| y)
    }

    fn mark(&self, mut shape: Shape, at: impl Fn(f32) -> f32) -> Shape {
        let alpha = smooth((self.k - 0.35) / 0.5) * self.ink.stands;
        let r = (self.width / 120.).clamp(3.2, 4.2);
        for side in 0..if self.mirror { 2 } else { 1 } {
            let u = if self.mirror {
                0.5 + if side == 0 { -0.5 } else { 0.5 } * self.share
            } else {
                self.share
            };
            let x = self.left + self.width * u;
            let y = at(u);
            shape =
                shape.rounded_rect([x - r, y - r, 2. * r, 2. * r], r, self.ink.lit.alpha(alpha));
        }
        shape
    }

    fn string(&self, mut shape: Shape, wave: &[f32], line: &Thread) -> Shape {
        if line.points.is_empty() {
            return shape;
        }
        let y = |u: f32| {
            let d = if self.mirror {
                // Ease into the mirror with a horizontal tangent. Outside
                // the innermost twelfth, leave the time scale alone.
                let d = self.distance(u);
                let t = (12. * d).min(1.);
                d * t * (2. - t)
            } else {
                u
            };
            let broad = (-4..=4)
                .map(|i: i32| sample(wave, d + i as f32 * 0.018) * (5 - i.abs()) as f32)
                .sum::<f32>()
                / 25.;
            let end = smooth(u.min(1. - u) / 0.21);
            // Lift very soft notes without flattening the larger crests.
            let gain = 1.35 + 3.9 / (1. + (broad / 0.036).powi(2));
            let start = sample(&line.points, u) * 0.5 * self.area.swings(u * self.area.span);
            self.axis - self.high * mix(start, broad * gain * end, self.k)
        };
        let mut n = (self.width / 10.).round().clamp(36., 74.) as usize;
        if self.mirror {
            // One horizontal segment straddles the middle.
            n |= 1;
        }
        let mut point = [self.left, y(0.)];
        for i in 1..=n {
            let u = i as f32 / n as f32;
            let t = (i as f32 - 0.5) / n as f32;
            let ink = self.ink_at(t, line.loud, self.area.span * 0.5 / n as f32);
            let next = [self.left + self.width * u, y(u)];
            shape = shape.segment(point, next, 2., LineCap::Butt, ink);
            point = next;
        }
        self.mark(shape, y)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{AREA, INK};
    use super::*;
    use rune::shape::Op;

    fn mirrored() -> Pen {
        Pen {
            area: AREA,
            ink: INK,
            share: 0.5,
            width: AREA.span,
            left: 0.,
            axis: 70.,
            high: 60.,
            k: 1.,
            colour: Color::BLACK,
            mirror: true,
            plain: false,
        }
    }

    #[test]
    fn over_the_words_alone_the_bass_is_in_the_middle_and_both_sides_are_one() {
        let pen = mirrored();
        let mut levels = [0.; 80];
        levels[0] = 1.;
        let shape = pen.columns(Shape::new(), &levels, &levels, &levels);
        let mut bass = Vec::new();
        let mut dots = Vec::new();
        for op in &shape.ops {
            let Op::Rect {
                rect: [x, y, width, height],
                color,
                ..
            } = *op
            else {
                unreachable!()
            };
            let from = x + width * 0.5 - pen.width * 0.5;
            if color == INK.lit {
                dots.push(from);
            } else if height > STUB {
                bass.push(from);
                assert!(y + height > pen.axis + 2.);
            }
        }
        assert_eq!(bass.len(), 2);
        assert!((bass[0] + bass[1]).abs() < 0.01 && bass[0].abs() < 10.);
        assert_eq!(dots, [-120., 120.]);
        assert_eq!(pen.ink_at(0.125, 1., 1.), pen.ink_at(0.875, 1., 1.));
        assert!(pen.ink_at(0.375, 1., 1.).a > pen.ink_at(0.125, 1., 1.).a);
    }

    #[test]
    fn a_mirrored_line_turns_level_at_the_middle() {
        let pen = mirrored();
        let wave: Vec<_> = (0..64).map(|i| i as f32 / 64.).collect();
        let line = Thread {
            points: wave.clone(),
            loud: 1.,
        };
        let shape = pen.string(Shape::new(), &wave, &line);
        let middle = pen.width * 0.5;
        let mut crossed = false;
        for op in &shape.ops {
            if let Op::Segment { a, b, .. } = op
                && a[0] < middle
                && b[0] > middle
            {
                assert!((a[1] - b[1]).abs() < 0.001);
                crossed = true;
            }
        }
        assert!(crossed);
    }

    #[test]
    fn soft_notes_clear_the_line_and_silence_releases_the_frame_wake() {
        let pen = mirrored();
        let soft = [0.08; 80];
        let shape = pen.columns(Shape::new(), &soft, &soft, &soft);
        assert!(matches!(shape.ops[40], Op::Rect {rect: [_, top, ..],..} if top < pen.axis - STUB));
        let p = Place {
            origin: 0.,
            size: [480., 240.],
            bar: [0., 69., 110.],
            away: true,
            destination: [240., 480., 80., 60.],
            mirror: true,
            colour: Color::WHITE,
            light: Some(Color::WHITE),
            plain: false,
        };
        let mut drawing = Drawing::default();
        drawing.travel.jump(true);
        let mut line = Thread::default();
        line.follow(&soft, FRAME as f32);
        drawing.follow(p, Sound::Line(&line), true);
        assert!(!drawing.resting());
        for _ in 0..40 {
            line.follow(&[0.; 80], FRAME as f32);
            drawing.follow(p, Sound::Line(&line), false);
        }
        assert!(drawing.resting());
        assert!(
            drawing
                .draw(Shape::new(), p, AREA, INK, Sound::Line(&line))
                .ops
                .is_empty()
        );
    }

    #[cfg(feature = "probe")]
    #[test]
    fn silent_playback_releases_the_frame_wake_with_controls_hidden_and_focused() {
        use rune::{Key, tooling::HeadlessScopeGuard};
        let _scope = HeadlessScopeGuard::enter();
        for mode in [BarVisualizer::Line, BarVisualizer::Blocks] {
            let mut s = crate::probe::start("still-now-playing", true).unwrap();
            let player = s.player.as_mut().unwrap();
            player.audible = true;
            // An unknown duration leaves the seek bar without its own pixel timer.
            player.current.as_mut().unwrap().duration = None;
            s.settings.bar_visualizer = mode;
            let mut rt = crate::probe::mount(s, (1280., 677.));
            crate::probe::press(&mut rt, Key::Function(11));
            for away in [true, false] {
                if !away {
                    crate::probe::press(&mut rt, Key::Tab);
                    assert_eq!(rt.presented_focus_key(), Some("lyrics-immersive"));
                }
                // A cover that lands later would wake the window too.
                rt.frame(0.);
                let covers = |rt: &rune::Runtime<State>| crate::art::perf_ready(&rt.state);
                crate::browse::tests::wait_for(&mut rt, "covers", covers);
                for _ in 0..110 {
                    rt.frame(0.04);
                }
                // Start a whole playback second so a clock tick cannot look like a frame.
                rt.update(|s, _| {
                    let mut player = s.player.clone().unwrap();
                    player.position = std::time::Duration::ZERO;
                    s.event(featherplay_controller::controller::UiEvent::Player(player));
                });
                rt.frame(0.04);
                let v = &rt.state.controls.visualizer;
                assert_eq!(v.page.get().unwrap().away, away);
                let running = v.running.as_ref().unwrap();
                assert!(running.taps);
                assert_eq!(running.canvas.get().ops.is_empty(), away);
                let wake = rt.next_wake().unwrap().as_secs_f64();
                assert!(
                    wake > 0.9 && wake <= 1.01,
                    "{mode:?}, away {away}, wake {wake}"
                );
            }
        }
    }
}
