//! All lyrics surfaces use the player's projected position. The only background
//! jobs here are cancellable lookups and ordered writes of per-song choices.
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use featherplay_controller::{
    catalog::Source,
    controller::{AccountAction, Action, Change},
    task,
};
use featherplay_core::{model::TrackId, sync::LockExt};
use featherplay_lyrics::{
    Line,
    tap::{self, Tap, Timing},
};
use featherplay_store::{
    LyricsChoice, LyricsChoices, LyricsPick, Paths,
    lyrics_choices::{MAX_NUDGE_MS, MAX_OFFSET_MS},
};

use crate::{Page, State};
use lookup::Sheet;
pub(crate) use lookup::language;

pub(crate) mod discord;
mod immersive;
mod lookup;
mod menu;
mod motion;
mod mount;
mod options;
pub(crate) mod page;
mod panel;
#[cfg(all(test, feature = "probe"))]
pub(crate) use menu::open_song_menu;
pub(crate) use menu::{Stand, chooser, languages, line_menu, timing, to_clipboard, tools};
#[cfg(all(test, feature = "probe"))]
pub(crate) use mount::page_list;
pub(crate) use mount::{page_opacity, page_place, page_view, poll_page, raised};
#[cfg(all(test, feature = "probe"))]
pub(crate) use options::open as choose;
pub(crate) use panel::{
    Match, covered, destination, entering, failure, from_bar, none, peek, poll_panel, searched,
    showing, status, sung, toggle,
};
#[cfg(all(test, feature = "probe"))]
pub(crate) mod regressions;
#[cfg(feature = "probe")]
mod sample;
mod strip;
mod sweep;
mod view;

#[cfg(all(windows, not(feature = "probe")))]
pub(crate) use immersive::full_screen_changes;
pub(crate) use immersive::{
    controls_ink, controls_visible, immersive_key, immersive_surface, poll_immersive,
};
pub(crate) use motion::{poll_follow, wheel};
#[cfg(all(windows, not(feature = "probe")))]
pub(crate) use strip::{attach, retry};
#[cfg(not(feature = "probe"))]
pub(crate) use strip::{attach_first, flush_place, release, restore};
#[cfg(feature = "probe")]
pub(crate) use strip::{desktop, poll_desktop};
pub(crate) use strip::{edit_desktop, set_desktop, tick};
pub(crate) use sweep::poll_sweep;
pub(crate) use view::side;

#[derive(Clone, PartialEq, Eq)]
struct Request {
    id: TrackId,
    library: bool,
    words: bool,
    online: bool,
    fixture: bool,
}

fn online(source: &Source) -> bool {
    !cfg!(feature = "probe") && matches!(source, Source::Live(_) | Source::SignedOut(_))
}

/// The song and the lines that a row, a menu or the strip that times them was
/// made for. It acts on no others.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Of(u64);

/// What a press on a line does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum Act {
    #[default]
    Seek,
    /// It says that the line starts now.
    Tap,
    /// Only the host of the room goes to another place.
    Nothing,
}

struct Job(tokio::task::JoinHandle<()>);

impl Drop for Job {
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct Saved(Arc<Mutex<Choices>>);

struct Choices {
    songs: LyricsChoices,
    queued: bool,
}

impl Saved {
    fn new(songs: LyricsChoices) -> Self {
        Self(Arc::new(Mutex::new(Choices {
            songs,
            queued: false,
        })))
    }

    fn get(&self, id: &str) -> LyricsChoice {
        self.0.lock_or_recover().songs.get(id)
    }

    // At most one job waiting behind a slow disk write. Give it the latest
    // choices when it runs, even if the lyrics panel has since closed.
    fn update(
        &self,
        edit: impl FnOnce(&mut LyricsChoices),
    ) -> Option<impl FnOnce() + Send + 'static> {
        let mut saved = self.0.lock_or_recover();
        edit(&mut saved.songs);
        if std::mem::replace(&mut saved.queued, true) {
            return None;
        }
        let store = self.0.clone();
        Some(move || {
            let snapshot = {
                let mut saved = store.lock_or_recover();
                saved.queued = false;
                saved.songs.clone()
            };
            if let Err(e) = snapshot.save() {
                featherplay_controller::log!("lyrics choices: {e}");
            }
        })
    }
}

#[derive(Default)]
pub(crate) struct Lyrics {
    panel: panel::Panel,
    request: Option<Request>,
    of: Of,
    generation: u64,
    loading: Option<Job>,
    /// LRCLIB was out, and is asked once more while the song shows.
    later: Option<Job>,
    /// The words that show are looked up again, and stay until others come.
    again: bool,
    sheet: Option<Arc<Sheet>>,
    non_latin: bool,
    needs_reading: bool,
    cache: VecDeque<(Request, Arc<Sheet>)>,
    saved: Option<Saved>,
    local: HashMap<TrackId, LyricsChoice>,
    timing: Timing,
    endings: std::cell::RefCell<Endings>,
    tapped: bool,
    taps: Option<Vec<Tap>>,
    /// What the last press by hand on a line was to do when it began.
    pressed: Act,
    held: Option<(Arc<Sheet>, bool)>,
    follow: motion::Follow,
    sweep: sweep::Sweep,
    sweeping: bool,
    /// What was requested. On Windows the host changes mode between turns.
    immersive: bool,
    native_full: std::cell::Cell<Option<bool>>,
    /// The window was narrow before it filled the screen.
    small: bool,
    controls: immersive::Controls,
    karaoke: bool,
    menu: bool,
    language: bool,
    hangs: Option<menu::Hangs>,
    /// The line whose own menu it is.
    asked: Option<(Of, page::Asked)>,
    /// The strip that times the words is open, and where it was drawn.
    fit: bool,
    strip_size: menu::Drawn,
    mount: mount::Mount,
    picker: options::Picker,
    extra: lookup::Decorations,
    /// One brief failure notice per playing song, even if the view closes.
    pub(crate) failure_notified: bool,
    strip: strip::Host,
    pub(crate) published: Option<discord::Published>,
    pub(crate) quiet_reply: bool,
}

