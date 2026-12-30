use std::path::Path;

use super::{FIRST, Motion, REST, Swell, Tick, speed};

/// Steps one movement a frame at a time.
#[derive(Default)]
struct Clock {
    motion: Motion,
    now: f64,
    frame: u64,
}

impl Clock {
    fn frame(&mut self, open: bool, dt: f64) -> f32 {
        self.now += dt;
        self.frame += 1;
        self.poll(open);
        self.motion.value()
    }

    fn poll(&mut self, open: bool) {
        let (now, frame) = (self.now, self.frame);
        self.motion.step(open, Tick { now, frame });
    }
}

#[test]
fn a_late_first_frame_shows_one_small_step_and_later_ones_keep_time() {
    let mut prompt = Clock::default();
    prompt.frame(true, 0.);
    let small = prompt.frame(true, FIRST);
    for late in [0.1, 0.25] {
        let mut c = Clock::default();
        c.frame(true, 0.);
        // Rune can poll a long frame in several steps.
        c.now += late / 2.;
        c.frame += 1;
        c.poll(true);
        c.now += late / 2.;
        c.poll(true);
        assert!((c.motion.value() - small).abs() < 1e-5, "{late}: ate it");
        let mut even = prompt.motion.value();
        let mut steady = Clock { ..prompt };
        for _ in 0..(late * 1000.) as usize {
            even = steady.frame(true, 0.001);
        }
        assert!(
            (c.frame(true, late) - even).abs() < 1e-3,
            "{late}: fell behind"
        );
        prompt.motion = Motion::default();
        prompt.frame(true, 0.);
        prompt.frame(true, FIRST);
    }
}

/// A covered or hidden window only polls, without a frame. What set off before
/// or then arrives all the same, and asks for no more polls.
#[test]
fn a_movement_arrives_while_nothing_is_drawn() {
    for set_off in [0, 7] {
        let (mut motion, mut swell) = (Motion::default(), Swell::default());
        let mut step = |poll: u32, frame| {
            let now = f64::from(poll) / 60.;
            motion.step(true, Tick { now, frame });
            swell.step(true, speed::MOVE, Tick { now, frame }, true);
            [motion.value(), swell.value()]
        };
        step(0, set_off);
        let mut last = [0.; 2];
        for poll in 1..=60 {
            // It is seen for a moment on its way.
            let at = step(poll, if poll == 6 { 9 } else { 0 });
            assert!(at[0] >= last[0] && at[1] >= last[1], "back at {poll}");
            last = at;
        }
        assert_eq!(last, [1.; 2], "set off in {set_off}");
        assert!(!motion.moving() && !swell.moving());
    }
}

/// Thousands of changes of mind at random moments, with random frames. The
/// sequence is fixed, so a failure comes back.
#[test]
fn a_movement_never_jumps_overshoots_or_outlives_its_deadline() {
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    let mut random = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 11) as f64 / (1u64 << 53) as f64
    };
    let mut c = Clock::default();
    let mut open = false;
    for turn in 0..5_000 {
        open = !open;
        let before = c.motion;
        c.frame(open, random() * 0.05);
        assert_eq!(c.motion.value, before.value, "{turn}: moved on turning");
        assert_eq!(c.motion.speed, before.speed, "{turn}: lost its speed");
        let until = if random() < 0.1 { 1. } else { random() * 0.4 };
        let (mut spent, mut first) = (0., true);
        while spent < until {
            let dt = match random() {
                r if r < 0.02 => 0.25,
                r if r < 0.05 => 0.1,
                r => 0.001 + r * 0.03,
            };
            let last = c.motion;
            c.frame(open, dt);
            let moved = if first { dt.min(FIRST) } else { dt };
            spent += moved;
            first = false;
            let (value, speed) = (c.motion.value, c.motion.speed);
            assert!((0. ..=1.).contains(&value), "{turn}: went to {value}");
            // No faster than the spring from end to end, within its rounding.
            let step = (value - last.value).abs();
            assert!(
                f64::from(step) <= 7.5 * moved + 1e-3,
                "{turn}: jumped {step}"
            );
            let push = (speed - last.speed).abs();
            assert!(
                f64::from(push) <= 700. * moved + 0.05,
                "{turn}: kicked {push}"
            );
            if spent >= REST {
                assert!(!c.motion.moving(), "{turn}: outlived its deadline");
                assert_eq!(c.motion.open(), open);
            }
        }
    }
}

