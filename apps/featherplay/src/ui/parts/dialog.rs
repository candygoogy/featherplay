//! Shared frame, heading and answers for questions and playlist forms.
use rune::{Color, El, col, el, row};

use super::choice::{Turn, drawn};
use super::{Glyph, Say, button, float, slots, words};
use crate::{
    State,
    frosted::Surface,
    ui::{
        Theme,
        look::Look,
        low_scroll, motion,
        tokens::{Type, height, radius, width},
    },
};

pub(crate) const PAD: f32 = 24.;
pub(crate) const CORNER: f32 = 20.;
pub(crate) const ANSWER: f32 = 36.;

pub(crate) fn wide(window: f32) -> f32 {
    width::DIALOG.min(window - 32.)
}

pub(crate) fn ground(s: &State, key: &str) -> El {
    Surface::Dialog.apply(s, float::modal(&s.look, CORNER).key(key))
}

pub(crate) fn panel(s: &State, key: &str, title: &str, window: f32) -> El {
    ground(s, key)
        .role("dialog")
        .label(title)
        .w(wide(window))
        .padding(PAD)
        .gap(20.)
        .on_mount(|s: &mut State, _| s.presses.opened())
}

/// A question: what it says, and its answers under that. In a low window what
/// it says scrolls, and the answers stay in view. What has the focus in it does
/// too: Rune scrolls to that by itself only for a key such as Tab, and not when
/// a question asks for the focus or gets it back from another one. A question
/// that begins on an answer gives that `autofocus`, or the focus is on the first
/// control up there for a moment.
pub(crate) fn question(
    s: &State,
    key: &str,
    title: &str,
    window: f32,
    says: impl IntoIterator<Item = El>,
    answers: El,
) -> El {
    let list = format!("{key}-says");
    // As wide as the frame, so that no ring in it is cut.
    let says = low_scroll(&list)
        .w(wide(window))
        .mx(-PAD)
        .px(PAD)
        .gap(20.)
        .scroll_fade(rune::ScrollFade::strength(24.))
        .scroll_margin(24.)
        .on_focus_within_change(|_: &mut State, within, tx| {
            if let Some(at) = tx.focused_path().filter(|_| within).map(str::to_owned) {
                tx.scroll_into_view(at);
            }
        })
        .children(says);
    panel(s, key, title, window)
        .shrink()
        .min_h(0.)
        .child(super::menu::guarded(says))
        .child(answers.shrink_by(0.))
}

pub(crate) fn sleeve(s: &State, art: Option<&str>, size: f32) -> El {
    if art.is_some() {
        s.image(art, size).radius(5.).a11y_hidden()
    } else {
        el().size(size, size)
            .radius(5.)
            .fill(s.look.tone)
            .center()
            .child(Glyph::Note.el(size * 0.48, s.look.ink2))
            .a11y_hidden()
    }
}

pub(crate) fn title(s: &State, title: &str) -> El {
    words(title, Type::Section, s.look.ink)
        .role("heading")
        .wrap_anywhere()
}

/// The title beside a picture of what it is about. A long one begins at the
/// top of the picture and is there in full.
pub(crate) fn head(s: &State, picture: El, name: &str, detail: Option<&str>) -> El {
    let lines = col()
        .min_w(0.)
        .grow(1.)
        .min_h(56.)
        .justify_center()
        .gap(3.)
        .child(title(s, name))
        .children(detail.map(|line| {
            words(line, Type::SecondLine, s.look.ink2)
                .wrap_anywhere()
                .max_lines(2)
                .help_when_truncated(line)
        }));
    row()
        .w_full()
        .items_start()
        .gap(16.)
        .child(picture)
        .child(lines)
}

pub(crate) fn answer(s: &State, key: &str, label: &str, primary: bool) -> El {
    submit(s, Say::new(key, label), primary)
}

pub(crate) fn submit(s: &State, label: Say<'_>, primary: bool) -> El {
    let look = &s.look;
    if primary && !label.live() {
        // Still the main answer while it waits for something.
        return shaped(super::target(look, label, false))
            .fill(look.solid)
            .opacity(0.45)
            .child(super::say(label.name, Type::Button, look.on_solid));
    }
    shaped(button::pill(look, label, primary, None))
}

