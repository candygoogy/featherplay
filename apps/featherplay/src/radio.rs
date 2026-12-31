//! Broadcast status replaces the song clock. Never infer a live broadcast
//! from a missing duration, which is common for songs still being resolved.
use featherplay_core::{i18n, live::LiveState, model::Track};
use rune::{Color, El, row};

#[cfg(all(test, feature = "probe"))]
mod tests;

use crate::State;
use crate::ui::{Icon, motion, parts, tokens::Type};

impl State {
    pub(crate) fn live(&self) -> Option<LiveState> {
        self.player.as_ref()?.live()
    }
}

pub(crate) fn status(state: LiveState) -> &'static str {
    use LiveState::*;
    const WEAK: &str = /* tr */ "Weak connection";
    const UNAVAILABLE: &str = /* tr */ "Station unavailable";
    match state {
        Connecting => "Connecting…",
        Live => "Live",
        WeakNetwork => WEAK,
        Reconnecting => "Reconnecting…",
        Paused => "Paused",
        Offline => "No connection",
        Ended => "Station ended",
        NoLongerLive => "No longer live",
        Unavailable => UNAVAILABLE,
    }
}

pub(crate) fn finished(state: Option<LiveState>) -> Option<&'static str> {
    state.filter(|s| s.ended()).map(status)
}

pub(crate) fn play(state: LiveState) -> &'static str {
    if state == LiveState::Paused {
        /* tr */
        "Resume live"
    } else if state.ended() {
        status(state)
    } else if state.stopped() {
        /* tr */
        "Try again"
    } else {
        "Pause"
    }
}

pub(crate) fn row_state(
    s: &State,
    track: &Track,
    current: bool,
    label: &mut String,
) -> Option<LiveState> {
    if !track.is_live() {
        return None;
    }
    let state = s
        .live()
        .filter(|state| {
            current || (state.stopped() && s.current().is_some_and(|t| t.id == track.id))
        })
        .unwrap_or(LiveState::Live);
    label.push_str(" · ");
    label.push_str(&s.tr(status(state)));
    Some(state)
}

pub(crate) fn badge(state: LiveState, ink: Color) -> El {
    let label = i18n::text("", status(state));
    let width = parts::slots::wide(label, Type::Label.style(), 0.) + 20.;
    row()
        .center_y()
        .gap(5.)
        .size(width, 18.)
        .role("text")
        .label(label)
        .child(Icon::Radio.element(15., ink).a11y_hidden())
        .child(
            parts::say(label, Type::Label, ink)
                .shrink()
                .min_w(0.)
                .a11y_hidden(),
        )
}

pub(crate) fn transport(state: LiveState, ink: Color, reduced: bool) -> El {
    let line = badge(state, ink).key(format!("station-{state:?}"));
    motion::answers(line, reduced)
}

pub(crate) const NO_LYRICS: &str = /* tr */ "Live radio has no lyrics";

pub(crate) fn above_title(s: &State, ink: Color) -> Option<El> {
    let state = s.live()?;
    (!crate::lyrics::controls_visible(s))
        .then(|| transport(state, ink, s.wheel.reduced.get()).pb(5.))
}