/// Whether all that `fn name` gives back is empty or passed through `still`.
fn ends_still(text: &str, name: &str) -> bool {
    let Some((_, body)) = text.split_once(&format!("\nfn {name}(")) else {
        return false;
    };
    let body = &body[..body.find("\n}\n").unwrap_or(body.len())];
    let still = |value: &str| {
        let path = value
            .trim_start_matches("crate::")
            .trim_start_matches("ui::");
        path.starts_with("motion::still(")
    };
    let early = body
        .match_indices("return ")
        .all(|(i, _)| body[i + 7..].starts_with("el();") || still(&body[i + 7..]));
    let last = body.lines().rfind(|line| {
        line.strip_prefix("    ")
            .is_some_and(|l| l.starts_with(|c: char| c.is_alphabetic()))
    });
    early && last.is_some_and(|line| still(line.trim()))
}

fn sources(dir: &Path, into: &mut Vec<(String, String)>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, into);
        } else if path.extension().is_some_and(|e| e == "rs") {
            let text = std::fs::read_to_string(&path).unwrap().replace('\r', "");
            into.push((path.display().to_string().replace('\\', "/"), text));
        }
    }
}

/// Keep the exceptions local and single-use. The strip's preview and the
/// panel's zoom follow the music. Neither is a speed for a new button.
fn unnamed(file: &str, text: &str) -> Option<String> {
    let mut code: String = text
        .lines()
        .map(|line| line.split("//").next().unwrap())
        .flat_map(str::split_whitespace)
        .collect();
    let allowed: &[&str] = match file {
        "lyrics/motion.rs" => &[
            "Easing::cubic(0.42,0.,0.18,1.)",
            "Curve::tween(TIMEasf32,LYRIC)",
        ],
        "lyrics/page/single.rs" => &["Easing::cubic(0.35,0.,0.15,1.)"],
        "lyrics/page/layer.rs" => &[
            "Easing::EASE_OUT",
            "Easing::EASE_OUT",
            "Easing::Linear",
            "Easing::Linear",
            "((clock-self.bars.0-400.)/300.).clamp(0.,1.)",
        ],
        "lyrics/page/sets.rs" => &["(-u).exp()"],
        "ui/parts/slide.rs" => &["Easing::LINEAR"],
        "controls/visualizer.rs" => &["(-9.*elapsed).exp()"],
        "messages/moves.rs" => &["(-t).exp()"],
        "stage/tests.rs" => &["(-way).exp()"],
        "ui/parts/opening.rs" => &["Motion::paced(there,back)"],
        "shell/rise.rs" => &["Motion::paced(pace,pace)"],
        "scene.rs"
        | "mini/moves.rs"
        | "lyrics/page/mod.rs"
        | "lyrics/page/preview.rs"
        | "lyrics/page/tests.rs" => &["Motion::default()"],
        // Existing knob, press, pane and pop-up curves and the crossfade clock.
        "ui/motion.rs" => &[
            "Easing::cubic(0.23,1.,0.32,1.)",
            "Easing::cubic(0.32,0.72,0.,1.)",
            "Curve::linear(0.1)",
            "Curve::tween(0.14,EASE_OUT)",
            "Curve::tween(0.1,EASE_OUT)",
            "Spring::new(0.24,0.25)",
            "Spring::from_omega_zeta(60.,1.)",
            "Curve::tween(0.1,Easing::cubic(0.25,0.1,0.25,1.))",
            "Spring::from_omega_zeta(12.5,1.)",
            "Spring::new(0.32,0.2)",
            "Curve::linear(0.02)",
            "Curve::linear(INKS)",
            "Curve::linear(0.024)",
            "Curve::tween(0.03,Easing::Linear)",
            "Curve::linear(INKS)",
            "Curve::linear(INKS)",
            "Curve::tween(0.15,EASE_OUT)",
            "Curve::tween(0.12,EASE_OUT)",
            "Curve::tween(0.2,EASE_OUT)",
            "Curve::tween(0.16,EASE_OUT)",
            "Curve::tween(0.16,EASE_OUT)",
            "Curve::tween(0.14,DRAWER)",
            "Curve::tween(0.22,EASE_OUT)",
            "Spring::new(durationasf32,0.)",
            "Spring::from_omega_zeta(pace,1.)",
            "Spring::from_omega_zeta(omega,1.)",
            "Spring::from_omega_zeta(self.omega,1.)",
        ],
        _ => &[],
    };
    for &exception in allowed {
        code = code.replacen(exception, "", 1);
    }
    // A hand-written linear fade has no Curve constructor to check.
    for (i, _) in code.match_indices(".clamp(0.,1.)") {
        let expr = code[..i].rsplit([';', '{', '}']).next().unwrap();
        if let Some((time, duration)) = expr.rsplit_once('/')
            && duration.starts_with(|c: char| c.is_ascii_digit())
            && ["clock", "now-", "elapsed", "spent", "since"]
                .iter()
                .any(|key| time.contains(key))
        {
            return Some(expr.to_owned());
        }
    }
    let named = |rate: &str| {
        rate.rsplit_once("speed::").is_some_and(|(path, name)| {
            (path.is_empty() || path.ends_with("::"))
                && matches!(
                    name,
                    "TOUCH" | "MARK" | "CLOSE" | "MOVE" | "REVEAL" | "EXPAND" | "LIGHT"
                )
        })
    };
    for marker in [
        "Curve::", "Easing::", "Spring::", "Motion::", ".exp()", ".step(",
    ] {
        for (i, _) in code.match_indices(marker) {
            let rest = &code[i + marker.len()..];
            let call = rest.split(')').next().unwrap().trim_end_matches(',');
            let ok = match marker {
                "Spring::" if rest.starts_with("NONE") => true,
                "Spring::" => call
                    .strip_prefix("from_omega_zeta(")
                    .and_then(|args| args.strip_suffix(",1."))
                    .is_some_and(named),
                "Motion::" => {
                    call.strip_prefix("paced(")
                        .is_none_or(|args| args.split(',').all(named))
                        && !rest.starts_with("default(")
                }
                // Swell::step ignores its rate when jumping straight to rest.
                ".step(" => {
                    call.split(',')
                        .nth(1)
                        .is_none_or(|rate| !rate.starts_with(|c: char| c.is_ascii_digit()))
                        || rest.split(';').next().unwrap().contains(",false)")
                }
                _ => false,
            };
            if !ok {
                return Some(code[i..].chars().take(78).collect());
            }
        }
    }
    None
}