/// Keep only the stamps where a line fades before the next one starts.
/// Offsets and new timings change them. Playing or seeking does not.
#[derive(Default)]
struct Endings {
    source: Option<(u64, u64, Timing, bool)>,
    by_stamp: Vec<(Duration, u64)>,
}

/// The line numbers on the side include empty rows in a plain sheet.
fn printed(sheet: &Sheet) -> impl ExactSizeIterator<Item = &str> + DoubleEndedIterator + Clone {
    let count = if sheet.lines.is_empty() {
        sheet.plain.len()
    } else {
        sheet.lines.len()
    };
    (0..count).map(|i| {
        if sheet.lines.is_empty() {
            sheet.plain[i].as_str()
        } else {
            sheet.lines[i].text.as_str()
        }
    })
}

impl Lyrics {
    fn leave_immersive(&mut self) {
        self.immersive = false;
    }

    /// Another song, or other lines: what was open for the last ones closes.
    fn turn_over(&mut self) {
        self.of.0 = self.of.0.wrapping_add(1);
        self.fit = false;
        if self.asked.take().is_some() || self.language {
            self.language = false;
            self.menu = false;
        }
    }

    fn clear(&mut self) {
        self.turn_over();
        self.renew();
        self.again = false;
        self.sheet = None;
        self.sweep.clear();
        self.request = None;
        self.extra.clear();
        self.tapped = false;
        self.timing = Timing::default();
        self.follow.reset();
    }

    /// Look for this song's words again. What can be read stays.
    fn renew(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        (self.loading, self.later) = (None, None);
        self.again = true;
        self.sheet.take_if(|sheet| sheet.rank() == 0);
        self.picker.close();
        self.taps = None;
        self.held = None;
    }

    /// Whether the words that show are better than what came for them so far,
    /// or than what is left after a failure.
    fn stays(&self, sheet: &Sheet, done: bool) -> bool {
        let old = self.sheet.as_ref().map_or(0, |old| old.rank());
        self.again
            && if done {
                sheet.failed && sheet.rank() < old
            } else {
                sheet.rank() <= old
            }
    }

    fn choice(&self) -> LyricsChoice {
        self.request
            .as_ref()
            .map(|key| self.choice_of(&key.id, key.fixture))
            .unwrap_or_default()
    }

    fn choice_of(&self, id: &TrackId, fixture: bool) -> LyricsChoice {
        if !fixture && let Some(songs) = &self.saved {
            return songs.get(&id.0);
        }
        self.local.get(id).cloned().unwrap_or_default()
    }

    fn save(&mut self, choice: LyricsChoice) {
        if let Some(key) = &self.request {
            let (id, fixture) = (key.id.clone(), key.fixture);
            self.save_for(id, fixture, choice);
        }
    }

    fn save_for(&mut self, id: TrackId, fixture: bool, choice: LyricsChoice) {
        if fixture || cfg!(feature = "probe") {
            self.local.insert(id, choice);
        } else if let Some(store) = &self.saved
            && let Some(write) = store.update(|songs| songs.set(&id.0, choice))
        {
            task::write_in_order(write);
        }
    }

    fn set_timing(&mut self, mut timing: Timing, tapped: bool) {
        let max = i64::from(MAX_OFFSET_MS);
        timing.offset_ms = timing.offset_ms.clamp(-max, max);
        self.timing = timing;
        self.tapped = tapped;
        // Resetting a fitted version can make its copied lines untimed again.
        self.check_karaoke();
        self.save(LyricsChoice {
            nudge_ms: timing.offset_ms as i32,
            speed: timing.speed,
            tapped,
            ..self.choice()
        });
    }

    fn nudge(&mut self, direction: i64) {
        let mut timing = self.timing;
        let limit = i64::from(MAX_NUDGE_MS).max(timing.offset_ms.abs());
        timing.offset_ms = (timing.offset_ms + direction.signum() * 500).clamp(-limit, limit);
        self.set_timing(timing, self.tapped);
    }

    fn lines(&self) -> &[Line] {
        let Some(sheet) = &self.sheet else { return &[] };
        if self.tapped || self.taps.is_some() {
            sheet.tappable()
        } else {
            &sheet.lines
        }
    }

    fn karaoke_ready(&self) -> bool {
        // The tap editor also displays copied lines before a fit has been saved.
        self.sheet.as_ref().is_some_and(|sheet| {
            !sheet.lines.is_empty() || (self.tapped && !sheet.tappable().is_empty())
        })
    }

    fn check_karaoke(&mut self) {
        if !self.karaoke_ready() {
            self.karaoke = false;
        }
    }

    fn show(&mut self, sheet: Arc<Sheet>, done: bool) {
        self.again = false;
        if !self
            .sheet
            .as_ref()
            .is_some_and(|old| Arc::ptr_eq(old, &sheet))
        {
            let same = self.sheet.as_ref().is_some_and(|old| {
                old.tappable() == sheet.tappable()
                    && old.lines.is_empty() == sheet.lines.is_empty()
                    && old.plain == sheet.plain
            });
            if !same {
                self.turn_over();
                if let Some(old) = &self.sheet
                    && old.lines.is_empty() == sheet.lines.is_empty()
                {
                    let (before, after) = (printed(old), printed(&sheet));
                    let read = self.follow.bookmark().and_then(|mark| {
                        mark.after(before.clone().nth(mark.line)?, after.clone().enumerate())
                    });
                    self.follow.wording.revise(before, after);
                    self.panel.side = read.map(|m| (self.of, m));
                }
            }
            // Inspect the script once per answer, outside the playback tick.
            let mut native = sheet
                .lines
                .iter()
                .map(|line| &line.text)
                .chain(&sheet.plain)
                .enumerate()
                .filter(|(_, line)| featherplay_lyrics::enrich::has_non_latin(line))
                .peekable();
            self.non_latin = native.peek().is_some();
            self.needs_reading = native.any(|(i, _)| sheet.local_reading(i).is_none());
            self.sheet = Some(sheet);
            self.sweep.clear();
            self.extra.turn();
        }
        if done {
            self.check_karaoke();
        }
    }

