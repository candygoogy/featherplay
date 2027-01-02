//! The words on the song's page: what they are now, and where they go.
use std::sync::Arc;
use std::time::Duration;

use featherplay_core::model::TrackId;
use featherplay_core::tr;
use featherplay_lyrics::tap::Timing;
use rune::{Cx, El, Key, RetainedRegion, Tx, el, row};

use super::lookup::{self, Sheet};
use super::page::{Body, Goal, Host, Over, Page, Place, Stage, Words};
use super::panel::{self, Match};
use super::{Of, press_line_of, reload, stands, view};
use crate::State;
use crate::song::ground::Spread;
use crate::song::measure::Measures;
use crate::ui::motion::Motion;
use crate::ui::parts;
use crate::ui::tokens::Type;

/// What the page last got its words from.
#[derive(Clone)]
struct Made {
    of: Of,
    song: Option<TrackId>,
    state: Match,
    sheet: Option<Arc<Sheet>>,
    revision: u64,
    timing: Timing,
    length: Option<Duration>,
    /// Lines from another version, timed by hand.
    tapped: bool,
}

impl PartialEq for Made {
    fn eq(&self, other: &Self) -> bool {
        let sheet = |made: &Self| made.sheet.as_ref().map(Arc::as_ptr);
        sheet(self) == sheet(other)
            && (self.of, &self.song, self.state, self.revision, self.tapped)
                == (
                    other.of,
                    &other.song,
                    other.state,
                    other.revision,
                    other.tapped,
                )
            && (self.timing, self.length) == (other.timing, other.length)
    }
}

#[derive(Default)]
pub(super) struct Mount {
    page: Page,
    /// Its lines change without a new view of all around them.
    region: RetainedRegion,
    made: Option<Made>,
    /// Lines could be seen with what is added to them.
    added: bool,
}

impl Mount {
    pub(super) fn forget(&mut self) {
        self.page.forget();
        self.made = None;
    }

    pub(super) fn bookmark(&self) -> Option<super::page::Bookmark> {
        self.page.bookmark()
    }

    /// What the lines on the page belong to.
    fn of(&self) -> Of {
        self.made.as_ref().map_or_else(Of::default, |made| made.of)
    }
}

pub(super) fn length(s: &State) -> Option<Duration> {
    s.current().and_then(|track| track.duration)
}

fn body(s: &State) -> Body {
    let l = &s.lyrics;
    let key = l
        .request
        .as_ref()
        .map_or_else(String::new, |r| r.id.0.clone());
    let sheet = match (panel::status(s), &l.sheet) {
        (Match::Failed, Some(sheet)) if sheet.outage => return Body::Down(key),
        (Match::Failed, _) => return Body::Failed(key),
        (Match::Missing, _) => return Body::Missing(key, super::missing()),
        (Match::Found, Some(sheet)) => sheet,
        _ => return Body::Looking(key),
    };
    let lines = l.lines();
    let words = if lines.is_empty() {
        Words::plain(&key, &sheet.plain)
    } else {
        Words::new(&key, lines, &sheet.words, l.timing, length(s)).with_answers(&sheet.answers)
    };
    let foot = !sheet.credit.is_empty() || sheet.by.is_some() || l.tapped;
    let words = words
        .with_added(&l.extra.romanized, &l.extra.translated)
        .with_foot(foot || !l.timing.is_identity());
    Body::Words(words.into())
}

