//! What floats over the page: tips, notices and dialogs. Each is solid here.
//! Where the glass setting is on, `frosted::Surface` puts the blur in.

use rune::{HelpLook, Side};

use super::*;
use crate::ui::tokens::width;
#[cfg(feature = "probe")]
use crate::ui::tokens::{floating, radius, space};
#[cfg(feature = "probe")]
use rune::LiveRegion;

/// A popup belongs to its trigger in the focus tree, but scrolls above
/// the player bar, independently of the page that holds the trigger.
pub(crate) const POPUP: &str = "Popup";

/// A surface over the page, with its edge and its shadow.
pub(crate) fn surface(look: &Look, corner: f32) -> El {
    look.menu(col().radius(corner).hit()).key_context(POPUP)
}

/// A dialog takes the highest solid colour, including with glass disabled.
pub(crate) fn modal(look: &Look, corner: f32) -> El {
    look.front()
        .paint(col().fill(look.dialog).radius(corner).hit())
}

/// A small surface that stands on the bar, with the shadow of a tip.
pub(crate) fn small(look: &Look, corner: f32) -> El {
    look.low().paint(el().fill(look.float).radius(corner).hit())
}

/// As tall as a tip of one line.
pub(crate) const STAMP: f32 = 28.;

/// Room for the figures and the word, whatever the figures are.
pub(crate) fn stamp_width(what: &str, more: &str) -> f32 {
    let more = if more.is_empty() {
        0.
    } else {
        7. + crate::ui::figures::wide(more, Type::Time)
    };
    20. + crate::ui::figures::wide(what, Type::Label) + more
}

/// The time under the pointer, over the line.
pub(crate) fn stamp(look: &Look, what: &str, more: &str) -> El {
    let mut base = row()
        .key("tip")
        .h(STAMP)
        .px(10.)
        .gap(7.)
        .center()
        .radius(8.)
        .fill(look.float)
        .a11y_hidden()
        .child(crate::ui::figures::label(what, Type::Label, look.ink));
    if !more.is_empty() {
        base = base.child(crate::ui::figures::label(more, Type::Time, look.ink2));
    }
    look.low().paint(base)
}

/// How Rune draws the tip of a control: its name, then its keys in the second
/// ink, or under it the reason it cannot be used.
pub(crate) fn tips(look: &Look, room: f32) -> HelpLook {
    let mut tip = HelpLook::system(true).fade(0.12, 0.08, 1.).skip_delay(0.12);
    let depth = look.low();
    let shadows = depth.shadows;
    tip.fill = look.float;
    tip.ink = look.ink;
    tip.ring = Some(depth.line());
    tip.radius = 8.;
    tip.padding = [10., 6.];
    tip.font = Type::Label.style();
    tip.line = Some(Type::Time.style());
    // An explicit limit replaces Rune's viewport limit, even after zooming.
    let available = room - 2. * (tip.padding[0] + tip.margin);
    tip.max_w = (available >= width::TIP).then_some(width::TIP);
    tip.gap = [8., 8.];
    tip.side = Side::Top;
    tip.shadows = [shadows[0], shadows[1], None, None];
    tip.key.fill = look.tone;
    tip.key.ink = look.ink2;
    tip.key.font = Type::Time.style();
    tip.key.height = keys::HEIGHT;
    tip.key.pad_x = keys::PAD;
    tip.key.radius = keys::RADIUS;
    tip.key.gap = 4.;
    tip.key.lead = 9.;
    tip.key.upper = false;
    tip
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn bar_tips_fade_without_another_wait_between_buttons() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for reduced in [false, true] {
        let mut s = crate::probe::start("still-queue", true).unwrap();
        s.settings.reduce_motion = featherplay_store::ReduceMotion::System;
        s.settings.tooltips = true;
        let mut rt = crate::shell::app(s).headless_runtime((1100., 760.), rune::Env::new(true, 1.));
        rt.set_system_reduced_motion(reduced);
        rt.frame(0.);
        crate::probe::ceilings::settle(&mut rt);
        for key in ["like", "more"] {
            let (x, y) = rt.find(key).unwrap();
            rt.pointer_move(x, y);
            rt.frame(0.);
            if key == "like" {
                rt.frame(rt.core().help_delay + 0.01);
            }
            rt.frame(0.02);
            assert!(rt.help_tooltip().is_some(), "{key}");
            let tip = rt.core().help_look();
            let look = rt.state.look;
            assert_ne!(tip.fill, look.float);
            assert!(
                crate::ui::contrast(tip.ink, tip.fill) >= crate::ui::contrast(look.ink, look.float)
            );
            assert_eq!(rt.core().tooltip_fading(), !reduced, "{key}");
            rt.frame(0.15);
            assert!(!rt.core().tooltip_fading());
        }
        rt.pointer_leave();
        rt.frame(0.01);
        assert_eq!(rt.core().tooltip_fading(), !reduced);
        rt.frame(0.1);
        assert!(!rt.core().tooltip_fading());
        assert_eq!(rt.core().help_look().fill, rt.state.look.float);
    }
}