    fn next_sung(&self, ms: u64) -> Option<usize> {
        let start = self.started(ms);
        self.lines()[start..]
            .iter()
            .position(|line| !line.text.trim().is_empty())
            .map(|i| start + i)
    }

    fn started(&self, ms: u64) -> usize {
        let position = Duration::from_millis(ms);
        self.lines()
            .partition_point(|line| self.timing.to_song(line.start) <= position)
    }

    /// Of several lines at the same time, keep a sung line ahead of its
    /// pronunciation, even as the light goes out.
    fn voice(&self, last: usize) -> usize {
        let lines = self.lines();
        let words = self.sheet.as_ref().map_or(&[][..], |sheet| &sheet.words);
        (0..=last)
            .rev()
            .take_while(|&i| lines[i].start == lines[last].start)
            .find(|&i| words.get(i).is_some_and(|parts| !parts.is_empty()))
            .unwrap_or(last)
    }

    fn active(&self, ms: u64) -> Option<usize> {
        let line = self.voice(self.started(ms).checked_sub(1)?);
        let lines = self.lines();
        if lines[line].text.trim().is_empty() || self.ending(line).is_some_and(|end| ms >= end) {
            return None;
        }
        Some(line)
    }

    // A blank stamp has no words to anchor the scroll. Keep the last verse
    // in place even when seeking straight into the silence.
    fn following(&self, ms: u64) -> (Option<usize>, Option<usize>) {
        let active = self.active(ms);
        let anchor = active.or_else(|| {
            self.lines()[..self.started(ms)]
                .iter()
                .rposition(|line| !line.text.trim().is_empty())
                .map(|last| self.voice(last))
        });
        (active, anchor)
    }

    /// Discord follows the song even with all the windows closed. The side
    /// panel needs the same answer when a seek lands inside an instrumental.
    fn ending(&self, line: usize) -> Option<u64> {
        let lines = self.lines();
        let source = (
            self.generation,
            self.extra.revision,
            self.timing,
            self.tapped || self.taps.is_some(),
        );
        let mut ends = self.endings.borrow_mut();
        if ends.source != Some(source) {
            ends.by_stamp = page::endings(lines, &self.sheet.as_ref()?.words, self.timing);
            ends.source = Some(source);
        }
        let stamp = lines[line].start;
        let i = ends
            .by_stamp
            .binary_search_by_key(&stamp, |&(t, _)| t)
            .ok()?;
        Some(ends.by_stamp[i].1)
    }

    pub(crate) fn next_change(&self, ms: u64, words: bool) -> Option<u64> {
        let release = self.active(ms).and_then(|i| self.ending(i));
        self.next_cue(ms, words).into_iter().chain(release).min()
    }

    // A sleeping window only needs to know when the displayed text will
    // change. Part starts may overlap or arrive out of order.
    pub(crate) fn next_cue(&self, ms: u64, words: bool) -> Option<u64> {
        let active = self.active(ms);
        let at = |t| self.timing.to_song(t).as_millis() as u64;
        let next = self.lines().get(self.started(ms)).map(|l| at(l.start));
        if words && let Some(parts) = active.and_then(|i| self.sheet.as_ref()?.words.get(i)) {
            parts
                .iter()
                .map(|p| at(p.start))
                .filter(|&t| t > ms)
                .chain(next)
                .min()
        } else {
            next
        }
    }

    fn sung(&self, active: Option<usize>, ms: u64) -> usize {
        let Some(parts) = active.and_then(|i| self.sheet.as_ref()?.words.get(i)) else {
            return 0;
        };
        let position = Duration::from_millis(ms);
        parts
            .iter()
            .filter(|part| self.timing.to_song(part.start) <= position)
            .count()
    }
}

pub(crate) fn immersive(s: &State) -> bool {
    s.page.is_stage()
        && s.settings.lyrics
        && s.lyrics.native_full.get().unwrap_or(s.lyrics.immersive)
}

fn requested(s: &State) -> bool {
    s.page.is_stage() && s.settings.lyrics && s.lyrics.immersive
}

/// Rune syncs the window mode alongside the proposed viewport, before painting
/// it. Keep the old page, including its panel, until that same view.
pub(crate) fn window_mode(s: &State, cx: &rune::Cx<State>) {
    let attached = cfg!(all(windows, not(feature = "probe"))) && s.desktop.window.is_some();
    if attached || s.lyrics.native_full.get().is_some() {
        s.lyrics.native_full.set(Some(cx.is_full_screen()));
    }
}

/// Whether the words have the page to themselves.
pub(crate) fn karaoke(s: &State) -> bool {
    s.lyrics.karaoke && showing(s)
}

/// Bring the cover back to words that had the page alone. Whether they had.
pub(crate) fn leave_alone(s: &mut State) -> bool {
    let alone = karaoke(s);
    if alone {
        s.lyrics.karaoke = false;
    }
    alone
}

#[cfg(feature = "probe")]
pub(crate) fn ready(s: &State) -> bool {
    s.lyrics.loading.is_none()
}

