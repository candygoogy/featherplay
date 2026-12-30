//! The detached search has its own draft and suggestion cache. Each opening
//! owns its timers and requests. Only committed queue picks can outlive it.

#[cfg(not(feature = "probe"))]
mod live;
mod picks;
mod recent;
pub(crate) use picks::{fetches, go_on, play as play_item, play_place, shuffle};
mod view;
#[cfg(test)]
pub(crate) use view::foot_colour;

use std::sync::Arc;
use std::time::Duration;

use featherplay_controller::catalog::Source;
use featherplay_controller::suggest::{Action, INTERVAL, MAX_IN_FLIGHT, Paced};
use featherplay_controller::task;
use featherplay_core::tr;
use featherplay_ytm::{HomeItem, QuerySuggestion, SearchSuggestions};
use rune::TextEdit;
use tokio::task::JoinHandle;

use crate::search::query::{Query, classify};
use crate::ui::small::{Kind, Tone, Toned};
use crate::{State, account, browse, menus, rooms, search};
#[cfg(not(feature = "probe"))]
pub(crate) use live::{attach, pressed, release, tick};

const RESULTS: usize = 5;
const WIDTH: f32 = 640.;

#[derive(Default)]
pub(crate) struct Host {
    opening: u64,
    session: Option<Session>,
    // A committed play outlives the overlay, including while its next pages arrive.
    plays: Vec<picks::Play>,
    recent: recent::Recent,
    /// The colour that the foot has from the song.
    song: Option<Toned>,
    #[cfg(not(feature = "probe"))]
    live: live::Overlay,
    #[cfg(feature = "probe")]
    input: Input,
    /// It goes away, and may be asked back on the way.
    #[cfg(feature = "probe")]
    leaves: bool,
}

struct Session {
    source: Arc<Source>,
    query: String,
    suggester: Paced,
    generation: u64,
    timer_id: u64,
    timer: Option<JoinHandle<()>>,
    requests: Vec<(u64, JoinHandle<()>)>,
    rows: Arc<Rows>,
    picks: picks::Batch,
}

impl Session {
    fn cancel_timer(&mut self) {
        self.timer_id = self.timer_id.wrapping_add(1);
        if let Some(timer) = self.timer.take() {
            timer.abort();
        }
    }

    fn cancel(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.timer_id = self.timer_id.wrapping_add(1);
        if let Some(timer) = self.timer.take() {
            timer.abort();
        }
        for (_, task) in self.requests.drain(..) {
            task.abort();
        }
    }