#[test]
fn new_curves_use_the_named_speeds() {
    let mut all = Vec::new();
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    sources(&src, &mut all);
    let prefix = format!("{}/", src.display().to_string().replace('\\', "/"));
    for (path, text) in all {
        let file = path.strip_prefix(&prefix).unwrap();
        if file != "ui/motion/checks.rs"
            && let Some(call) = unnamed(file, &text)
        {
            panic!("{file}: unnamed curve or speed near {call}");
        }
    }
    let rise = "Easing::cubic(0.35, 0., 0.15, 1.)";
    let strip = "lyrics/page/single.rs";
    assert!(unnamed(strip, rise).is_none());
    assert!(unnamed(strip, &rise.repeat(2)).is_some());
    assert!(
        unnamed(
            "view.rs",
            "Spring::from_omega_zeta(motion::speed::MOVE, 1.)"
        )
        .is_none()
    );
    for bad in [
        rise,
        "Spring::new(0.2, 0.)",
        "Spring::from_omega_zeta(\n 43., 1.)",
        "Motion::paced(speed::MOVE, 90.)",
        "ink.step(on, 42., tick, true)",
        "Curve::linear(0.2)",
        "(-15. * elapsed).exp()",
        "((tx.clock() - since) / 0.21).clamp(0., 1.)",
    ] {
        assert!(unnamed("view.rs", bad).is_some(), "{bad} escaped the check");
    }
}

/// What each native window shows. The small ones are not built with the
/// probe, so this reads the source.
#[test]
fn every_native_window_goes_through_still() {
    const VIEWS: [(&str, &str); 6] = [
        ("src/shell.rs", "view"),
        ("account/live/frame.rs", "window"),
        ("mini/live.rs", "overlay"),
        ("lyrics/strip/live.rs", "overlay"),
        ("quick/live.rs", "render"),
        ("lyrics/page/preview.rs", "view"),
    ];
    let mut all = Vec::new();
    sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut all);
    all.retain(|(file, _)| !file.ends_with("ui/motion/checks.rs"));
    for (file, name) in VIEWS {
        let (_, text) = all.iter().find(|(path, _)| path.ends_with(file)).unwrap();
        assert!(ends_still(text, name), "{file}: {name} is not still");
        let without = text.replace("motion::still(", "(");
        assert!(!ends_still(&without, name), "{file}: not checked");
    }
    // A new one belongs in the list.
    for (file, text) in &all {
        let opens = text.contains("OverlaySpec::new(") || text.contains("WindowSpec::new(");
        let listed = VIEWS.iter().any(|(path, _)| file.ends_with(path));
        assert!(
            !opens || listed,
            "{file} opens a window that is not checked"
        );
    }
}