#[cfg(feature = "probe")]
pub(crate) fn preview_immersive(s: &mut State) {
    s.lyrics.immersive = true;
}

/// Give every word of the shown lines a time of its own.
#[cfg(feature = "probe")]
pub(crate) fn time_words(s: &mut State) {
    let mut sheet = Sheet::default();
    sheet.lines = s.lyrics.lines().to_vec();
    for (i, line) in sheet.lines.iter().enumerate() {
        let next = sheet.lines.get(i + 1).map(|l| l.start);
        let texts: Vec<_> = line.text.split_whitespace().collect();
        let long = next.map_or(Duration::from_secs(3), |next| next - line.start);
        let start = |n: usize| line.start + long * n as u32 / texts.len() as u32;
        let part = |(n, text): (usize, &&str)| featherplay_lyrics::Part {
            start: start(n),
            end: start(n + 1),
            text: text.to_string(),
            spaced: n > 0,
        };
        sheet
            .words
            .push(texts.iter().enumerate().map(part).collect());
    }
    install(s, sheet.into(), true);
}

/// The other states of the words, for pictures.
#[cfg(feature = "probe")]
pub(crate) fn preview_words(s: &mut State, kind: &str) {
    let lines = s.lyrics.lines().iter().map(|l| l.text.clone()).collect();
    let mut sheet = Sheet::default();
    match kind {
        "scripts" | "reading" | "meaning" | "alone" | "original" | "duplicate" | "reading-wait"
        | "reading-failed" | "reading-paused" | "translation-failed" | "translation-same" => {
            return sample::show(s, kind);
        }
        "timed" => return time_words(s),
        "long" => return sample::long(s, 120),
        "looking" => return s.lyrics.sheet = None,
        "plain" => sheet.plain = lines,
        "failed" => sheet.failed = true,
        "outage" => (sheet.failed, sheet.outage) = (true, true),
        // As if Google had answered. Nothing is asked for here.
        "translated" => {
            s.settings.lyrics_translation = true;
            let target = lookup::language(&s.settings.lyrics_translation_target);
            let line = |i| (i % 5 != 3).then(|| "What it says in another language".into());
            return lookup::answer(s, Some(target), line);
        }
        "come" => {
            sheet.lines = (0..9)
                .map(|n| Line {
                    start: Duration::from_secs(4 * n),
                    text: "A line that came a while after its song".into(),
                })
                .collect();
        }
        _ => {}
    }
    s.lyrics.show(sheet.into(), true);
}

pub(crate) fn exit_immersive(s: &mut State) -> bool {
    let active = requested(s);
    s.lyrics.leave_immersive();
    active
}

/// One step back leaves full screen. Until the host draws the window
/// again, another press still belongs to the same full-screen control.
pub(crate) fn back_from_full_screen(s: &mut State) -> bool {
    exit_immersive(s) || immersive(s)
}

pub(crate) fn reset(s: &mut State) {
    // The local timing file is per PC. Keep any queued writes and the window
    // handle, but no session's results or pending callbacks.
    clear(s);
    s.lyrics.cache.clear();
    s.lyrics.extra.forget();
    s.lyrics.failure_notified = false;
    s.lyrics.local.clear();
    s.lyrics.leave_immersive();
    s.lyrics.karaoke = false;
    menu::close(s);
    s.lyrics.mount.forget();
    s.lyrics.strip.hide();
}

fn clear(s: &mut State) {
    s.withdraw_of(crate::messages::Topic::Translation);
    s.withdraw_of(crate::messages::Topic::Romanization);
    s.lyrics.clear();
}

/// Whether the sung words glow and the lines around them blur. The setting alone
/// does not do it.
pub(crate) fn effects(s: &State) -> bool {
    s.settings.lyrics_effects
        && s.settings.renderer == featherplay_store::Renderer::Gpu
        && !s.theme.high_contrast
        && s.song.graphics()
}

// The desktop strip can also be visible without any of the player's pages.
fn lines_visible(s: &State) -> bool {
    // The song's Lyrics switch and menu need the lookup result even on Cover.
    (!s.hidden && s.page.is_stage())
        || crate::queue::side_lyrics(s)
        || crate::mini::expanded(s)
        || panel::peeking(s)
}

/// The cover still needs both switches and their tips. A panel, another
/// window or an edit may need the actual lines or the lookup result too.
fn buttons_only(s: &State) -> bool {
    crate::song::fixed_cover(s)
        && !crate::queue::side_lyrics(s)
        && !crate::mini::expanded(s)
        && !desktop_visible(s)
        && !panel::peeking(s)
        && !s.lyrics.again
        && !s.lyrics.menu
        && !s.lyrics.fit
        && s.lyrics.asked.is_none()
        && s.lyrics.taps.is_none()
        && !s.lyrics.picker.visible(s)
}

/// Whether the lines can be read and pressed on the song's page.
pub(crate) fn on_page(s: &State) -> bool {
    !crate::browse::listening::episode(s) && crate::song::words(s) == crate::song::Words::Shown
}

/// Whether they are seen in Up next's own tab.
pub(crate) fn on_side(s: &State) -> bool {
    crate::queue::side_lyrics(s) && !immersive(s) && !s.lyrics.picker.in_side()
}

pub(crate) fn toggle_label(s: &State) -> String {
    s.tr(if on_page(s) {
        "Hide lyrics"
    } else if on_side(s) {
        "Show large lyrics"
    } else {
        "Show lyrics"
    })
}

/// The desktop strip can show additions only with timed lines. The
/// Lyrics button's tip shows only the line itself.
fn added_visible(s: &State) -> bool {
    on_page(s)
        || on_side(s)
        || crate::mini::expanded(s)
        || (desktop_visible(s) && !s.lyrics.lines().is_empty())
}