/// Give the page the words, and move them. Whether the view changed.
pub(crate) fn poll_page(
    s: &mut State,
    tx: &mut Tx,
    at: Option<(&Measures, Motion, Option<Spread>, Option<Over>)>,
) -> bool {
    // The window's size decides about these, which asks for no lookup.
    let mut ended = super::end_taps(s);
    if s.lyrics.language && matches!(crate::song::words(s), crate::song::Words::Hidden) {
        super::menu::close(s);
        ended = true;
    }
    let added = super::added_visible(s);
    if std::mem::replace(&mut s.lyrics.mount.added, added) != added {
        lookup::decorate(s);
    }
    let at = at.filter(|(m, ..)| !m.hidden && s.settings.lyrics);
    let Some((measures, drive, open, over)) = at else {
        s.lyrics.mount.page.sleep(tx);
        return ended;
    };
    if !s.scene.words().open() {
        // Keep the last measure and ink, even if a translation arrives while
        // the page is leaving. A reversal can pick up from this drawing.
        s.lyrics.mount.page.rest(tx);
        return ended;
    }
    let made = Made {
        of: s.lyrics.of,
        song: s.current().map(|t| t.id.clone()),
        state: panel::status(s),
        sheet: s.lyrics.sheet.clone(),
        revision: s.lyrics.extra.revision,
        timing: s.lyrics.timing,
        length: length(s),
        tapped: s.lyrics.tapped || s.lyrics.taps.is_some(),
    };
    if s.lyrics.mount.made.as_ref() != Some(&made) {
        let body = body(s);
        s.lyrics.mount.page.show(body);
        s.lyrics.mount.made = Some(made);
    }
    let Some(inks) = s.song.inks() else {
        return ended;
    };
    let player = s.player.as_deref();
    let raised = raised(s);
    let mut place = measures.words;
    if raised > 0. {
        // Keep the voice steady while the viewport and its lower fade move up.
        let bottom = (measures.strip[1] - raised - place.y).max(1.);
        place.hold = (place.hold * place.h / bottom).min(0.5);
        place.h = bottom;
        // A three-row strip at full zoom can leave room for just one row.
        place.ends[0] = place.ends[0].min(bottom * 0.25);
        place.ends[1] = place.ends[1].min((bottom - 92.).max(bottom * 0.75));
        place.size = place.size.min((bottom * 0.4).max(17.));
        if let Some(foot) = &mut place.pair {
            *foot = bottom - 6.;
        }
    }
    let stage = Stage {
        inks,
        place,
        drive,
        open,
        over,
        due: s.controls.names.due * 1000.,
        side: s.controls.names.from,
        reduced: s.wheel.reduced.get(),
        raised,
        pair: super::immersive(s) && super::karaoke(s),
        effects: super::effects(s),
        romanized: s.settings.lyrics_romanization,
        translated: s.settings.lyrics_translation,
        seen: true,
        position_ms: s.position_ms as f64,
        playing: player.is_some_and(|p| p.playing),
        running: player.is_some_and(|p| p.audible && p.playing && !p.loading),
        speed: player.map_or(1., |p| f64::from(p.speed.clamp(0.1, 4.))),
        act: super::act(s),
    };
    if let Some((of, mark)) = s.lyrics.panel.large.take()
        && of == s.lyrics.of
    {
        s.lyrics.mount.page.read_from(mark);
    }
    // A compact opening masks individual lines. The wider one moves the
    // whole column, but both can leave the bindings alone until they rest.
    s.lyrics.mount.page.live = s.scene.words().moving();
    let mount = &mut s.lyrics.mount;
    let dirty = mount.page.poll(&stage, tx);
    if mount.page.redraws_alone() && !ended && mount.region.is_mounted() {
        tx.invalidate_region(mount.region.token());
        return false;
    }
    dirty || ended
}

/// What the strip that times the words takes, as high as it was drawn, with the
/// gap above it.
pub(crate) fn raised(s: &State) -> f32 {
    if s.lyrics.fit || s.lyrics.taps.is_some() {
        let height = s.lyrics.strip_size.0.get()[3];
        // On the opening frame, allow for three rows until Rune measures them.
        let wraps = s.class() == crate::ui::size::Class::Narrow || s.scene.card().open();
        let rows = if height == 0. && wraps {
            128.
        } else {
            height.max(52.)
        };
        rows + 8.
    } else {
        0.
    }
}

/// How opaque this line was drawn on the page.
pub(crate) fn page_opacity(s: &State, line: usize) -> f32 {
    let mount = &s.lyrics.mount;
    if stands(s, mount.of()) {
        mount.page.opacity(line)
    } else {
        0.
    }
}

