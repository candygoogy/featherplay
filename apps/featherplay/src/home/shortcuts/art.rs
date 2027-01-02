//! The picture on a shortcut, and what lies over it.

use rune::{Color, El, row};

use super::{Kind, entry_art};
use crate::State;
use crate::ui::Icon;

pub(crate) fn liked_art(s: &State, size: f32) -> El {
    work(s, 0, size, 0., None)
}

/// `under` a button: the key of what holds both, and whether the button stays.
pub(super) fn work(s: &State, i: usize, size: f32, radius: f32, under: Option<(&str, bool)>) -> El {
    let t = &s.theme;
    if i == 0 {
        let tile = row().size(size, size).center();
        let (base, ink) = if t.high_contrast {
            (tile.fill(t.solid), t.on_solid)
        } else {
            (
                tile.linear_gradient(
                    135f32.to_radians(),
                    [
                        (0., Color::srgb(if t.dark { 0xff3b55 } else { 0xcc1036 })),
                        (1., Color::srgb(0x7a0e20)),
                    ],
                ),
                Color::WHITE,
            )
        };
        let heart = Icon::Unlike.element((size * if size < 32. { 0.5 } else { 0.31 }).round(), ink);
        // The button's own icon takes the same middle.
        return base.child(match under {
            Some((both, kept)) => heart
                .key("shortcut-heart")
                .group_opacity(if kept { 0. } else { 1. }, 0.)
                .group_focus_within(both),
            None => heart,
        });
    }
    let entry = &s.home.shortcuts.tiles[i - 1].0;
    let radius = if entry.kind == Kind::Artist {
        size / 2.
    } else {
        radius
    };
    entry_art(s, entry, size, radius).border(1., t.overlay(0.078, 0.102))
}

pub(super) fn veil(s: &State, icon: Icon, key: &str, (size, d): (f32, f32), round: [f32; 4]) -> El {
    let veil = row()
        .size(d, d)
        .corners(round)
        .center()
        .fill(Color::BLACK.alpha(0.65))
        .group_press()
        .press_fill(Color::BLACK.alpha(0.88))
        .child(icon.element((size * 0.25 + 4.).round(), Color::WHITE));
    if s.holds(key) {
        veil
    } else {
        veil.group_opacity(0., 1.).group_focus_within(key)
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn the_heart_leaves_the_middle_to_shuffle() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let s = crate::probe::start("home-returning", true).unwrap();
    let mut rt = crate::browse::tests::still(s, (1280., 800.));
    let heart = |rt: &rune::Runtime<State>| {
        let all = rt.elements();
        let mut all = all.iter();
        all.find(|e| e.key.as_deref() == Some("shortcut-heart"))
            .unwrap()
            .opacity
    };
    assert_eq!(heart(&rt), 1.);
    let settle = |rt: &mut rune::Runtime<State>| (0..4).for_each(|_| _ = rt.step_headless(0.25));
    let (x, y) = rt.find("home-shortcut-play-0").unwrap();
    rt.pointer_move(x, y);
    settle(&mut rt);
    assert_eq!(heart(&rt), 0.);
    rt.pointer_move(640., 5.);
    settle(&mut rt);
    assert_eq!(heart(&rt), 1.);
    rt.focus_by_role("button", "Shuffle Liked songs");
    settle(&mut rt);
    assert_eq!(heart(&rt), 0.);
}