/// The bytes of what the window shows, four to a pixel.
#[cfg(feature = "probe")]
fn painted<S: 'static>(rt: &mut rune::Runtime<S>, size: [u32; 2]) -> Vec<u8> {
    use rune::render::cpu_boot::{self, Scene, Target};

    cpu_boot::fill_masks(&mut rt.text.atlas, 1);
    let core = rt.core();
    let (made, atlas) = (&core.instances, &core.text.atlas);
    let clear = core.clear_color();
    let scene = Scene::new(made, atlas, &core.images, (size[0], size[1]), clear)
        .srgb_blend(core.srgb_blend())
        .spatial_nodes(core.spatial_nodes());
    let mut pixels = vec![0; (size[0] * size[1] * 4) as usize];
    let mut target = Target::new(&mut pixels, size[0], size[1]);
    cpu_boot::paint(&scene, &mut target, 1).expect("paint what is shown");
    pixels
}

#[cfg(feature = "probe")]
#[test]
fn a_pressed_cover_gets_darker_and_stays_where_it_is() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for page in ["still-home", "still-library"] {
        let s = crate::probe::start(page, true).unwrap();
        let env = rune::Env::new(true, 1.);
        let mut rt = crate::shell::app(s).headless_runtime((1280., 800.), env);
        rt.set_renderer_kind(rune::RendererKind::Cpu);
        rune::render::cpu_boot::attach_text(&mut rt.text.atlas);
        // How light the cover is in a place that has no button over it.
        let light = |rt: &mut rune::Runtime<crate::State>| {
            let [x, y, w, h] = rt.presented("card-cover").unwrap().0;
            let pixels = painted(rt, [1280, 800]);
            let across = (x + w * 0.2) as usize..(x + w * 0.6) as usize;
            let down = (y + h * 0.2) as usize..(y + h * 0.5) as usize;
            let row = |y: usize| across.clone().map(move |x| (y * 1280 + x) * 4);
            let at = down.flat_map(row).flat_map(|i| [i, i + 1, i + 2]);
            at.map(|i| f32::from(pixels[i])).sum::<f32>()
        };
        rt.frame(0.);
        let (x, y) = rt.find("card-cover").unwrap();
        rt.pointer_move(x, y);
        for _ in 0..40 {
            rt.frame(1. / 60.);
        }
        let mut last = light(&mut rt);
        let rest = last;
        rt.pointer_down(x, y);
        rt.frame(0.);
        for frame in 0..9 {
            rt.frame(1. / 60.);
            assert_eq!(rt.presented_pose("card-cover").unwrap().scale(), 1.);
            let now = light(&mut rt);
            assert!(frame > 5 || now < last, "{page}, frame {frame}");
            last = now;
        }
        assert!(last < rest * 0.88, "{page}: {last} of {rest}");
    }
}

/// A light knob on a light ground is known by the line round it, and that lies outside of it.
#[cfg(feature = "probe")]
#[test]
fn the_line_round_a_light_knob_is_drawn() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-settings/Look", false).unwrap();
    let env = rune::Env::new(true, 1.);
    let mut rt = crate::shell::app(s).headless_runtime((1100., 760.), env);
    rt.set_renderer_kind(rune::RendererKind::Cpu);
    rune::render::cpu_boot::attach_text(&mut rt.text.atlas);
    for _ in 0..20 {
        rt.frame(0.1);
    }
    let [x, y, w, _] = rt.presented("pref-Appearance-chosen").unwrap().0;
    let pixels = painted(&mut rt, [1100, 760]);
    let light = |above: usize| {
        let at = ((y.round() as usize - above) * 1100 + (x + w * 0.5) as usize) * 4;
        pixels[at..at + 3]
            .iter()
            .map(|v| f32::from(*v))
            .sum::<f32>()
    };
    let (line, ground) = (light(1), light(2));
    assert!(line < ground * 0.75, "{line} on {ground}");
}