/// Whether this line was drawn where it can be read, beside or above the strip.
pub(super) fn clear(s: &State, line: usize) -> bool {
    let mount = &s.lyrics.mount;
    stands(s, mount.of()) && mount.page.clear(line, s.lyrics.strip_size.0.get())
}

/// Where the words lie that are on the page.
pub(crate) fn page_place(s: &State) -> Option<Place> {
    s.lyrics.mount.page.place()
}

/// The list the words on the page scroll in.
#[cfg(all(test, feature = "probe"))]
pub(crate) fn page_list(s: &State) -> String {
    s.lyrics.mount.page.list().expect("no words on the page")
}

/// The wheel turned over a list, which may be the page's.
pub(super) fn wheel(s: &mut State, list: &str, tx: &mut Tx) {
    s.lyrics.mount.page.wheel(list, tx);
}

/// Go back to the line that is sung.
pub(super) fn follow(s: &mut State) {
    s.lyrics.mount.page.follow();
}

pub(crate) fn page_view(s: &State) -> El {
    if !s.scene.words().open() && !stands(s, s.lyrics.mount.of()) {
        return el();
    }
    let region = &s.lyrics.mount.region;
    let page = region.view("now-words-slot", |s: &State, _: &mut Cx<State>| drawn(s));
    page.absolute(0., 0.).w_full().h_full()
}

fn drawn(s: &State) -> El {
    let host = Host {
        page: |s: &mut State| &mut s.lyrics.mount.page,
        press: |s, goal, _, tx| {
            // It does what it said when it began, or nothing. A key and a screen
            // reader have no point, and begin nothing.
            if tx.press_point().is_some() && s.lyrics.pressed != super::act(s) {
                return;
            }
            let of = s.lyrics.mount.of();
            match goal {
                Goal::Line(line) => press_line_of(s, of, line),
                Goal::After(line) if s.lyrics.taps.is_none() => press_line_of(s, of, line),
                Goal::After(_) => {}
            }
        },
        hold: |s, down, tx| {
            // Nothing that is drawn depends on it.
            tx.live_only();
            if down {
                s.lyrics.pressed = super::act(s);
            }
        },
        // While lines are tapped, Enter marks the next one, whichever has the focus.
        key: |s, event, tx| {
            let taken = s.lyrics.taps.is_some() && event.key == Key::Enter;
            if taken {
                crate::shell::key(s, event, tx);
            }
            taken
        },
        retry: |s, _| reload(s),
        menu: |s, line| {
            let of = s.lyrics.mount.of();
            if stands(s, of) {
                s.lyrics.asked = Some((of, line));
                s.lyrics.language = false;
                s.lyrics.menu = true;
            }
        },
        copy: |s, text| {
            if stands(s, s.lyrics.mount.of()) {
                super::menu::to_clipboard(text);
            }
        },
        scroll: |key| crate::wheel::listen(crate::ui::plain_scroll(key), key),
    };
    let more = |note| more(s, note);
    s.lyrics.mount.page.view(&s.look, host, &more)
}

fn more(s: &State, note: bool) -> El {
    let (Some(sheet), Some(inks)) = (&s.lyrics.sheet, s.song.inks()) else {
        return el();
    };
    if !note {
        let row = row().key("lyrics-sources").center_y().gap(4.);
        return view::credits(s, sheet, row, inks.quiet);
    }
    let say = |text: &str| {
        parts::say(text, Type::SecondLine, inks.quiet)
            .key("lyrics-status")
            .help_when_truncated(text)
    };
    if !sheet.failed {
        return row().child(say(tr!("These lyrics aren't synced to the song.")));
    }
    let why = tr!("Synced lyrics are unavailable right now. Showing plain lyrics instead.");
    row()
        .key("lyrics-error")
        .center_y()
        .gap(10.)
        .child(say(why).shrink().min_w(0.))
        .child(view::again(s, parts::float::action))
}