/// Lines are tapped on the page, and not without seeing them. Whether that ends
/// it here. What was tapped stays.
fn end_taps(s: &mut State) -> bool {
    let ends = s.lyrics.taps.is_some() && !on_page(s);
    if ends {
        finish_taps(s);
    }
    ends
}

fn stands(s: &State, of: Of) -> bool {
    let song = s.lyrics.request.as_ref().zip(s.current());
    s.lyrics.of == of && song.is_some_and(|(key, track)| key.id == track.id)
}

pub(crate) fn act(s: &State) -> Act {
    if s.lyrics.taps.is_some() {
        Act::Tap
    } else if crate::rooms::controls_hidden(s) {
        Act::Nothing
    } else {
        Act::Seek
    }
}

pub(crate) fn desktop_offered(s: &State) -> bool {
    s.settings.lyrics && strip::supported()
}

pub(crate) fn desktop_visible(s: &State) -> bool {
    s.settings.desktop_lyrics.on && desktop_offered(s) && !crate::browse::listening::episode(s)
}

pub(crate) fn missing() -> &'static str {
    "No lyrics for this song"
}

pub(crate) fn sync(s: &mut State) {
    // Nothing a settings file turns on may ask a service before it is saved.
    if crate::preferences::applying_file(s) {
        return;
    }
    crate::browse::listening::sync(s);
    if !s.page.is_stage() || !s.settings.lyrics {
        s.lyrics.leave_immersive();
        s.lyrics.karaoke = false;
        menu::close(s);
        s.lyrics.fit = false;
    }
    end_taps(s);
    if (s.page != Page::Lyrics || !s.settings.lyrics) && !crate::queue::side_lyrics(s) {
        s.lyrics.follow.reset();
    }
    if s.hidden || !s.settings.lyrics || !s.lyrics.picker.visible(s) {
        s.lyrics.picker.close();
    }
    let visible =
        (s.settings.lyrics && lines_visible(s)) || desktop_visible(s) || discord::enabled(s);
    if s.current().is_some_and(|t| !t.allows_lyrics()) {
        s.lyrics.karaoke = false;
        s.lyrics.picker.close();
        if s.lyrics.request.is_some() {
            clear(s);
        }
        tick(s);
        return;
    }
    if !visible || s.current().is_none() {
        // Keep only this song's outgoing lines, until the cover has taken their
        // place or the song has left.
        if !s.hidden
            && s.settings.lyrics
            && s.scene.holds_lyrics()
            && let (Some(key), Some(track)) = (&s.lyrics.request, s.current())
            && key.id == track.id
        {
            return;
        }
        if s.lyrics.request.is_some() {
            clear(s);
        }
        tick(s);
        return;
    }
    let source = s.source();
    let track = s.current().unwrap();
    let key = Request {
        id: track.id.clone(),
        library: s.settings.lyrics_lrclib,
        words: s.settings.lyrics_word_timed,
        online: online(&source),
        fixture: cfg!(feature = "probe") || matches!(&*source, Source::Fixtures(_)),
    };
    let old = s.lyrics.request.as_ref();
    if old != Some(&key) || s.lyrics.again && s.lyrics.loading.is_none() {
        let track = track.clone();
        let switching = old.is_some_and(|old| old.id != key.id);
        if old.is_some() && !switching {
            s.lyrics.renew();
        } else {
            clear(s);
        }
        if !key.words
            && let Some(sheet) = &mut s.lyrics.sheet
            && !sheet.words.is_empty()
        {
            // The lines stay, and light up as a whole.
            Arc::make_mut(sheet).words.clear();
            s.lyrics.sweep.clear();
        }
        s.lyrics.request = Some(key.clone());
        let generation = s.lyrics.generation;
        if !key.fixture && s.lyrics.saved.is_none() {
            let post = s.post();
            s.lyrics.loading = Some(Job(task::boxed_on(&s.transport.runtime, async move {
                let songs = task::blocking(|| LyricsChoices::load(&Paths::resolve())).await;
                post.send(move |s: &mut State| {
                    discord::received(s);
                    if s.lyrics.generation != generation {
                        return;
                    }
                    if let Ok(songs) = songs {
                        s.lyrics.saved = Some(Saved::new(songs));
                        clear(s);
                        sync(s);
                    } else {
                        install(s, Arc::new(Sheet::failed()), true);
                    }
                });
            })));
        } else {
            let choice = s.lyrics.choice();
            s.lyrics.timing = Timing {
                speed: choice.speed,
                offset_ms: choice.nudge_ms.into(),
            };
            s.lyrics.tapped = choice.tapped;
            if let Some((_, sheet)) = s.lyrics.cache.iter().find(|(k, _)| k == &key) {
                s.lyrics.show(sheet.clone(), true);
            } else {
                let post = s.post();
                s.lyrics.loading = Some(Job(task::boxed_on(&s.transport.runtime, async move {
                    if switching && key.online {
                        // Debounce skips. Dropping the job cancels this wait too.
                        tokio::time::sleep(Duration::from_secs(1)).await;
                    }
                    let song = key.id.clone();
                    let unasked = lookup::unasked(choice.pick.as_ref(), &key);
                    let answer = post.clone();
                    let sheet = lookup::fetch(source, track, key, choice.pick).await;
                    post.send(move |s: &mut State| {
                        discord::received(s);
                        if s.lyrics.generation == generation {
                            let buttons = !sheet.failed && !sheet.outage && buttons_only(s);
                            install(s, Arc::new(sheet), true);
                            if buttons {
                                s.song.lyrics_arrived();
                            }
                        }
                    });
                    // The pick shows without waiting, so nothing cut this job short yet.
                    // The next song would: the answer is worth keeping then too.
                    if let Some(record) = unasked {
                        task::spawn_detached(async move {
                            let Some(client) = lookup::LIBRARY.as_ref() else {
                                return;
                            };
                            if let Some(file) = lookup::word_file(client, record).await {
                                answer.send(move |s| time_pick(s, song, record, file));
                            }
                        });
                    }
                })));
            }
        }
    }
    lookup::decorate(s);
    tick(s);
}