/// Another way on, beside the answers. It has no ground until it is pointed at.
pub(crate) fn leave(s: &State, key: &str, label: &str) -> El {
    let look = &s.look;
    let base = shaped(super::target(look, Say::new(key, label), false))
        .hover_fill(look.hover)
        .child(super::say(label, Type::Button, look.ink));
    super::felt(edged(s, base), 0.97)
}

const LEAST: f32 = 84.;
const INSET: f32 = 14.;

fn shaped(el: El) -> El {
    el.min_w(LEAST)
        .h(ANSWER)
        .px(INSET)
        .radius(ANSWER * 0.5)
        .justify_center()
}

fn edged(s: &State, el: El) -> El {
    match s.look.edge {
        Some(edge) => el.border(1., edge),
        None => el,
    }
}

/// Between two answers.
pub(crate) const APART: f32 = 8.;

/// A switch under the answers. Its label and track share their edges, with
/// room beyond them for the whole row to take a press and show its focus.
pub(crate) fn switch_row(s: &State, label: Say<'_>, on: bool) -> El {
    let look = &s.look;
    let turn = Turn::of(s, label.key, on);
    let hover = motion::fade(motion::HOVER);
    let line = super::target(look, label, true)
        .role("switch")
        .checked(on)
        .radius(radius::ROW)
        .hover_fill(look.hover)
        .hover_motion(hover, hover)
        .gap(APART)
        .px(APART)
        .mx(-APART)
        .h(ANSWER)
        .my((height::SWITCH.1 - ANSWER) * 0.5)
        .child(
            super::say(label.name, Type::SecondLine, look.ink2)
                .grow(1.)
                .min_w(0.)
                .group_color(look.ink),
        )
        .child(drawn(look, turn, true).shrink_by(0.));
    Turn::feels(line, label.key)
}

/// Two answers with different lengths. Share what is left after each has
/// room for its words, or put the main one first on a line of its own.
pub(crate) fn pair(room: f32, (a, other): (&str, El), (b, main): (&str, El)) -> El {
    let [left, right] =
        [a, b].map(|name| slots::wide(name, Type::Button.style(), INSET).max(LEAST));
    let extra = (room - left - right - APART) * 0.5;
    if extra < 0. {
        return col()
            .w_full()
            .gap(APART)
            .child(main.w_full())
            .child(other.w_full());
    }
    row()
        .w_full()
        .gap(APART)
        .child(other.w(left + extra))
        .child(main.w(right + extra))
}

/// The width of each answer when they fit beside each other.
pub(crate) fn answer_width<const N: usize>(room: f32, names: [&str; N]) -> Option<f32> {
    let share = (room - APART * (N as f32 - 1.)) / N as f32;
    let fits = |name: &str| slots::wide(name, Type::Button.style(), INSET) <= share;
    names.into_iter().all(fits).then_some(share)
}

/// The answers of a question, the main one last. They share the line, so the
/// question has the same two edges in all of its parts. Where a name is too
/// long for that they stand over each other, the main one first.
pub(crate) fn answers<const N: usize>(room: f32, all: [(&str, El); N]) -> El {
    let share = answer_width(room, all.each_ref().map(|(name, _)| *name));
    let all = all.into_iter().map(|(_, answer)| answer);
    let group = if let Some(share) = share {
        row().children(all.map(|answer| answer.w(share)))
    } else {
        col().children(all.rev().map(|answer| answer.w_full()))
    };
    group.w_full().gap(APART).pt(8.)
}

pub(crate) fn danger(s: &State, key: &str, label: &str) -> El {
    shaped(warning(s, key, label))
}

fn warning_colours(theme: &Theme, look: &Look) -> (Color, Color) {
    let (ink, strength) = if look.edge.is_some() {
        (look.ink, 0.)
    } else if theme.dark {
        (
            Color::srgb(if theme.named { 0xffd4ce } else { 0xffb0a8 }),
            0.17,
        )
    } else {
        (
            Color::srgb(if theme.named { 0x99190f } else { 0xa51d12 }),
            0.11,
        )
    };
    (ink, theme.danger.alpha(strength))
}