    fn track_request(&mut self, ask: u64, task: JoinHandle<()>) {
        while self.requests.len() >= MAX_IN_FLIGHT {
            self.requests.remove(0).1.abort();
        }
        self.requests.push((ask, task));
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[derive(Clone, Default)]
struct Rows {
    status: Status,
    /// The words that these answer. Only for those is one of them chosen.
    text: String,
    music: SearchSuggestions,
}

#[derive(Clone, Default, PartialEq)]
enum Status {
    #[default]
    Recent,
    /// The last picks are still on their way from the disk.
    Reading,
    Waiting,
    Results,
    Empty,
    Offline,
    Submit,
}

impl Rows {
    fn recent(recent: &recent::Recent) -> Self {
        let results = recent.picks().to_vec();
        let status = if results.is_empty() && recent.reading() {
            Status::Reading
        } else {
            Status::Recent
        };
        Self {
            music: SearchSuggestions {
                results,
                queries: Vec::new(),
            },
            ..Self::only(status, "")
        }
    }

    /// Without a choice.
    fn only(status: Status, text: &str) -> Self {
        Self {
            status,
            text: text.into(),
            music: SearchSuggestions::default(),
        }
    }

    fn answer(mut music: SearchSuggestions, query: &str) -> Self {
        music.results.truncate(RESULTS);
        music.queries.truncate(3);
        Self {
            music,
            ..Self::only(Status::Results, query)
        }
    }

    fn submit(query: &str, status: Status) -> Self {
        let mut rows = Self::only(status, query);
        rows.music.queries.push(QuerySuggestion {
            text: query.into(),
            typed: 0,
            history: false,
        });
        rows
    }

    fn count(&self) -> usize {
        self.music.results.len() + self.music.queries.len()
    }
}

/// Rune edits the field in its own window. Row presses carry the exact
/// displayed answer, so a late click cannot act on a different result.
#[derive(Default)]
struct Input {
    edit: TextEdit,
    rows: Arc<Rows>,
    revision: u64,
    selected: Option<usize>,
    tags: [Option<&'static str>; RESULTS],
    /// The words that were last asked for.
    words: String,
    /// When that was, until the answer is told.
    asked: Option<f64>,
    /// It was told that the answer is still to come.
    waits: bool,
    /// Enter was pressed before the words had their answer.
    wants: Option<How>,
    /// What came of a pick, until it is told.
    said: Option<&'static str>,
    moves: view::Moves,
}

impl Input {
    /// Another opening, of a window that may still be going away.
    fn reopen(&mut self) {
        // The mounted field still has focus. Clear its draft and undo history in place.
        self.edit.clear();
        *self = Self {
            edit: std::mem::take(&mut self.edit),
            revision: self.revision,
            moves: std::mem::take(&mut self.moves),
            ..Self::default()
        };
    }

    /// Whether the rows answer exactly the words in the field. Those of fewer
    /// letters stay until then, with none of them chosen.
    fn live(&self) -> bool {
        self.rows.status != Status::Waiting && self.rows.text == self.edit.text.trim()
    }

    /// What Enter takes, once the words have their answer.
    fn chosen(&self) -> Option<usize> {
        self.selected.filter(|_| self.live())
    }

    /// Whether a press may take a row. It has the row that it began on, so one of
    /// an older answer still does what it shows.
    fn takes(&self) -> bool {
        self.live() || matches!(self.rows.status, Status::Results | Status::Recent)
    }

    fn replace(&mut self, rows: Arc<Rows>) {
        // A renderer change attaches the same answer to a fresh window.
        // Keep its keyboard position and queue confirmations intact.
        if Arc::ptr_eq(&self.rows, &rows) {
            return;
        }
        self.revision = self.revision.wrapping_add(1);
        let first = !rows.text.is_empty() && rows.count() > 0;
        self.selected = first.then_some(0);
        self.tags.fill(None);
        self.rows = rows;
    }

    /// Other words have come, so their answer will be new. It begins with its
    /// first row, and an Enter for the last words is taken back.
    fn ask(&mut self, now: f64) {
        self.wants = None;
        let words = self.edit.text.trim();
        if words != self.words {
            self.words = words.to_owned();
            (self.asked, self.waits) = (Some(now), false);
        }
        if !self.live() {
            self.selected = self.selected.map(|_| 0);
        }
    }

    fn tag(&mut self, i: usize, tag: &'static str) {
        self.tags[i] = Some(tag);
        self.said = Some(tag);
    }

    fn step(&mut self, down: bool) {
        let count = self.rows.count();
        if count == 0 || !self.live() {
            return;
        }
        // The row that is chosen now is told instead.
        self.asked = None;
        self.selected = if down {
            Some(self.selected.map_or(0, |i| (i + 1).min(count - 1)))
        } else if self.rows.status == Status::Recent {
            self.selected.and_then(|i| i.checked_sub(1))
        } else {
            Some(self.selected.unwrap_or_default().saturating_sub(1))
        };
    }
}

#[derive(Clone, Copy, PartialEq)]
enum How {
    Play,
    Next,
    Open,
}

enum Command {
    Edit(String),
    Dismiss,
    Pick(Arc<Rows>, usize, How),
}

trait Target: 'static {
    fn input(&mut self) -> &mut Input;
    fn issue(&mut self, command: Command);
    /// What a press on a row of this list asks for.
    fn pick(&mut self, revision: u64, i: usize, how: How) {
        let input = self.input();
        if input.revision == revision && input.takes() {
            let rows = input.rows.clone();
            self.issue(Command::Pick(rows, i, how));
        }
    }
    /// Enter takes the choice, or the first one of the answer that is awaited.
    fn enter(&mut self, how: How) {
        let input = self.input();
        if !input.live() {
            input.wants = (!input.edit.text.trim().is_empty()).then_some(how);
        } else if let Some(i) = input.chosen() {
            let revision = input.revision;
            self.pick(revision, i, how);
        }
    }
    /// Other rows are there. Enter may have waited for them.
    fn receive(&mut self, rows: Arc<Rows>) {
        let input = self.input();
        input.replace(rows);
        if input.live()
            && let Some(how) = input.wants.take()
        {
            self.enter(how);
        }
    }
}

/// What the box says of itself besides the answers.
fn playing(s: &State) -> Option<view::Playing> {
    let track = s.current()?;
    Some(view::Playing {
        title: track.display_title().into_owned(),
        artist: crate::controls::artists(track),
        on: s.player.as_ref().is_some_and(|p| p.playing),
    })
}

/// Why this listener can't choose the songs, if so.
fn chooses(s: &State) -> Option<String> {
    s.following()
        .then(|| tr!("{} chooses the songs", rooms::host_name(s)).to_string())
}

/// The colours of the box, and of its foot.
fn colours(s: &mut State) -> (Tone, rune::Color) {
    if let Some(new) = Toned::song(s, s.quick.song.as_ref(), Kind::Mini) {
        s.quick.song = Some(new);
    }
    (Tone::flat(&s.theme.for_overlay()), foot(s))
}

fn foot(s: &State) -> rune::Color {
    let song = s.quick.song.as_ref().filter(|_| s.current().is_some());
    view::foot_colour(song.map(|song| song.tone.ground))
}

fn begin(s: &mut State) {
    recent::read(s);
    s.quick.opening = s.quick.opening.wrapping_add(1);
    s.quick.session = Some(Session {
        source: s.source(),
        query: String::new(),
        suggester: Paced::default(),
        generation: 0,
        timer_id: 0,
        timer: None,
        requests: Vec::new(),
        rows: Arc::new(Rows::recent(&s.quick.recent)),
        picks: picks::Batch::default(),
    });
}

#[cfg(not(feature = "probe"))]
pub(crate) fn is_open(s: &State) -> bool {
    s.quick.session.is_some()
}

fn current(s: &State, opening: u64) -> bool {
    s.quick.opening == opening
        && !account::pending(s)
        && s.quick.session.as_ref().is_some_and(|session| {
            Arc::ptr_eq(&session.source, &s.source()) && menus::current(s, &session.source)
        })
}

fn close(s: &mut State, restore_focus: bool) {
    if s.quick.session.take().is_none() {
        return;
    }
    #[cfg(not(feature = "probe"))]
    {
        crate::renderer::quick_closed();
        live::close(s, restore_focus);
    }
    #[cfg(feature = "probe")]
    {
        let _ = restore_focus;
        s.quick.leaves = true;
    }
}

pub(crate) fn reset(s: &mut State) {
    close(s, false);
    s.quick.plays.clear();
    s.quick.recent = recent::Recent::default();
}

fn show_main(s: &mut State) {
    close(s, false);
    #[cfg(not(feature = "probe"))]
    crate::desktop::show(s);
}

fn apply(s: &mut State, opening: u64, command: Command) {
    if !current(s, opening) {
        return;
    }
    match command {
        Command::Dismiss => close(s, true),
        Command::Edit(text) => edited(s, text),
        Command::Pick(rows, i, how) => {
            let session = s.quick.session.as_ref();
            if session.is_some_and(|session| Arc::ptr_eq(&rows, &session.rows)) {
                pick(s, rows, i, how);
            }
        }
    }
}

pub(crate) fn playlists_changed(s: &mut State) {
    s.browse.saves.suggestions(&mut s.quick.recent.picks);
    if let Some(session) = &s.quick.session {
        let mut rows = (*session.rows).clone();
        s.browse.saves.suggestions(&mut rows.music.results);
        // Replacing an unchanged answer sends Enter back to the first row.
        if rows.music.results != session.rows.music.results {
            show(s, rows);
        }
    }
}

fn publish(s: &mut State, mut rows: Rows) {
    s.browse.saves.suggestions(&mut rows.music.results);
    show(s, rows);
}

fn show(s: &mut State, mut rows: Rows) {
    let Some(session) = &mut s.quick.session else {
        return;
    };
    // A deleted playlist might have been the last match.
    if rows.status == Status::Results && rows.count() == 0 {
        rows = Rows::submit(&rows.text, Status::Empty);
    }
    session.rows = Arc::new(rows);
    #[cfg(feature = "probe")]
    {
        let rows = session.rows.clone();
        s.receive(rows);
    }
}

fn edited(s: &mut State, text: String) {
    let Some(session) = &mut s.quick.session else {
        return;
    };
    let query = text.trim();
    if query == session.query {
        return;
    }
    let retain = session.rows.status == Status::Results && query.starts_with(&session.rows.text);
    query.clone_into(&mut session.query);
    if query.is_empty() || classify(query) != Query::Music {
        session.cancel();
        session.suggester.close();
        let rows = if query.is_empty() {
            Rows::recent(&s.quick.recent)
        } else {
            Rows::submit(query, Status::Submit)
        };
        publish(s, rows);
        return;
    }
    let next = session.suggester.edited(query);
    if !retain
        && session.rows.status != Status::Waiting
        && !matches!(next, Action::Show(_) | Action::Hide)
    {
        publish(s, Rows::only(Status::Waiting, ""));
    }
    act(s, next);
}

fn timer_due(s: &mut State, opening: u64, generation: u64, timer_id: u64) {
    if current(s, opening)
        && let Some(session) = &mut s.quick.session
        && session.generation == generation
        && session.timer_id == timer_id
    {
        session.timer = None;
        let next = session.suggester.tick();
        act(s, next);
    }
}

fn schedule(s: &mut State, delay: Duration) {
    let post = s.post();
    let opening = s.quick.opening;
    let Some(session) = &mut s.quick.session else {
        return;
    };
    session.cancel_timer();
    let generation = session.generation;
    let timer_id = session.timer_id;
    session.timer = Some(task::boxed_on(&s.transport.runtime, async move {
        tokio::time::sleep(delay).await;
        post.send(move |s| timer_due(s, opening, generation, timer_id));
    }));
}

fn act(s: &mut State, next: Action) {
    let Some(session) = &s.quick.session else {
        return;
    };
    match next {
        Action::None => {}
        Action::Hide => {
            let rows = Rows::submit(&session.query, Status::Submit);
            publish(s, rows);
        }
        Action::Show(rows) => {
            let rows = Rows::answer(rows, &session.query);
            publish(s, rows);
        }
        Action::Timer(delay) => schedule(s, delay),
        Action::Fetch { ask, query } => {
            schedule(s, INTERVAL);
            let opening = s.quick.opening;
            let source = s.source();
            let post = s.post();
            let Some(session) = &mut s.quick.session else {
                return;
            };
            let generation = session.generation;
            let handle = task::boxed_on(&s.transport.runtime, async move {
                let result = source.search_suggestions(&query).await;
                post.send(move |s| {
                    if !current(s, opening) {
                        return;
                    }
                    let Some(session) = &mut s.quick.session else {
                        return;
                    };
                    if session.generation == generation {
                        session.requests.retain(|(id, _)| *id != ask);
                        let follow_up = answered(s, ask, &query, result.ok());
                        act(s, follow_up);
                    }
                });
            });
            session.track_request(ask, handle);
        }
    }
}

/// An answer has come, or none could. Only that to all the words is shown. The
/// suggester keeps the others.
fn answered(s: &mut State, ask: u64, query: &str, music: Option<SearchSuggestions>) -> Action {
    let Some(session) = &mut s.quick.session else {
        return Action::None;
    };
    let matching = session.query == query;
    match music {
        Some(music) => {
            let (shown, follow_up) = session.suggester.answered(ask, query, music);
            if matching && let Some(music) = shown {
                publish(s, Rows::answer(music, query));
            }
            follow_up
        }
        None => {
            let (fresh, follow_up) = session.suggester.failed(ask);
            if matching && fresh {
                publish(s, Rows::only(Status::Offline, query));
            }
            follow_up
        }
    }
}

/// Items with a page of their own can still be opened by a guest with Enter.
pub(super) fn has_page(item: &HomeItem) -> bool {
    matches!(
        item,
        HomeItem::Album(_) | HomeItem::Artist(_) | HomeItem::Playlist(_)
    )
}

fn pick(s: &mut State, rows: Arc<Rows>, index: usize, how: How) {
    let music = &rows.music;
    let Some(result) = music.results.get(index) else {
        if let Some(query) = music.queries.get(index - music.results.len()) {
            show_main(s);
            search::search(s, query.text.clone());
        }
        return;
    };
    let how = if s.following() && how == How::Play && has_page(&result.item) {
        How::Open
    } else {
        how
    };
    if how != How::Open && s.following() {
        show_main(s);
        rooms::blocked_pick(s);
        return;
    }
    recent::add(s, result.clone());
    match how {
        How::Open => {
            show_main(s);
            if let Some(page) = picks::page(&result.item) {
                browse::open_place(s, page);
            } else if let HomeItem::Track(track) = &result.item {
                // Standalone videos have no album. The normal link handler
                // opens a single-track result and rejects malformed IDs.
                search::search(s, featherplay_controller::link::track_link(&track.id));
            }
        }
        How::Play => {
            close(s, true);
            play_item(s, &result.item);
        }
        How::Next => {
            let follows = picks::next(s, &result.item);
            let tag = if follows {
                /* tr */
                "Plays after it"
            } else {
                /* tr */
                "Plays next"
            };
            #[cfg(feature = "probe")]
            s.quick.input.tag(index, tag);
            #[cfg(not(feature = "probe"))]
            live::tag(s, rows, index, tag);
        }
    }
}

fn id(item: &HomeItem) -> (u8, &str) {
    match item {
        HomeItem::Track(t) => (0, &t.id.0),
        HomeItem::Album(a) => (1, &a.id.0),
        HomeItem::Artist(a) => (2, &a.id.0),
        HomeItem::Playlist(p) => (3, &p.id.0),
    }
}

#[cfg(feature = "probe")]
impl Target for State {
    fn input(&mut self) -> &mut Input {
        &mut self.quick.input
    }
    fn issue(&mut self, command: Command) {
        apply(self, self.quick.opening, command);
    }
}

#[cfg(feature = "probe")]
pub(crate) fn start_preview(s: &mut State) {
    begin(s);
    s.quick.leaves = false;
    s.quick.input.reopen();
    if let Some(session) = &s.quick.session {
        s.quick.input.replace(session.rows.clone());
    }
}

/// Leave the last words without their answer.
#[cfg(feature = "probe")]
pub(crate) fn late(s: &mut State) {
    if let Some(session) = &mut s.quick.session {
        session.cancel();
    }
}

/// Close it as its shortcut does.
#[cfg(feature = "probe")]
pub(crate) fn end_preview(s: &mut State) {
    close(s, true);
}

/// The probe moves the box on its own frames.
#[cfg(feature = "probe")]
pub(crate) fn poll(s: &mut State, tx: &mut rune::Tx) -> bool {
    if s.quick.session.is_none() && !s.quick.leaves {
        return false;
    }
    let (_, foot) = colours(s);
    if !s.quick.leaves {
        s.quick.input.tell(tx);
    }
    let still = !s.settings.reduce_motion.motion(!s.wheel.reduced.get());
    let open = !s.quick.leaves;
    let input = &mut s.quick.input;
    let at = input.pick_at();
    let dirty = input.moves.poll(&at, foot, open, still, tx);
    if open || input.moves.shown() {
        return dirty;
    }
    s.quick.leaves = false;
    s.quick.input = Input::default();
    if matches!(s.preview, Some(crate::probe::Preview::QuickSearch)) {
        s.preview = None;
    }
    true
}

#[cfg(feature = "probe")]
pub(crate) fn preview(s: &State, (width, room): (f32, f32)) -> rune::El {
    let theme = s.theme.for_overlay();
    let tone = Tone::flat(&theme);
    let playing = playing(s);
    let guest = chooses(s);
    let shown = view::Shown {
        theme: &theme,
        tone: &tone,
        foot: foot(s),
        playing: playing.as_ref(),
        guest: guest.as_deref(),
        width: width.min(WIDTH),
        room,
        glass: s.desk,
        still: !s.settings.reduce_motion.motion(!s.wheel.reduced.get()),
    };
    view::render::<State>(
        &s.quick.input,
        &shown,
        |look, _, item, side| match item {
            HomeItem::Track(t) => s.cover(t, side),
            HomeItem::Album(a) => s.image(a.thumbnail.as_deref(), side),
            HomeItem::Playlist(p) => s.image(p.thumbnail.as_deref(), side),
            HomeItem::Artist(a) if a.thumbnail.is_none() => view::initials(look, &a.name, side),
            HomeItem::Artist(a) => s.artist(a.thumbnail.as_deref(), side),
        },
        s.current().map(|t| s.cover(t, 34.)),
    )
}

#[cfg(all(test, feature = "probe"))]
mod tests {
    use super::*;
    use crate::Page;
    use rune::{Env, Key, KeyEvent, Mods, Runtime, tooling::HeadlessScopeGuard};
    use std::time::Instant;

    fn press(rt: &mut Runtime<State>, key: Key, mods: Mods) {
        let event = KeyEvent { key, mods };
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(1. / 60.);
    }

    #[test]
    fn quick_search_accepts_typing_when_reopened_during_the_fade() {
        let _scope = HeadlessScopeGuard::enter();
        let state = crate::probe::start("quick-search", true).unwrap();
        let mut rt = crate::shell::app(state).headless_runtime((1100., 700.), Env::new(true, 1.));
        rt.frame(0.);
        rt.frame(0.25);
        press(&mut rt, Key::Text("76".into()), Mods::NONE);
        assert_eq!(rt.state.quick.input.edit.text, "76");
        press(&mut rt, Key::Escape, Mods::NONE);
        assert!(rt.state.quick.leaves);
        rt.update(|s, _| start_preview(s));
        rt.frame(1. / 60.);
        assert_eq!(rt.presented_focus_key(), Some("quick-input"));
        press(&mut rt, Key::Command('z'), Mods::CMD);
        assert!(rt.state.quick.input.edit.text.is_empty());
        press(&mut rt, Key::Text("31".into()), Mods::NONE);
        assert_eq!(rt.state.quick.input.edit.text, "31");
    }

    #[test]
    fn quick_keys_play_next_then_open_the_selected_artists_page() {
        let _scope = HeadlessScopeGuard::enter();
        let state = crate::probe::start("quick-search", true).unwrap();
        let mut rt = crate::shell::app(state).headless_runtime((1100., 700.), Env::new(true, 1.));
        rt.frame(0.);
        rt.frame(1. / 60.);
        assert_eq!(rt.presented_focus_key(), Some("quick-input"));
        let counted = |rt: &mut Runtime<State>| {
            let lines = rt.take_announcements().into_iter().map(|(line, _)| line);
            let lines = lines.filter(|line| line.contains("result"));
            lines.collect::<Vec<_>>()
        };
        for letter in ["j", "o", "s", "h"] {
            press(&mut rt, Key::Text(letter.into()), Mods::NONE);
        }
        let mut lines = counted(&mut rt);
        assert!(lines.is_empty());
        let deadline = Instant::now() + Duration::from_secs(10);
        // The first letters may have an answer already.
        while !rt.state.quick.input.live() {
            assert!(
                Instant::now() < deadline,
                "No suggestions for the demo artist"
            );
            std::thread::park_timeout(Duration::from_millis(5));
            rt.frame(1. / 60.);
        }
        assert!(rt.state.quick.input.rows.status == Status::Results);
        let input = &rt.state.quick.input;
        assert_eq!(input.selected, Some(0));
        assert!(matches!(
            input.rows.music.results[0].item,
            HomeItem::Artist(_)
        ));
        assert!(!input.rows.music.queries.is_empty());
        let count = input.rows.count();
        // Once the typing rests, and only once.
        for _ in 0..4 {
            lines.extend(counted(&mut rt));
            rt.frame(1.);
        }
        assert_eq!(lines, [format!("{count} results")]);
        // Back to a cached answer in one change, without a waiting list.
        rt.update(|s, _| {
            s.quick.input.edit.clear();
            edited(s, String::new());
        });
        let revision = rt.state.quick.input.revision;
        press(&mut rt, Key::Text("josh".into()), Mods::NONE);
        assert!(rt.state.quick.input.live());
        assert_eq!(rt.state.quick.input.revision, revision + 1);
        for mods in [Mods::NONE, Mods::SHIFT] {
            press(&mut rt, Key::Tab, mods);
            assert_eq!(rt.presented_focus_key(), Some("quick-input"));
        }
        press(&mut rt, Key::Down, Mods::NONE);
        // The field keeps the focus and says which row is chosen.
        let tree = rt.accessibility_tree();
        let field = tree
            .nodes
            .iter()
            .find(|(_, n)| n.author_id() == Some("quick-input"));
        let chosen = field.unwrap().1.active_descendant().unwrap();
        let row = tree.nodes.iter().find(|(id, _)| *id == chosen).unwrap();
        let revision = rt.state.quick.input.revision;
        assert_eq!(
            row.1.author_id(),
            Some(format!("quick-{revision}-1").as_str())
        );
        press(&mut rt, Key::Enter, Mods::CTRL | Mods::SHIFT);
        assert_eq!(rt.state.quick.input.tags[1], None);
        press(&mut rt, Key::Enter, Mods::SHIFT);
        assert_eq!(rt.state.quick.input.tags[1], Some("Plays next"));
        // Without a screen reader, what is said in a later frame replaces it.
        let mut said = rt.take_announcements();
        rt.frame(1. / 60.);
        said.extend(rt.take_announcements());
        assert!(said.iter().any(|(line, _)| line == "Plays next"));
        let input = &mut rt.state.quick.input;
        input.replace(input.rows.clone());
        assert_eq!(input.edit.text, "josh");
        assert_eq!(input.selected, Some(1));
        assert_eq!(input.tags[1], Some("Plays next"));
        press(&mut rt, Key::Enter, Mods::SHIFT);
        assert_eq!(rt.state.quick.input.tags[1], Some("Plays after it"));
        press(&mut rt, Key::Up, Mods::NONE);
        press(&mut rt, Key::Enter, Mods::CTRL);
        assert!(rt.state.quick.session.is_none());
        assert_eq!(rt.state.page, Page::List);
        assert_eq!(rt.state.quick.recent.picks().len(), 2);
    }

    /// More letters, whose answer the test gives by hand.
    fn write(rt: &mut Runtime<State>, letters: &str) {
        for letter in letters.chars() {
            // All at once, or the real answer could come first.
            rt.update(move |s, tx| {
                s.quick.input.edit.paste(&letter.to_string());
                s.quick.input.ask(tx.clock());
                let words = s.quick.input.edit.text.clone();
                edited(s, words);
                late(s);
                tx.request_poll();
            });
        }
        rt.frame(1. / 60.);
    }

    fn answer(rt: &mut Runtime<State>, words: &str, music: &SearchSuggestions) {
        rt.update(|s, tx| {
            // Longer words were asked for later.
            answered(s, words.len() as u64, words, Some(music.clone()));
            tx.request_poll();
        });
        rt.frame(1. / 60.);
    }

    /// What a screen reader is told in the next seconds.
    fn told(rt: &mut Runtime<State>) -> Vec<String> {
        let mut lines = Vec::new();
        for _ in 0..3 {
            rt.frame(1.);
            lines.extend(rt.take_announcements().into_iter().map(|(line, _)| line));
        }
        lines
    }

    /// Whether anything in the window shows what Enter would do.
    fn offers(rt: &Runtime<State>) -> bool {
        let tree = rt.accessibility_tree();
        let mut nodes = tree.nodes.iter();
        let marked = nodes.any(|(_, node)| node.is_selected() == Some(true));
        let acts = ["quick-does", "quick-next", "quick-open"].map(|key| rt.find(key).is_some());
        let picked = rt.state.quick.input.pick_at().shown();
        assert_eq!([marked; 4], [picked, acts[0], acts[1], acts[2]]);
        marked
    }

    #[test]
    fn a_playlist_edit_elsewhere_keeps_the_chosen_quick_result() {
        let _scope = HeadlessScopeGuard::enter();
        let s = crate::probe::start("quick-search", true).unwrap();
        let music = s
            .transport
            .catalog
            .fixtures()
            .unwrap()
            .search_suggestions("josh")
            .unwrap();
        let mut rt = crate::shell::app(s).headless_runtime((760., 530.), Env::new(true, 1.));
        rt.frame(0.);
        write(&mut rt, "josh");
        answer(&mut rt, "josh", &music);
        press(&mut rt, Key::Down, Mods::NONE);
        assert_eq!(rt.state.quick.input.chosen(), Some(1));
        rt.update(|s, _| {
            s.browse.saves.edit("elsewhere", None);
            playlists_changed(s);
        });
        rt.frame(0.);
        press(&mut rt, Key::Enter, Mods::SHIFT);
        let taken = id(&rt.state.quick.recent.picks()[0].item);
        assert_eq!(taken, id(&music.results[1].item));
    }

    #[test]
    fn only_the_answer_to_all_the_words_is_offered_and_taken() {
        let _scope = HeadlessScopeGuard::enter();
        let s = crate::probe::start("quick-search", true).unwrap();
        let Source::Fixtures(f) = s.source().as_ref().clone() else {
            panic!()
        };
        let one = f.search_suggestions("josh").unwrap();
        let mut other = one.clone();
        other.results.reverse();
        let [first, last] = [&one, &other].map(|music| id(&music.results[0].item));
        assert_ne!(first, last);
        let mut rt = crate::shell::app(s).headless_runtime((1100., 700.), Env::new(true, 1.));
        rt.frame(0.);
        rt.frame(1. / 60.);
        let picked = |rt: &Runtime<State>| rt.state.quick.recent.picks().len();
        let row = |rt: &Runtime<State>| format!("quick-{}-1", rt.state.quick.input.revision);

        rt.take_announcements();
        write(&mut rt, "jos");
        assert_eq!(told(&mut rt), ["Searching…"]);
        answer(&mut rt, "jos", &one);
        assert!(offers(&rt));
        let count = rt.state.quick.input.rows.count();
        assert_eq!(told(&mut rt), [format!("{count} results")]);
        // The rows for fewer letters stay, with none of them chosen.
        write(&mut rt, "h");
        assert!(rt.find(&row(&rt)).is_some() && !offers(&rt));
        assert_eq!(told(&mut rt), ["Searching…"]);
        press(&mut rt, Key::Enter, Mods::SHIFT);
        // Another letter takes the Enter back, and what still comes for fewer
        // is not shown.
        write(&mut rt, " w");
        answer(&mut rt, "josh", &other);
        assert_eq!(rt.state.quick.input.rows.text, "jos");
        assert!(!offers(&rt) && picked(&rt) == 0);
        press(&mut rt, Key::Enter, Mods::SHIFT);
        answer(&mut rt, "josh w", &other);
        assert!(offers(&rt) && rt.state.quick.input.tags[0].is_some());
        assert_eq!(id(&rt.state.quick.recent.picks()[0].item), last);

        // A press that another row comes under does nothing. One on a row that
        // waits plays what it shows.
        write(&mut rt, "o");
        let (x, y) = rt.find(&row(&rt)).unwrap();
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        answer(&mut rt, "josh wo", &one);
        rt.pointer_up(x, y);
        rt.frame(1. / 60.);
        assert!(rt.state.quick.session.is_some() && picked(&rt) == 1);
        write(&mut rt, "o");
        let old = row(&rt);
        rt.click(&old);
        assert!(rt.state.quick.session.is_none());
        // It fades out, and tells nothing more.
        assert!(!told(&mut rt).iter().any(|line| line == "Searching…"));
        let taken = id(&rt.state.quick.recent.picks()[0].item);
        assert_eq!(taken, id(&one.results[1].item));
    }

    #[test]
    fn a_deleted_last_match_still_lets_enter_search_for_the_words() {
        let _scope = HeadlessScopeGuard::enter();
        let s = crate::probe::start("quick-search", true).unwrap();
        let f = s.transport.catalog.fixtures().unwrap();
        let list = f.library_playlists().unwrap().remove(0);
        let id = list.id.0.clone();
        let mut music = SearchSuggestions::default();
        music.results.push(featherplay_ytm::SuggestedResult {
            item: HomeItem::Playlist(list),
            subtitle: "Playlist".into(),
        });
        let mut rt = crate::shell::app(s).headless_runtime((760., 530.), Env::new(true, 1.));
        rt.frame(0.);
        write(&mut rt, "quiet");
        answer(&mut rt, "quiet", &music);
        assert_eq!(rt.state.quick.input.rows.music.results.len(), 1);
        rt.update(|s, _| {
            s.browse.saves.edit(&id, None);
            playlists_changed(s);
        });
        rt.frame(0.);
        assert!(rt.state.quick.input.rows.music.results.is_empty());
        press(&mut rt, Key::Enter, Mods::NONE);
        assert_eq!(crate::browse::query(&rt.state), Some("quiet"));
    }

    #[test]
    fn blocked_guest_picks_close_quick_search_without_leaving_the_page() {
        use featherplay_controller::controller::{TogetherPhase, UiEvent};
        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-quick-search", true).unwrap();
        let Source::Fixtures(f) = s.source().as_ref().clone() else {
            panic!()
        };
        let page = s.page;
        let actions = s.transport.capture_actions();
        s.event(UiEvent::Together(Some(crate::rooms::tests::room(
            false,
            TogetherPhase::Open,
        ))));
        let mut rt = crate::shell::app(s).headless_runtime((1100., 700.), Env::new(true, 1.));
        for mods in [Mods::NONE, Mods::SHIFT] {
            rt.update(|s, _| {
                if s.quick.session.is_none() {
                    s.preview = Some(crate::probe::Preview::QuickSearch);
                    start_preview(s);
                }
                s.quick.input.edit.paste("josh");
                s.quick.session.as_mut().unwrap().query = "josh".into();
                publish(
                    s,
                    Rows::answer(f.search_suggestions("josh").unwrap(), "josh"),
                );
            });
            rt.frame(0.);
            rt.frame(1. / 60.);
            press(&mut rt, Key::Down, Mods::NONE);
            press(&mut rt, Key::Enter, mods);
            assert!(rt.state.quick.session.is_none());
            assert_eq!(
                rt.state.page, page,
                "blocked Quick Search pick navigated away"
            );
            while rt.state.preview.is_some() {
                rt.frame(1.);
            }
            rt.frame(1. / 60.);
            assert!(rt.find("room-details").is_some());
            assert!(rt.state.quick.recent.picks().is_empty() && actions.is_empty());
            rt.update(|s, _| s.dismiss_notice());
        }
    }

    #[test]
    fn guest_quick_search_opens_items_with_a_page_and_hides_open_on_songs() {
        use featherplay_controller::controller::{TogetherPhase, UiEvent};
        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-quick-search", true).unwrap();
        let Source::Fixtures(f) = s.source().as_ref().clone() else {
            panic!()
        };
        let actions = s.transport.capture_actions();
        s.event(UiEvent::Together(Some(crate::rooms::tests::room(
            false,
            TogetherPhase::Open,
        ))));
        let mut rt = crate::shell::app(s).headless_runtime((1100., 700.), Env::new(true, 1.));
        let load = |rt: &mut Runtime<State>| {
            rt.update(|s, _| {
                if s.quick.session.is_none() {
                    s.preview = Some(crate::probe::Preview::QuickSearch);
                    start_preview(s);
                }
                s.quick.input.edit.paste("josh");
                s.quick.session.as_mut().unwrap().query = "josh".into();
                publish(
                    s,
                    Rows::answer(f.search_suggestions("josh").unwrap(), "josh"),
                );
            });
            rt.frame(0.);
            rt.frame(1. / 60.);
        };

        // Row 0 is an artist (has a page of its own): labelled Open, Shift+Enter refused, Enter opens.
        load(&mut rt);
        assert!(matches!(
            rt.state.quick.input.rows.music.results[0].item,
            HomeItem::Artist(_)
        ));
        let rev = rt.state.quick.input.revision;
        let artist_row = format!("quick-{rev}-0");
        let song_row = format!("quick-{rev}-1");
        let tree = rt.accessibility_tree();
        let artist_label = tree
            .nodes
            .iter()
            .find(|(_, n)| n.author_id() == Some(artist_row.as_str()))
            .and_then(|(_, n)| n.label())
            .unwrap();
        assert!(
            artist_label.contains("Open"),
            "artist row should announce Open for a guest: {artist_label}"
        );
        let song_label = tree
            .nodes
            .iter()
            .find(|(_, n)| n.author_id() == Some(song_row.as_str()))
            .and_then(|(_, n)| n.label())
            .unwrap();
        assert!(
            !song_label.contains("Open") && !song_label.contains("Play"),
            "song row must not announce Open or Play for a guest: {song_label}"
        );

        // Selecting the song row must not show an "Open" Enter badge.
        press(&mut rt, Key::Down, Mods::NONE);
        assert!(
            !rt.elements()
                .iter()
                .any(|e| e.path.contains("quick-does") && e.text.as_deref() == Some("Open")),
            "song row must not show an Open action word for a guest"
        );

        // Shift+Enter on an artist stays refused.
        press(&mut rt, Key::Up, Mods::NONE);
        press(&mut rt, Key::Enter, Mods::SHIFT);
        while rt.state.preview.is_some() {
            rt.frame(1.);
        }
        rt.frame(1. / 60.);
        assert!(rt.find("room-details").is_some());
        assert!(actions.is_empty());
        rt.update(|s, _| s.dismiss_notice());

        // Plain Enter on an artist opens its page without playing.
        load(&mut rt);
        press(&mut rt, Key::Enter, Mods::NONE);
        assert!(rt.state.quick.session.is_none());
        assert_eq!(
            rt.state.page,
            Page::List,
            "Enter on a row with a page should open it for a guest"
        );
        assert!(actions.is_empty());

        // Clicking an artist row also opens its page without playing.
        rt.update(|s, _| s.navigate(Page::Home));
        load(&mut rt);
        let rev = rt.state.quick.input.revision;
        rt.click(&format!("quick-{rev}-0"));
        assert!(rt.state.quick.session.is_none());
        assert_eq!(rt.state.page, Page::List);
        assert!(actions.is_empty());
    }

    #[test]
    fn ctrl_enter_without_an_album_shows_the_track_without_playing_it() {
        let mut s = crate::probe::start("quick-search", true).unwrap();
        let Source::Fixtures(f) = s.source().as_ref().clone() else {
            panic!()
        };
        let mut music = f.search_suggestions("josh").unwrap();
        let HomeItem::Track(t) = &mut music.results[1].item else {
            panic!()
        };
        t.album = None;
        t.id.0 = "UjiL0RxrDAI".into();
        let link = featherplay_controller::link::track_link(&t.id);
        s.quick.session.as_mut().unwrap().query = "josh".into();
        publish(&mut s, Rows::answer(music, "josh"));
        let rows = s.quick.input.rows.clone();
        s.issue(Command::Pick(rows, 1, How::Open));
        assert_eq!(s.page, Page::Search);
        assert_eq!(browse::query(&s), Some(link.as_str()));
        assert!(s.current().is_none());
    }

    #[test]
    fn reopening_discards_old_presses_and_account_reset_forgets_recent_picks() {
        let mut s = crate::probe::start("quick-search", true).unwrap();
        let Source::Fixtures(f) = s.source().as_ref().clone() else {
            panic!()
        };
        let opening = s.quick.opening;
        s.quick.session.as_mut().unwrap().query = "josh".into();
        publish(
            &mut s,
            Rows::answer(f.search_suggestions("josh").unwrap(), "josh"),
        );
        let rows = s.quick.input.rows.clone();
        apply(&mut s, opening, Command::Pick(rows.clone(), 1, How::Play));
        assert!(s.quick.session.is_none());
        start_preview(&mut s);
        assert_eq!(s.quick.input.selected, None);
        assert_eq!(s.quick.input.rows.count(), 1);
        apply(&mut s, opening, Command::Dismiss);
        let reopened = s.quick.opening;
        apply(&mut s, reopened, Command::Pick(rows, 0, How::Open));
        assert!(s.quick.session.is_some());
        edited(&mut s, "token=private".into());
        let session = s.quick.session.as_ref().unwrap();
        assert!(session.timer.is_none() && session.requests.is_empty());
        assert!(session.rows.status == Status::Submit);
        reset(&mut s);
        assert!(s.quick.session.is_none() && s.quick.recent.picks().is_empty());
        assert!(!current(&s, reopened));
    }

    #[test]
    fn slow_quick_search_suggestions_wait_for_the_inflight_request() {
        let mut s = crate::probe::start("quick-search", true).unwrap();
        let opening = s.quick.opening;
        let replies = s.capture_replies(|s| edited(s, "jos".into()));
        let generation = s.quick.session.as_ref().unwrap().generation;
        let timer_id = s.quick.session.as_ref().unwrap().timer_id;
        assert_eq!(s.quick.session.as_ref().unwrap().requests.len(), 1);
        edited(&mut s, "josh".into());
        timer_due(&mut s, opening, generation, timer_id);
        assert_eq!(
            s.quick.session.as_ref().unwrap().generation,
            generation,
            "an interval tick must not cancel an in-flight quick search request"
        );
        let first = replies
            .recv_timeout(Duration::from_secs(10))
            .expect("first quick search reply");
        let follow_up = s.capture_replies(|s| first(s));
        let second = follow_up
            .recv_timeout(Duration::from_secs(10))
            .expect("follow-up quick search reply for latest text");
        second(&mut s);
        let session = s.quick.session.as_mut().unwrap();
        assert_eq!(session.rows.text, "josh");
        assert!(
            matches!(session.suggester.edited("jos"), Action::Show(_)),
            "in-flight quick search reply should stay cached"
        );
    }

    #[test]
    fn stalled_quick_search_suggestions_ask_newer_text_and_ignore_late_replies() {
        let mut s = crate::probe::start("quick-search", true).unwrap();
        let opening = s.quick.opening;
        let first_replies = s.capture_replies(|s| edited(s, "jos".into()));
        let generation = s.quick.session.as_ref().unwrap().generation;
        let timer_id = s.quick.session.as_ref().unwrap().timer_id;
        edited(&mut s, "josh".into());
        timer_due(&mut s, opening, generation, timer_id);
        assert!(
            s.quick.session.as_ref().unwrap().timer.is_some(),
            "a stall timer must be armed when an in-flight quick search runs past the interval"
        );
        let stall_timer = s.quick.session.as_ref().unwrap().timer_id;
        let second_replies = s.capture_replies(|s| timer_due(s, opening, generation, stall_timer));
        assert_eq!(s.quick.session.as_ref().unwrap().requests.len(), 2);
        edited(&mut s, "josh w".into());
        let t2 = s.quick.session.as_ref().unwrap().timer_id;
        timer_due(&mut s, opening, generation, t2);
        let t2_stall = s.quick.session.as_ref().unwrap().timer_id;
        let third_replies = s.capture_replies(|s| timer_due(s, opening, generation, t2_stall));
        assert_eq!(
            s.quick.session.as_ref().unwrap().requests.len(),
            MAX_IN_FLIGHT,
            "at most two quick search requests may run at once"
        );
        let third = third_replies
            .recv_timeout(Duration::from_secs(3))
            .expect("newest quick search query should be sent after the stall limit");
        third(&mut s);
        assert_eq!(s.quick.session.as_ref().unwrap().rows.text, "josh w");
        for late in [second_replies, first_replies] {
            if let Ok(reply) = late.recv_timeout(Duration::from_secs(3)) {
                reply(&mut s);
            }
        }
        assert_eq!(
            s.quick.session.as_ref().unwrap().rows.text,
            "josh w",
            "a late older reply must not overwrite newer quick search rows"
        );
    }
}