/// What Rune draws of a press, as the pixels say. Its pose alone said that all
/// was well while the icon stood half a pixel beside its middle.
#[cfg(feature = "probe")]
#[test]
fn a_press_stays_on_its_middle_at_every_scaling() {
    use rune::render::cpu_boot;
    use rune::{Color, Cx, El, Env, RendererKind, Runtime, Shape, canvas, el, row};

    use crate::ui::parts::{Glyph, button, say};
    use crate::ui::tokens::Type;

    const KEYS: [&str; 4] = ["icon", "drawn", "word", "round"];
    const CELL: f32 = 60.;
    fn view(_: &(), _: &mut Cx<()>) -> El {
        let ink = Color::WHITE;
        let drawn = Shape::new().view_box(20., 20.).stroke_svg(
            "M4 8H15.5M4.5 14H16",
            1.6,
            rune::LineCap::Round,
            ink,
        );
        let marks = [
            Glyph::Queue.el(19., ink),
            canvas(button::in_points(drawn, 19.)).size(19., 19.),
            say("Mm", Type::RowTitle, ink),
            el().size(18., 18.).child(Glyph::Next.el(18., ink)),
        ];
        let mut all = el().size(CELL * 4., CELL).fill(Color::BLACK);
        for (i, (key, mark)) in KEYS.into_iter().zip(marks).enumerate() {
            let button = row()
                .key(key)
                .absolute(CELL * i as f32 + 11., 9.)
                .size(36., 40.)
                .center()
                .hit()
                .child(mark);
            all = all.child(super::press(button, 0.96).on_press(|_: &mut ()| {}));
        }
        all
    }

    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for scale in [1., 1.25, 1.5, 2.] {
        let size = [CELL * 4., CELL].map(|side| (side * scale) as u32);
        let mut rt = Runtime::new((), view, (CELL * 4., CELL), Env::new(true, scale));
        rt.set_renderer_kind(RendererKind::Cpu);
        cpu_boot::attach_text(&mut rt.text.atlas);
        // The middle of the light in one cell, in pixels, and how far it spreads.
        let light = |rt: &mut Runtime<()>, cell: usize| {
            let pixels = painted(rt, size);
            let wide = (CELL * scale) as usize;
            let mut sum = [0_f64; 4];
            for (i, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
                let (x, y) = (i % size[0] as usize, i / size[0] as usize);
                if x / wide == cell {
                    let (light, x, y) = (f64::from(pixel[1]), x as f64, y as f64);
                    sum[0] += light * x;
                    sum[1] += light * y;
                    sum[2] += light * (x * x + y * y);
                    sum[3] += light;
                }
            }
            let [x, y, far] = [0, 1, 2].map(|i| sum[i] / sum[3]);
            [x, y, (far - x * x - y * y).sqrt()].map(|at| at as f32)
        };
        for (cell, key) in KEYS.into_iter().enumerate() {
            // Letters stand on quarters of a pixel at best, so up to an eighth
            // off and less close together, and on macOS on less of them.
            let word = key == "word";
            if word && !cfg!(windows) {
                continue;
            }
            let (most, close) = if word { (0.15, 0.99) } else { (0.1, 0.97) };
            rt.frame(0.);
            let rest = light(&mut rt, cell);
            let (x, y) = rt.find(key).unwrap();
            let middle = [x, y].map(|at| at * scale - 0.5);
            rt.pointer_down(x, y);
            let mut least = [1_f32; 2];
            for frame in 0..90 {
                if frame == 5 {
                    rt.pointer_up(x, y);
                }
                rt.frame(1. / 60.);
                let [x, y, wide] = light(&mut rt, cell);
                // Light that is not in the middle comes nearer to it.
                let small = rt.presented_pose(key).unwrap().scale();
                least = [least[0].min(small), least[1].min(wide / rest[2])];
                let off = [(x, middle[0], rest[0]), (y, middle[1], rest[1])]
                    .map(|(at, middle, rest)| at - middle - (rest - middle) * small);
                let off = off[0].abs().max(off[1].abs());
                assert!(
                    off < most,
                    "{key} at {scale}, frame {frame}: {off} px off its middle"
                );
            }
            let pressed = least[0] < 0.97 && least[1] < close;
            assert!(pressed, "{key} at {scale} was not pressed: {least:?}");
            assert_eq!(light(&mut rt, cell), rest, "{key} at {scale} came to rest");
        }
    }
}
