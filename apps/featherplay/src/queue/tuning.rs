//! One horizontal radio group. Only the names come from the service.
use featherplay_controller::catalog::Source;
use featherplay_controller::controller::{Action, QueueAction};
use rune::{El, Tx, col, el, row};

use super::{Message, State, telling};
use crate::ui::{
    figures, motion,
    parts::{Glyph, Inks, Say, button, choice, say, slots::Slots, tabs, target},
    tokens::{Type, height::TAB, space::ROW_REACH},
};

const STRIP: &str = "radio-strip";
const FADE: f32 = 44.;
/// What an arrow takes of the strip. The choices are gone before it.
const ARROW: f32 = TAB - 10.;

fn choose(s: &mut State, station: u64, choice: usize) {
    s.queue.tuning_retry = None;
    if s.following()
        || s.player
            .as_ref()
            .is_none_or(|p| p.queue.station != station || p.queue.tuning_pending == Some(choice))
    {
        return;
    }
    let source = s.source();
    if s.edit_queue(QueueAction::Tune { station, choice }, source.clone()) {
        s.queue.tuning_notice = Some(telling(s, &source, Message::new(s.tr("Radio tuned"))));
    }
}

/// An offline retry needs the stored session first. Keep only the most
/// recent press, and only through this one reconnect attempt.
fn retry(s: &mut State, station: u64, choice: usize) {
    if matches!(&*s.source(), Source::Unreachable) {
        if s.send(Action::Reconnect) {
            s.queue.tuning_retry = Some((station, choice));
        }
    } else {
        choose(s, station, choice);
    }
}

pub(super) fn reconnected(s: &mut State) {
    if let Some((station, choice)) = s.queue.tuning_retry.take()
        && s.player
            .as_ref()
            .is_some_and(|p| p.queue.tuning_failed == Some(choice))
    {
        choose(s, station, choice);
    }
}

fn scroll(tx: &mut Tx, to: f32, still: bool) {
    if still {
        tx.scroll_to_instant(STRIP, to, 0.);
    } else {
        tx.scroll_to(STRIP, to, 0.);
    }
}

fn edges(x: f32, end: f32) -> (bool, bool) {
    (x > 0.5, x + 0.5 < end)
}

pub(super) fn view(s: &State, width: f32) -> (El, f32) {
    // Keep the height on the queue, even when the station and its
    // controls are gone. The songs follow the same spring as a retry.
    let still = s.wheel.reduced.get();
    let choices = choices(s, width);
    let height = choices.as_ref().map_or(0., |(_, height)| *height);
    let space = col().key("queue-tuning").w_full().clip_y();
    let space = space.children(choices.map(|(body, _)| motion::pane(body, still)));
    (motion::fits(space, height, still), height)
}