/// A final, irreversible answer. Its size belongs to the question around it.
pub(crate) fn warning(s: &State, key: &str, label: &str) -> El {
    let look = &s.look;
    let (ink, fill) = warning_colours(&s.theme, look);
    let base = super::target(look, Say::new(key, label), false)
        .fill(fill)
        .hover(look.hover)
        .child(super::say(label, Type::Button, ink).help_when_truncated(label));
    super::felt(edged(s, base), 0.97)
}

#[test]
fn delete_stays_readable_under_the_pointer() {
    use crate::ui::{contrast, look::laid};
    use featherplay_store::{ColourTheme, Settings};

    for colour_theme in ColourTheme::ALL {
        let settings = Settings {
            colour_theme,
            ..Settings::default()
        };
        let theme = Theme::new(&settings, true);
        if !theme.named {
            continue;
        }
        let look = Look::new(&theme);
        let (ink, fill) = warning_colours(&theme, &look);
        for surface in [
            look.float,
            look.dialog,
            look.ground,
            theme.sidebar(),
            look.raised,
            look.bar,
        ] {
            let rest = laid(surface, fill);
            for ground in [rest, laid(rest, look.hover)] {
                let ratio = contrast(ink, ground);
                assert!(ratio >= 4.5, "{colour_theme:?}: {ratio}");
            }
        }
    }
}

/// The smallest window at twice its size: 480 by 300 points.
#[cfg(all(test, feature = "probe"))]
#[test]
fn a_low_window_keeps_the_answers_and_scrolls_to_the_rest() {
    use rune::{Env, tooling::HeadlessScopeGuard};

    let name = "The long way round, and every other song they wrote ".repeat(3);
    let _scope = HeadlessScopeGuard::enter();
    for (list, last, answers) in [
        (
            "account-out-panel-says",
            "account-clear",
            ["account-cancel-out", "account-confirm-out"],
        ),
        (
            "actions-panel-says",
            "",
            ["playlist-keep", "playlist-delete-confirm"],
        ),
    ] {
        let mut state = crate::probe::start("home", true).unwrap();
        state.settings.zoom = 200;
        let app = crate::shell::app(state);
        let mut rt = app.headless_runtime((960., 600.), Env::new(true, 1.));
        rt.frame(0.);
        rt.update(|s, _| match last {
            "" => crate::playlists::preview(s, "delete", &name).unwrap(),
            _ => crate::account::preview(s, "out"),
        });
        crate::probe::ceilings::settle(&mut rt);
        let rect = |rt: &rune::Runtime<State>, key: &str| rt.presented(key).unwrap().0;
        let [x, y, w, h] = rect(&rt, list);
        let below = |rt: &rune::Runtime<State>| {
            let all = rt.elements();
            let held = all.iter().filter(|e| e.path.contains(&format!("{list}/")));
            held.map(|e| e.rect[1] + e.rect[3]).fold(0., f32::max)
        };
        assert!(h > 40. && below(&rt) > y + h + 1., "{list}: {h} high");
        for key in answers {
            let [_, top, _, high] = rect(&rt, key);
            assert!(top >= y + h && top + high <= 300. - PAD, "{key} at {top}");
        }
        assert!(
            !rt.elements()
                .iter()
                .any(|e| e.path.contains(list) && e.text_cut)
        );
        rt.wheel(x + w * 0.5, y + h * 0.5, -1000.);
        crate::probe::ceilings::settle(&mut rt);
        assert!(below(&rt) <= y + h + 1., "{list}: {} {}", below(&rt), y + h);
    }
}