/// A message over the bar: a line with at most one thing to do about it.
#[cfg(feature = "probe")]
pub(crate) fn notice(look: &Look, key: &str, line: &str, action: Option<El>) -> El {
    let tail = if action.is_some() { 8. } else { 18. };
    let mut base = floating(look, row().fill(look.notice).radius(21.).hit())
        .key(key)
        .role("status")
        .live_region(LiveRegion::Polite)
        .label(line)
        .h(42.)
        .pl(18.)
        .pr(tail)
        .gap(14.)
        .center_y()
        .max_w(width::NOTICE)
        .child(
            say(line, Type::Text, look.ink)
                .live_region(LiveRegion::Off)
                .shrink()
                .help_when_truncated(line),
        );
    if let Some(action) = action {
        base = base.child(action);
    }
    base
}

/// A longer one: what happened, what it means, and how to go on. All of its
/// text shows, however long.
#[cfg(feature = "probe")]
pub(crate) fn report(
    look: &Look,
    key: &str,
    wide: f32,
    (title, body): (&str, &str),
    action: Option<El>,
    close: El,
) -> El {
    let mut told = col()
        .grow(1.)
        .min_w(0.)
        .gap(2.)
        .child(words(title, Type::RowTitle, look.ink).live_region(LiveRegion::Off))
        .child(words(body, Type::SecondLine, look.ink2));
    if let Some(action) = action {
        told = told.child(row().pt(8.).child(action));
    }
    floating(look, row().fill(look.notice).radius(radius::SURFACE).hit())
        .key(key)
        .role("status")
        .live_region(LiveRegion::Polite)
        .label(title)
        .description(body)
        .w(wide.min(width::NOTICE))
        .pt(14.)
        .pr(10.)
        .pb(14.)
        .pl(18.)
        .gap(8.)
        .items_start()
        .child(told)
        .child(close)
}

/// The one thing to do about a notice.
pub(crate) fn action(look: &Look, say: Say<'_>) -> El {
    button::pill(look, say, false, None)
        .h(28.)
        .px(12.)
        .radius(14.)
}

/// A question or a small form in the middle of the window. The caller puts it
/// in a layer with `look.scrim` and makes that modal.
#[cfg(feature = "probe")]
pub(crate) fn dialog(
    look: &Look,
    key: &str,
    room: f32,
    (title, body): (&str, &str),
    inside: Option<El>,
    buttons: Vec<El>,
) -> El {
    let mut base = modal(look, radius::SURFACE)
        .key(key)
        .role("dialog")
        .label(title)
        .w(width::DIALOG.min(room - 2. * space::EDGE))
        .padding(24.)
        .child(words(title, Type::Section, look.ink).role("heading"));
    if !body.is_empty() {
        base = base
            .description(body)
            .child(words(body, Type::Text, look.ink2).pt(8.));
    }
    if let Some(inside) = inside {
        base = base.child(col().w_full().pt(16.).child(inside));
    }
    base.child(
        row()
            .w_full()
            .pt(24.)
            .gap(8.)
            .justify_end()
            .children(buttons),
    )
}