fn choices(s: &State, width: f32) -> Option<(El, f32)> {
    if s.following() {
        return None;
    }
    let q = &s.player.as_ref()?.queue;
    let tuning = q.tuning.as_ref()?;
    let station = q.station;
    let still = s.wheel.reduced.get();
    let mut look = s.look;
    look.ink = look.light.ink;
    look.ink2 = look.light.ink2;
    let span = width - 2. * ROW_REACH;
    let names = &tuning.choices;
    let widths = names
        .iter()
        .map(|c| (figures::wide(&c.label, Type::RowTitle) + 24.).min(span - 2. * FADE));
    let slots = Slots::new(widths, TAB, 4., f32::INFINITY);
    let end = (slots.wide() - span).max(0.);
    let at = s.queue.tune_offset.min(end);
    let (left, right) = edges(at, end);
    let filters = choice::filters(row().label(s.tr("Tune the radio")));
    let chips = names
        .iter()
        .zip(slots.places())
        .enumerate()
        .map(|(i, (c, [x, w]))| {
            let pending = q.tuning_pending == Some(i);
            let selected = tuning.selected == i;
            let key = format!("tune-{i}");
            let mut button = target(&look, Say::new(&key, &c.label), true).on_press(
                move |s: &mut State, tx: &mut Tx| {
                    let at = s.queue.tune_offset;
                    let to = at.max(x + w + FADE - span).min(x - FADE).clamp(0., end);
                    if (to - at).abs() > 0.5 {
                        scroll(tx, to, still);
                    }
                    choose(s, station, i);
                },
            );
            if pending {
                let line = el().key("tuning").size(18., 2.).radius(1.).fill(look.ink);
                let mark = row()
                    .key("tune-pending")
                    .pin(Some(0.), None, Some(0.), Some(3.))
                    .h(2.)
                    .center()
                    .child(line)
                    .a11y_hidden();
                button = button
                    .busy(true)
                    .description(s.tr("Loading…"))
                    .child(motion::answers(mark, still));
            }
            tabs::filter(&look, button, &c.label, selected, still)
        });
    let group = slots.row(filters, "tune", None, None, still, chips);
    let strip = row()
        .key(STRIP)
        .size(span, TAB)
        .scroll_x()
        .scroll_margin(FADE)
        .on_mount(move |_: &mut State, tx| {
            if at > 0. {
                tx.scroll_to_instant(STRIP, at, 0.);
            }
            tx.live_only();
        })
        .on_scroll_offset_state(move |s: &mut State, pos, tx| {
            let old = std::mem::replace(&mut s.queue.tune_offset, pos.offset[0]);
            if edges(old, end) == edges(pos.offset[0], end) {
                tx.live_only();
            }
        })
        .child(group)
        .child(crate::ui::parts::reveal_on_width(
            STRIP,
            span,
            Some(format!("tune-{}", tuning.selected)),
        ));
    let [before, after] = [left, right].map(|more| if more { ARROW } else { 0. });
    let [fade_in, fade_out] = [left, right].map(|more| if more { FADE - ARROW } else { 0. });
    let window = row()
        .key("radio-window")
        .absolute(ROW_REACH + before, 0.)
        .size(span - before - after, TAB)
        .clip_fade(fade_in, 0., fade_out, 0.)
        .child(strip.absolute(-before, 0.));
    let mut line = row().w_full().h(TAB).child(window);
    for (show, dir, key, label, icon, x) in [
        (
            left,
            -1.,
            "tune-left",
            "Scroll left",
            Glyph::Left,
            ROW_REACH + ARROW - TAB,
        ),
        (
            right,
            1.,
            "tune-right",
            "Scroll right",
            Glyph::Right,
            width - ROW_REACH - ARROW,
        ),
    ] {
        if show {
            let arrow = button::round(
                &look,
                Inks::lit(&look),
                button::Spot::Row,
                Say::new(key, &s.tr(label)),
                icon,
                button::On::Never,
            )
            .absolute(x, 0.)
            .on_press(move |s: &mut State, tx: &mut Tx| {
                let to = (s.queue.tune_offset + dir * (span - 2. * FADE)).clamp(0., end);
                scroll(tx, to, still);
            });
            line = line.child(motion::answers(arrow, still));
        }
    }
    let mut height = TAB + 8.;
    let mut body = col()
        .key(format!("tune-radio-{station}"))
        .w_full()
        .child(line);
    if let Some(choice) = q.tuning_failed {
        height += TAB + 4.;
        let retry = button::words(
            Inks::lit(&look),
            &look,
            Say::new("tune-retry", &s.tr("Try again")),
            false,
        )
        .focus_ring(2., 4., look.ink)
        .on_press(move |s: &mut State, tx: &mut Tx| {
            if tx.focus_visible() {
                let key = format!("tune-{choice}");
                tx.scroll_into_view_in(STRIP, key.clone());
                tx.focus_when_shown_in(STRIP, key, true);
            }
            retry(s, station, choice);
        });
        let words = s.tr("Couldn't tune the radio");
        let text = say(&words, Type::SecondLine, look.ink2)
            .grow(1.)
            .min_w(0.)
            .wrap()
            .max_lines(2)
            .help_when_truncated(&words);
        body = body.child(motion::pane(
            row()
                .key("tune-problem")
                .mt(4.)
                .w_full()
                // Use four points of the lower gap for a second line.
                .h(TAB + 4.)
                .px(ROW_REACH)
                .gap(8.)
                .center_y()
                .child(text)
                .child(retry),
            still,
        ));
    }
    Some((body, height))
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn a_narrower_radio_reveals_focus_then_selection_and_respects_manual_scroll() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for focus in [true, false] {
        let mut s = crate::probe::start("still-recorded-queue", true).unwrap();
        let tuning = s.player.as_mut().unwrap().queue.tuning.as_mut().unwrap();
        std::sync::Arc::make_mut(tuning).selected = if focus { 0 } else { 4 };
        let mut rt = crate::probe::reduced(s, (480., 600.));
        if focus {
            rt.update(|_, tx| tx.focus("tune-4", true));
            rt.step_headless(0.1);
        }
        rt.update(|s, _| s.settings.zoom = 150);
        rt.step_headless(0.1);
        if focus {
            assert_eq!(rt.presented_focus_key(), Some("tune-4"));
        }
        let [left, _, width, _] = rt.presented(STRIP).unwrap().0;
        let [x, _, w, _] = rt.presented("tune-4").unwrap().0;
        assert!(
            x >= left + FADE - 1. && x + w <= left + width - FADE + 1.,
            "choice {x} + {w} behind arrows in {left} + {width}, focused {focus}"
        );
        rt.update(|_, tx| tx.scroll_to_instant(STRIP, 0., 0.));
        rt.step_headless(0.2);
        rt.update(|s, _| s.player.as_mut().unwrap().queue.tuning_failed = Some(2));
        rt.step_headless(0.2);
        assert!(rt.state.queue.tune_offset < 1., "undid a manual scroll");
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn losing_the_station_folds_its_space_without_leaving_live_choices() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-recorded-queue", true).unwrap();
    s.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
    let mut rt = crate::probe::mount(s, (480., 640.));
    crate::probe::ceilings::settle(&mut rt);
    let top = |rt: &rune::Runtime<State>| rt.presented("queue-songs").unwrap().0[1];
    let start = top(&rt);
    rt.update(|s, _| s.player.as_mut().unwrap().queue.tuning = None);
    rt.step_headless(0.05);
    let between = top(&rt);
    assert!(rt.find("tune-0").is_none());
    crate::probe::ceilings::settle(&mut rt);
    let end = top(&rt);
    assert!(
        start > between && between > end,
        "{start}, {between}, {end}"
    );
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn the_tuning_error_and_retry_both_fit_at_full_zoom() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-recorded-queue", true).unwrap();
    s.settings.zoom = 150;
    s.settings.language = "pt-BR".into();
    crate::i18n::Language::new(&s.settings);
    s.player.as_mut().unwrap().queue.tuning_failed = Some(2);
    let error = s.tr("Couldn't tune the radio");
    let mut rt = crate::shell::app(s).headless_runtime((480., 600.), rune::Env::new(true, 1.));
    rt.frame(0.);
    rt.step_headless(0.5);
    let msg = rt
        .elements()
        .into_iter()
        .find(|e| e.text.as_ref() == Some(&error))
        .unwrap();
    let retry = rt.presented("tune-retry").unwrap().0;
    assert!(!msg.text_cut && msg.rect[0] + msg.rect[2] <= retry[0]);
    assert!(rt.find("tune-retry").is_some());
    rt.update(|s, _| s.player.as_mut().unwrap().queue.tuning_failed = None);
    rt.frame(1. / 120.);
    assert!(rt.find("tune-retry").is_none());
    assert!(!rt.accessibility_tree().nodes.iter().any(|(_, node)| {
        node.author_id() == Some("tune-retry") || node.label() == Some(&error)
    }));
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn retry_tuning_asks_for_a_connection_when_the_catalog_is_offline() {
    use featherplay_controller::controller::UiEvent;
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-recorded-queue", true).unwrap();
    let connected = s.source();
    let mut rt = crate::probe::reduced(s, (480., 600.));
    let mut actions = rt.state.transport.capture_actions();
    rt.update(|s, _| {
        s.transport.catalog.set(Source::Unreachable);
        s.event(UiEvent::Unreachable);
        if !s.queue_visible() {
            s.toggle_queue();
        }
        s.player.as_mut().unwrap().queue.tuning_failed = Some(1);
    });
    rt.step_headless(0.1);
    assert!(matches!(&*rt.state.source(), Source::Unreachable));
    assert!(rt.presented("tune-retry").is_some());
    rt.click("tune-retry");
    rt.frame(0.);
    let reconnects = std::iter::from_fn(|| actions.try_recv().ok())
        .filter(|a| matches!(a, Action::Reconnect))
        .count();
    assert_eq!(reconnects, 1, "Try again left the catalog offline");
    rt.update(|s, _| {
        s.transport.catalog.set((*connected).clone());
        s.event(UiEvent::Account { signed_in: true });
        s.event(UiEvent::Account { signed_in: true });
    });
    let requests = std::iter::from_fn(|| actions.try_recv().ok())
        .filter(|a| {
            matches!(
                a,
                Action::QueueFrom(QueueAction::Tune { choice: 1, .. }, ..)
            )
        })
        .count();
    assert_eq!(requests, 1, "one retry after the account came back");
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn radio_choices_scroll_and_the_keyboard_asks_for_the_focused_choice() {
    use featherplay_controller::controller::Action;
    use rune::{Key, tooling::HeadlessScopeGuard};
    let _scope = HeadlessScopeGuard::enter();
    for size in [(480., 600.), (1568., 980.)] {
        let s = crate::probe::start("still-recorded-queue", true).unwrap();
        let mut rt = crate::probe::mount(s, size);
        let mut actions = rt.state.transport.capture_actions();
        rt.frame(0.);
        assert!(rt.find("tune-right").is_some());
        assert!(rt.find("tune-left").is_none());
        rt.update(|_, tx| tx.focus("tune-0", true));
        rt.key(Key::Right.into());
        rt.frame(1. / 60.);
        assert!(
            std::iter::from_fn(|| actions.try_recv().ok()).any(|action| matches!(
                action,
                Action::QueueFrom(QueueAction::Tune { choice: 1, .. }, ..)
            ))
        );
        rt.update(|_, tx| tx.scroll_to_instant(STRIP, 9999., 0.));
        for _ in 0..30 {
            rt.frame(1. / 60.);
        }
        assert!(rt.find("tune-left").is_some());
        assert!(rt.find("tune-right").is_none());
        rt.update(|s, _| s.player.as_mut().unwrap().queue.tuning_failed = Some(1));
        rt.frame(0.);
        assert!(rt.find("tune-retry").is_some());
        rt.update(|_, tx| tx.focus("tune-retry", true));
        rt.frame(0.);
        assert_eq!(rt.presented_focus_key(), Some("tune-retry"));
        crate::probe::press(&mut rt, Key::Enter);
        rt.update(|s, _| s.player.as_mut().unwrap().queue.tuning_failed = None);
        for _ in 0..60 {
            rt.frame(1. / 60.);
        }
        assert_eq!(rt.presented_focus_key(), Some("tune-1"));
        let [left, _, width, _] = rt.presented(STRIP).unwrap().0;
        let [x, _, w, _] = rt.presented("tune-1").unwrap().0;
        assert!(x >= left && x + w <= left + width);
        rt.update(|s, _| s.player.as_mut().unwrap().queue.tuning = None);
        rt.frame(0.);
        assert!(rt.find(STRIP).is_none());
    }
}