/// In the same window: as it opens, by Tab, and back from the question on closing,
/// whichever way that goes.
#[cfg(all(test, feature = "probe"))]
#[test]
fn what_has_the_focus_in_a_low_question_is_all_in_view() {
    use rune::{Env, Key, Runtime, tooling::HeadlessScopeGuard};

    type Asks = fn(&mut Runtime<State>);
    let join: Asks = |rt| rt.update(|s, _| crate::rooms::moment(s, "ask").unwrap());
    let rename: Asks = |rt| {
        rt.update(|_, tx| tx.focus("room-edit-name", true));
        rt.frame(0.);
        rt.key(Key::Enter.into());
        rt.key_up(Key::Enter.into());
    };
    let out: Asks = |rt| rt.update(|s, _| crate::account::preview(s, "out"));
    let _scope = HeadlessScopeGuard::enter();
    // The last one begins on its safe answer, also when it is back.
    for (what, asks, key, tabs, back) in [
        ("join", join, "room-name", 0, "room-name"),
        ("rename", rename, "room-name", 0, "room-name"),
        ("sign out", out, "account-clear", 2, "account-cancel-out"),
    ] {
        let mut state = crate::probe::start("still-room", true).unwrap();
        state.settings.zoom = 200;
        let app = crate::shell::app(state);
        let mut rt = app.headless_runtime((960., 600.), Env::new(true, 1.));
        rt.frame(0.);
        asks(&mut rt);
        crate::probe::ceilings::settle(&mut rt);
        let press = |rt: &mut Runtime<State>, key: Key| {
            rt.key(key.clone().into());
            rt.key_up(key.into());
            crate::probe::ceilings::settle(rt);
        };
        let whole = |rt: &Runtime<State>, key: &str, when: &str| {
            assert_eq!(rt.presented_focus_key(), Some(key), "{what}, {when}");
            let all = rt.elements();
            let one = all.iter().find(|e| e.key.as_deref() == Some(key)).unwrap();
            let [_, y, _, h] = one.rect;
            let list = all.iter().find(|e| {
                e.key.as_deref().is_some_and(|key| key.ends_with("-says"))
                    && one.path.starts_with(&e.path)
            });
            let [_, top, _, high] = list.map_or([0., 0., 480., 300.], |list| list.rect);
            assert!(
                h > 0. && y >= top && y + h <= top + high,
                "{what}, {when}: {y} to {} in {top} to {}",
                y + h,
                top + high
            );
        };
        for _ in 0..tabs {
            press(&mut rt, Key::Tab);
        }
        whole(&rt, key, "first");
        for outside in [false, true] {
            rt.update(|s, _| s.confirm_close = true);
            crate::probe::ceilings::settle(&mut rt);
            assert!(rt.find("confirm-quit").is_some());
            if outside {
                rt.pointer_down(4., 150.);
                rt.pointer_up(4., 150.);
                crate::probe::ceilings::settle(&mut rt);
            } else {
                press(&mut rt, Key::Escape);
            }
            assert!(!rt.state.confirm_close);
            whole(
                &rt,
                back,
                ["after Escape", "after a press"][usize::from(outside)],
            );
        }
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn answers_share_the_line_or_stand_over_each_other_with_none_cut() {
    use rune::{Cx, Env, Runtime, tooling::HeadlessScopeGuard};

    fn asked(s: &State, room: f32, [other, main]: [&str; 2]) -> El {
        let other = (other, answer(s, "other", other, false));
        answers(room, [other, (main, answer(s, "main", main, true))]).w(room)
    }
    const SHORT: [&str; 2] = ["Close featherplay", "Keep playing in the tray"];
    const LONG: [&str; 2] = [
        "featherplay schließen",
        "Wiedergabe im Infobereich fortsetzen",
    ];
    let short: fn(&State, &mut Cx<State>) -> El = |s, cx| asked(s, cx.window_size().0, SHORT);
    let long: fn(&State, &mut Cx<State>) -> El = |s, cx| asked(s, cx.window_size().0, LONG);
    let _scope = HeadlessScopeGuard::enter();
    for (view, names) in [(short, SHORT), (long, LONG)] {
        let state = crate::probe::start("still-queue", true).unwrap();
        let room = wide(480.) - 2. * PAD;
        let mut rt = Runtime::new(state, view, (room, 200.), Env::new(true, 1.));
        rt.frame(0.);
        let [a, b] = names.map(|name| slots::wide(name, Type::Button.style(), 14.));
        let boundary = 2. * a.max(b) + APART;
        for width in [room, boundary, boundary - 1.] {
            rt.set_viewport((width, 200.), 1.);
            rt.frame(0.);
            let [[x, y, w, _], [mx, my, mw, _]] =
                ["other", "main"].map(|key| rt.presented(key).unwrap().0);
            assert!((w - mw).abs() < 0.01, "{w} {mw}");
            let beside = width >= boundary;
            assert_eq!((y == my && x < mx, my < y), (beside, !beside));
            assert!(!rt.elements().iter().any(|e| e.text_cut));
        }
    }
}