/// LRCLIB's word timing for the record picked for `song` (empty: it has none). Kept with
/// the pick for its next play, without changing the lines already shown.
fn time_pick(s: &mut State, song: TrackId, record: u64, file: Arc<str>) {
    let fixture = cfg!(feature = "probe");
    let mut choice = s.lyrics.choice_of(&song, fixture);
    // Another pick, or none, since it was asked for.
    let Some(LyricsPick::Lrclib { id, lyricsfile, .. }) = &mut choice.pick else {
        return;
    };
    if *id != record || lyricsfile.is_some() {
        return;
    }
    let timed = !file.is_empty();
    *lyricsfile = Some(file);
    s.lyrics.save_for(song.clone(), fixture, choice);
    if timed {
        s.lyrics.cache.retain(|(key, _)| key.id != song);
    }
}

fn install(s: &mut State, mut sheet: Arc<Sheet>, done: bool) {
    let l = &mut s.lyrics;
    // "Try again" found nothing at all: the words that were there are the ones.
    if done
        && l.again
        && sheet.rank() == 0
        && !(sheet.failed || sheet.picked)
        && let Some(old) = l.sheet.as_ref().filter(|old| old.failed)
    {
        sheet = old.settled().into();
    }
    // A previous fit belongs to the final match, not a provisional answer.
    let early = l.tapped && !done && (l.sheet.is_none() || l.again);
    let stays = early || l.stays(&sheet, done);
    let again = if done {
        l.loading = None;
        std::mem::take(&mut l.again)
    } else {
        l.again
    };
    if done
        && sheet.outage
        && sheet.rank() == 0
        && !stays
        && (lines_visible(s) || desktop_visible(s))
    {
        lookup::again_later(s);
    }
    let l = &mut s.lyrics;
    if stays {
        return;
    }
    if let Some(old) = &l.sheet
        && old.tappable() != sheet.tappable()
    {
        if l.taps.is_some() {
            l.held = Some((sheet, done));
            return;
        }
        if l.tapped && !again {
            return;
        }
    }
    l.held = None;
    if done
        && !sheet.failed
        && !sheet.retry_words
        && let Some(key) = &l.request
    {
        if l.cache.len() >= 64 {
            l.cache.pop_front();
        }
        l.cache.push_back((key.clone(), sheet.clone()));
    }
    l.show(sheet, done);
    lookup::decorate(s);
    tick(s);
}

fn finish_taps(s: &mut State) {
    let l = &mut s.lyrics;
    let Some(taps) = l.taps.take() else { return };
    if let Some((sheet, done)) = l.held.take() {
        // A delayed provider may have inserted verses. Keep a fit only if
        // every tapped word and its original stamp survived that change.
        let anchors_match = l.sheet.as_ref().is_some_and(|old| {
            !taps.is_empty()
                && taps.iter().all(|tap| {
                    old.tappable()
                        .iter()
                        .any(|line| line.start == tap.lyric && sheet.tappable().contains(line))
                })
        });
        if l.tapped && !anchors_match {
            l.set_timing(Timing::default(), false);
        }
        l.sheet = None;
        install(s, sheet, done);
    } else {
        lookup::decorate(s);
        tick(s);
    }
}

/// The words of the song for the mini player, which draws them in a window of
/// its own and moves them by its own clock.
#[derive(Clone)]
pub(crate) struct MiniLines {
    missing: &'static str,
    key: String,
    sheet: Option<Arc<Sheet>>,
    added: [lookup::Rows; 2],
    timing: Timing,
    length: Option<Duration>,
    pub revision: u64,
    pub synced: bool,
    pub state: Match,
    pub act: Act,
    /// Whether romanized and translated lines are shown.
    pub extras: [bool; 2],
    /// Whether the line that is sung glows, as on the page.
    pub effects: bool,
}

impl PartialEq for MiniLines {
    fn eq(&self, other: &Self) -> bool {
        self.sheet.as_ref().map(Arc::as_ptr) == other.sheet.as_ref().map(Arc::as_ptr)
            && self.missing == other.missing
            && (self.timing, self.length) == (other.timing, other.length)
            && (&self.key, self.revision, self.synced, self.state)
                == (&other.key, other.revision, other.synced, other.state)
            && (self.act, self.extras, self.effects) == (other.act, other.extras, other.effects)
    }
}

impl MiniLines {
    pub fn new(s: &State) -> Self {
        let l = &s.lyrics;
        Self {
            missing: if s.live().is_some() {
                crate::radio::NO_LYRICS
            } else {
                missing()
            },
            key: l
                .request
                .as_ref()
                .map_or_else(String::new, |r| r.id.0.clone()),
            sheet: l.sheet.clone(),
            added: [l.extra.romanized.clone(), l.extra.translated.clone()],
            timing: l.timing,
            length: mount::length(s),
            revision: l.extra.revision,
            synced: !l.lines().is_empty(),
            state: status(s),
            act: act(s),
            extras: [
                s.settings.lyrics_romanization,
                s.settings.lyrics_translation,
            ],
            effects: effects(s),
        }
    }

    /// How many lines have a time.
    #[cfg(any(not(feature = "probe"), test))]
    pub fn len(&self) -> usize {
        let sheet = self.sheet.as_ref().filter(|_| self.synced);
        sheet.map_or(0, |sheet| sheet.tappable().len())
    }

    pub fn body(&self) -> page::Body {
        use page::{Body, Words};
        let key = self.key.clone();
        let sheet = match (self.state, &self.sheet) {
            (Match::Failed, Some(sheet)) if sheet.outage => return Body::Down(key),
            (Match::Failed, _) => return Body::Failed(key),
            (Match::Missing, _) => return Body::Missing(key, self.missing),
            (Match::Found, Some(sheet)) => sheet,
            _ => return Body::Looking(key),
        };
        let words = if self.synced {
            Words::new(
                &key,
                sheet.tappable(),
                &sheet.words,
                self.timing,
                self.length,
            )
        } else {
            Words::plain(&key, &sheet.plain)
        };
        let [latin, other] = &self.added;
        Body::Words(words.with_added(latin, other).into())
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn side_lyrics_seek_with_saved_timing_and_share_the_full_views_lookup() {
    use std::time::Instant;

    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("now-playing", true).unwrap();
    // The demo's first line starts at 22.9 s. Move it inside the ten-second test audio.
    let id = s.current().unwrap().id.clone();
    s.lyrics.local.insert(
        id,
        LyricsChoice {
            nudge_ms: -18_000,
            ..Default::default()
        },
    );
    reload(&mut s);
    // Wide enough for the words beside Up next.
    let mut rt = crate::shell::app(s).headless_runtime((1600., 800.), rune::Env::new(true, 1.));
    rt.frame(0.);
    rt.click("queue-tab-lyrics");
    let deadline = Instant::now() + Duration::from_secs(10);
    while rt.find("lyric-0").is_none() {
        assert!(Instant::now() < deadline, "missing first side lyric");
        std::thread::park_timeout(Duration::from_millis(10));
        rt.frame(0.01);
    }
    rt.click_by_role_in("lyrics-side", "button", "The skies are cold and gray");
    assert_eq!(rt.state.position_ms, 4930);
    let generation = rt.state.lyrics.generation;
    rt.click("bar-lyrics");
    assert!(
        showing(&rt.state),
        "page after opening: {:?}",
        rt.state.page
    );
    assert!(rt.find("lyrics-page").is_some());
    assert!(rt.find("lyrics-side").is_none());
    rt.click("bar-lyrics");
    assert_eq!(rt.state.page, Page::NowPlaying);
    // The second press hides the words. Only reopening the panel
    // brings its selected tab back.
    assert!(!rt.state.queue_visible());
    rt.frame(0.02);
    rt.frame(0.5);
    assert!(rt.find("lyrics-side").is_none());
    rt.click("queue");
    rt.frame(0.02);
    rt.frame(0.5);
    assert!(rt.find("lyrics-side").is_some());
    assert_eq!(rt.state.lyrics.generation, generation);
    rt.click("queue-tab-up-next");
    assert!(!crate::queue::side_lyrics(&rt.state));
    // The song's page still needs the result for its switch and menu.
    rt.click("song-back");
    for _ in 0..32 {
        if !rt.state.scene.holds_lyrics() {
            break;
        }
        rt.frame(1. / 60.);
    }
    assert!(!rt.state.scene.holds_lyrics());
    assert!(rt.state.lyrics.request.is_none());
}

#[cfg(all(test, feature = "probe"))]
#[tokio::test]
async fn pending_write_collects_edits_until_snapshot_and_survives_shutdown() {
    let home = std::path::PathBuf::from(std::env::var_os("FEATHERPLAY_HOME").unwrap());
    assert!(home.is_absolute());
    std::fs::create_dir_all(&home).unwrap();
    let dir = tempfile::TempDir::new_in(home).unwrap();
    let paths = Paths::from_home(dir.path());
    let store = Saved::new(LyricsChoices::load(&paths));
    let offset = |nudge_ms| LyricsChoice {
        nudge_ms,
        ..Default::default()
    };
    let set = |id: &str, ms| {
        let (id, choice) = (id.to_owned(), offset(ms));
        move |songs: &mut LyricsChoices| songs.set(&id, choice)
    };
    let write = store.update(set("a", 500)).unwrap();
    for i in 2..=20 {
        assert!(store.update(set("a", i * 500)).is_none());
    }
    assert!(store.update(set("b", -500)).is_none());
    assert_eq!(store.get("a"), offset(10_000));
    write();
    assert_eq!(LyricsChoices::load(&paths).get("a"), offset(10_000));
    task::write_in_order(store.update(set("b", -1000)).unwrap());
    drop(store);
    assert!(task::writes_done(Duration::from_secs(10)).await);
    assert_eq!(LyricsChoices::load(&paths).get("b"), offset(-1000));

    // All of it can go before it was ever read.
    let store = Saved::new(LyricsChoices::none(&paths));
    store.update(LyricsChoices::clear).unwrap()();
    assert!(!LyricsChoices::saved(&paths));
}

#[cfg(test)]
#[test]
fn word_progress_observes_the_songs_timing_and_backward_seeks() {
    let mut sheet = Sheet::default();
    sheet.lines.extend([
        Line {
            start: Duration::ZERO,
            text: "la la".into(),
        },
        // Sung at the same time, without word times of its own.
        Line {
            start: Duration::ZERO,
            text: "ra ra".into(),
        },
        Line {
            start: Duration::from_secs(3),
            text: "next".into(),
        },
    ]);
    sheet.words.push(
        [100, 300]
            .into_iter()
            .map(|ms| featherplay_lyrics::Part {
                text: "la".into(),
                start: Duration::from_millis(ms),
                end: Duration::from_millis(ms + 100),
                spaced: ms == 300,
            })
            .collect(),
    );
    let lyrics = Lyrics {
        sheet: Some(Arc::new(sheet)),
        timing: Timing::shifted(500),
        ..Default::default()
    };
    assert_eq!(
        (lyrics.active(500), lyrics.next_sung(500)),
        (Some(0), Some(2))
    );
    assert_eq!(lyrics.next_cue(499, true), Some(500));
    assert_eq!(lyrics.next_cue(500, true), Some(600));
    assert_eq!(lyrics.next_cue(600, true), Some(800));
    assert_eq!(lyrics.next_cue(600, false), Some(3500));
    assert_eq!(lyrics.next_cue(800, true), Some(3500));
    assert_eq!(lyrics.next_cue(3500, true), None);
    assert_eq!(lyrics.next_change(3500, true), Some(10_300));
    assert_eq!(lyrics.active(10_300), None);
    assert_eq!(lyrics.sung(Some(0), 599), 0);
    assert_eq!(lyrics.sung(Some(0), 600), 1);
    assert_eq!(lyrics.sung(Some(0), 800), 2);
    assert_eq!(lyrics.sung(Some(0), 700), 1);
    assert_eq!(lyrics.sung(None, 800), 0);
}

pub(crate) fn reload(s: &mut State) {
    let l = &mut s.lyrics;
    if let Some(key) = &l.request {
        l.cache.retain(|(cached, _)| cached.id != key.id);
    }
    (l.again, l.loading) = (true, None);
    sync(s);
}

fn pick(s: &mut State, pick: Option<LyricsPick>) {
    s.lyrics.save(LyricsChoice {
        pick,
        ..s.lyrics.choice()
    });
    menu::close(s);
    reload(s);
}

#[cfg(all(test, feature = "probe"))]
pub(crate) fn delay(s: &mut State, song: &TrackId, nudge_ms: i32) {
    let choice = LyricsChoice {
        nudge_ms,
        ..Default::default()
    };
    s.lyrics.local.insert(song.clone(), choice);
}

#[cfg(all(test, feature = "probe"))]
pub(crate) fn chosen(s: &State, song: &TrackId) -> bool {
    s.lyrics.local.contains_key(song)
}

/// Every song is on time again, with the lyrics that are found for it.
pub(crate) fn forget_choices(s: &mut State) {
    let l = &mut s.lyrics;
    l.local.clear();
    if !cfg!(feature = "probe") {
        // Whatever the file holds goes, so it need not be read first.
        let store = l
            .saved
            .get_or_insert_with(|| Saved::new(LyricsChoices::none(&Paths::resolve())));
        if let Some(write) = store.update(LyricsChoices::clear) {
            task::write_in_order(write);
        }
    }
    l.cache.clear();
    reload(s);
}

fn change(s: &mut State, change: Change) {
    if s.send(Action::Account(AccountAction::Set(change.clone()))) {
        change.apply(&mut s.settings);
        sync(s);
    }
}

/// Press a line of the song and the lines that `of` names.
fn press_line_of(s: &mut State, of: Of, index: usize) {
    if stands(s, of) {
        press_line(s, index);
    }
}

/// The line with this stamp is heard now.
fn tap_line(s: &mut State, lyric: Duration) {
    let l = &mut s.lyrics;
    let Some(taps) = &mut l.taps else { return };
    taps.retain(|tap| tap.lyric != lyric);
    taps.push(Tap {
        lyric,
        song: Duration::from_millis(s.position_ms),
    });
    if let Some(timing) = tap::fit(taps, l.timing.speed) {
        l.set_timing(timing, true);
        tick(s);
    }
}

/// Press the line that is sung next, once it lies where it can be read.
fn press_next(s: &mut State) {
    let Some(i) = s.lyrics.next_sung(s.position_ms) else {
        return;
    };
    if crate::song::rests(s) && mount::clear(s, i) {
        press_line(s, i);
    } else {
        mount::follow(s);
    }
}

pub(crate) fn press_line(s: &mut State, index: usize) {
    match act(s) {
        // In a crossfade the next song plays already, under these words.
        Act::Seek if s.crosses() => return,
        Act::Nothing => return,
        _ => {}
    }
    let l = &mut s.lyrics;
    let Some(lyric) = l.lines().get(index).map(|line| line.start) else {
        return;
    };
    l.follow.resume();
    mount::follow(s);
    let l = &mut s.lyrics;
    if l.taps.is_some() {
        // No time is saved for a line that has as good as left.
        if crate::song::opacity(s, index) >= 0.5 {
            tap_line(s, lyric);
        }
    } else {
        let at = l
            .timing
            .to_song(lyric)
            .saturating_add(Duration::from_millis(30));
        s.seek(at.as_millis().min(u128::from(u64::MAX)) as u64);
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn an_open_lyrics_tab_and_discord_do_not_request_words_for_another_episode() {
    use featherplay_controller::controller::UiEvent;
    let mut s = crate::probe::start("still-listening-now-playing", true).unwrap();
    s.settings.discord = true;
    s.settings.discord_options.live_lyrics = true;
    s.settings.nowplaying_side_open = true;
    s.navigate(Page::Lyrics);
    sync(&mut s);
    assert!(s.lyrics.request.is_none());
    crate::queue::preview_lyrics(&mut s);
    from_bar(&mut s);
    assert!(s.lyrics.request.is_none());
    let mut next = s.player.clone().unwrap();
    next.current = Some(next.upcoming[0].clone());
    s.event(UiEvent::Player(next.clone()));
    sync(&mut s);
    assert!(s.lyrics.request.is_none());
    next.current.as_mut().unwrap().video_type = featherplay_core::model::VideoType::Song;
    s.event(UiEvent::Player(next));
    sync(&mut s);
    assert!(s.lyrics.request.is_some());
}
