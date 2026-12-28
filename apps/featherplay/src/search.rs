//! Header search. Rune owns composition and selection. The controller paces
//! suggestions, and only the active catalog may supply or consume their rows.

pub(crate) mod query;
mod view;

use std::sync::Arc;
use std::time::Duration;

use featherplay_controller::catalog::Source;
use featherplay_controller::link::{self, Link};
use featherplay_controller::place::Place;
use featherplay_controller::suggest::{
    Action as Next, INTERVAL, MAX_IN_FLIGHT, Paced, Pick, pick_of,
};
use featherplay_controller::task;
use featherplay_core::text::folded;
use featherplay_ytm::{QuerySuggestion, SearchFilter, SearchSuggestions};
use rune::{RetainedRegion, TextEdit, Tx};
use tokio::task::JoinHandle;

use crate::{Page, State, browse, preferences};
use query::{Query, classify};
#[cfg(test)]
pub(crate) use view::field_colors;
pub(crate) use view::{
    SearchBox, clear, kept_field, kept_overlay, quiet, search_box, text_field, visible,
};

/// The two search fields sit at the same height on the frame.
pub(crate) const MAX_WIDTH: f32 = 460.;
pub(crate) const TOP: f32 = 6.;

#[derive(Default)]
pub(crate) struct Search {
    edit: TextEdit,
    source: Option<Arc<Source>>,
    // Only submitted queries in this session. Never persist them or record links.
    recent: Vec<String>,
    recent_videos: Vec<String>,
    videos: bool,
    sheet_open: bool,
    switch_focused: bool,
    suggester: Paced,
    shown_for: String,
    shown: SearchSuggestions,
    settings: Vec<String>,
    selected: Option<usize>,
    opening: bool,
    surface: view::Surface,
    unavailable: bool,
    pending: bool,
    /// Ctrl+Enter belongs to the current edit only, even when the answer is late.
    wants_play: bool,
    /// When to say how many suggestions there are, once the typing rests.
    tell: Option<f64>,
    revision: u64,
    generation: u64,
    timer_id: u64,
    timer: Option<JoinHandle<()>>,
    requests: Vec<(u64, JoinHandle<()>)>,
    /// The field and its suggestions, each kept apart from the window, so a
    /// key that changes nothing else redraws only them.
    field: RetainedRegion,
    panel: RetainedRegion,
    /// The last posted timer or suggestion reply needs no full-window rebuild.
    quiet: bool,
    /// Pending retained-region refresh for a suggestion reply that kept the
    /// panel open.
    invalidate_retained: bool,
}

impl Drop for Search {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Search {
    pub(crate) fn stayed_in_place(&mut self) -> bool {
        std::mem::take(&mut self.quiet)
    }

    fn new_session(&mut self) {
        // Neither old row presses nor queued replies may match the new account.
        let generation = self.generation.wrapping_add(1);
        let revision = self.revision.wrapping_add(1);
        let field = std::mem::take(&mut self.field);
        let panel = std::mem::take(&mut self.panel);
        *self = Self::default();
        self.generation = generation;
        self.revision = revision;
        // The window still holds them.
        self.field = field;
        self.panel = panel;
    }

    fn count(&self) -> usize {
        self.shown.queries.len()
            + self.shown.results.len()
            + self.settings.len()
            + usize::from(!self.shown_for.is_empty())
    }

    fn all(&self) -> Option<usize> {
        (!self.shown_for.is_empty()).then_some(0)
    }

    fn active(&self) -> Option<usize> {
        self.selected.or_else(|| self.all())
    }

    fn forget(&mut self, index: usize) {
        if self.edit.text.is_empty() && index < self.recents().len() {
            self.recents().remove(index);
            self.history();
        }
    }

    fn cancel_timer(&mut self) {
        self.timer_id = self.timer_id.wrapping_add(1);
        if let Some(timer) = self.timer.take() {
            timer.abort();
        }
    }

    fn cancel(&mut self) {
        // A completed task can already have a callback waiting on the UI thread.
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

    // A new list has its own scroll position, starting at the first row.
    fn new_list(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.selected = None;
    }

    fn show(&mut self, shown: SearchSuggestions, settings: Vec<String>, answer: bool) {
        self.new_list();
        self.unavailable = false;
        self.pending = false;
        self.shown_for.clear();
        if answer {
            self.edit.text.trim().clone_into(&mut self.shown_for);
        }
        self.shown = shown;
        if answer {
            self.remove_echo();
        }
        self.settings = settings;
        self.opening = self.count() > 0;
    }

    fn remove_echo(&mut self) {
        let typed = self.edit.text.trim();
        self.shown
            .queries
            .retain(|q| !folded(q.text.trim()).eq(folded(typed)));
    }

    fn waiting(&mut self) {
        self.show(SearchSuggestions::default(), Vec::new(), true);
        self.pending = true;
    }

    fn recents(&mut self) -> &mut Vec<String> {
        if self.videos {
            &mut self.recent_videos
        } else {
            &mut self.recent
        }
    }

    fn remember(&mut self, query: &str) {
        let recent = self.recents();
        recent.retain(|q| !q.eq_ignore_ascii_case(query));
        recent.insert(0, query.to_owned());
        recent.truncate(5);
    }

    fn history(&mut self) {
        let typed: String = folded(self.edit.text.trim()).collect();
        let queries = self
            .recents()
            .iter()
            .filter(|q| typed.is_empty() || folded(q).collect::<String>().contains(&typed))
            .map(|text| QuerySuggestion {
                text: text.clone(),
                typed: 0,
                history: true,
            })
            .collect();
        self.show(
            SearchSuggestions {
                queries,
                results: Vec::new(),
            },
            Vec::new(),
            !typed.is_empty(),
        );
    }

    // History has an unselected stop. For a query, the first action is that stop.
    fn step(&mut self, down: bool) {
        let count = self.count();
        if let Some(i) = self.active()
            && self.all().is_some()
        {
            self.selected = Some(if down {
                (i + 1) % count
            } else {
                (i + count - 1) % count
            });
            return;
        }
        self.selected = match self.selected {
            None if down => (count > 0).then_some(0),
            None => count.checked_sub(1),
            Some(i) if down => (i + 1 < count).then_some(i + 1),
            Some(i) => i.checked_sub(1),
        };
    }
}

pub(crate) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    if s.search.wants_play && !s.search.pending {
        s.search.wants_play = false;
        if s.search.edit.focused && current(s) && s.search.shown_for == s.search.edit.text.trim() {
            play_first(s, tx);
            return true;
        }
    }
    view::tell(s, tx);
    let open = view::visible(s);
    let reduced = s.wheel.reduced.get();
    if std::mem::take(&mut s.search.opening) && open && !reduced {
        tx.animated();
    }
    let height = open.then(|| view::list_height(&s.search));
    let resized = s.search.surface.poll(tx, height, reduced);
    if std::mem::take(&mut s.search.invalidate_retained) || resized && !open {
        tx.invalidate_region(s.search.field.token());
        tx.invalidate_region(s.search.panel.token());
    } else if resized {
        tx.invalidate_region(s.search.panel.token());
    }
    false
}

// A page change can move focus to the field when its opener disappears.
// Only an explicit press or shortcut should open the search history.
fn show_history(s: &mut State) {
    if s.search.surface.in_sheet() {
        s.search.sheet_open = true;
    }
    if s.search.edit.text.is_empty() && current(s) {
        s.search.history();
    }
}

pub(crate) fn find_podcasts(s: &mut State, tx: &mut Tx) {
    // Focus opens history immediately, using the same list as Forget.
    s.search.videos = false;
    focus(s, tx);
    s.browse.podcast_search = true;
}

pub(crate) fn focus(s: &mut State, tx: &mut Tx) {
    s.browse.podcast_search = false;
    crate::shell::close_sidebar(s);
    s.hide_compact_queue();
    s.uncover_for_search();
    // Both the window shortcut and a forwarded quick search can return
    // from Now playing to Settings, which has a field of its own.
    if s.page == Page::Settings {
        preferences::seek(s, tx);
        return;
    }
    let edit = &mut s.search.edit;
    edit.set_selection(0, edit.text.len());
    show_history(s);
    view::select_query(s, tx);
    tx.focus("search", false);
}

pub(crate) fn reset(s: &mut State) {
    s.search.new_session();
}

/// Back restores the submitted query. A different page releases the draft.
pub(crate) fn page_changed(s: &mut State) {
    dismiss(s);
    if let Some(filter) = browse::search_filter(s) {
        s.search.videos = filter == SearchFilter::AllVideos;
    }
    s.search.edit = match s.page {
        Page::Search => TextEdit::new(browse::query(s).unwrap_or_default()),
        _ => TextEdit::default(),
    };
}

pub(crate) fn dismiss(s: &mut State) -> bool {
    let search = &mut s.search;
    search.wants_play = false;
    let open = search.count() > 0 || search.sheet_open;
    search.sheet_open = false;
    s.browse.podcast_search = false;
    search.cancel();
    search.surface.reset();
    search.suggester.close();
    search.show(SearchSuggestions::default(), Vec::new(), false);
    open
}

fn current(s: &State) -> bool {
    s.search
        .source
        .as_ref()
        .is_some_and(|src| crate::menus::current(s, src))
}

fn bind(s: &mut State) -> bool {
    if s.search.source.is_none() {
        s.search.source = Some(s.source());
    }
    if current(s) {
        return true;
    }
    reset(s);
    false
}

fn edited(s: &mut State, tx: &mut Tx) {
    s.search.wants_play = false;
    let text = s.search.edit.text.trim();
    if text.is_empty() {
        dismiss(s);
        if current(s) {
            s.search.history();
        }
        return;
    }
    if s.search.edit.is_composing() || classify(text) != Query::Music {
        dismiss(s);
        return;
    }
    if !bind(s) {
        return;
    }
    if s.search.videos {
        s.search.history();
        return;
    }
    let revision = s.search.revision;
    let next = s.search.suggester.edited(&s.search.edit.text);
    let prefix = &s.search.shown_for;
    let text = s.search.edit.text.trim();
    // Keep useful prefix matches, but an empty or failed answer says nothing
    // about the next word. A cache hit needs no intermediate list at all.
    if !matches!(next, Next::Show(_)) && s.search.count() > 0 && text != prefix {
        if prefix.is_empty()
            || !text.starts_with(prefix)
            || s.search.count() == 1
            || s.search.unavailable
        {
            s.search.waiting();
        } else {
            // A completion kept from a shorter prefix can now be the query itself.
            let before = s.search.count();
            s.search.remove_echo();
            if s.search.count() == 1 {
                s.search.waiting();
            } else if s.search.count() != before {
                s.search.new_list();
            }
        }
    }
    act(s, next);
    // A longer prefix or a trailing space can keep the same suggestions.
    if revision == s.search.revision {
        view::select_query(s, tx);
    }
}

fn timer_due(s: &mut State, generation: u64, timer_id: u64) {
    quietly(s, |s| {
        if generation == s.search.generation && timer_id == s.search.timer_id && current(s) {
            s.search.timer = None;
            let next = s.search.suggester.tick();
            act(s, next);
        }
    });
}

fn schedule(s: &mut State, delay: Duration) {
    s.search.cancel_timer();
    let generation = s.search.generation;
    let timer_id = s.search.timer_id;
    let post = s.post();
    s.search.timer = Some(task::boxed_on(&s.transport.runtime, async move {
        tokio::time::sleep(delay).await;
        post.send(move |s: &mut State| timer_due(s, generation, timer_id));
    }));
}

/// Only the suggestions are drawn again, if anything, unless they open or close.
fn quietly(s: &mut State, change: impl FnOnce(&mut State)) {
    let (open, rev) = (view::visible(s), s.search.revision);
    change(s);
    if s.search.revision == rev {
        s.search.quiet = true;
    } else if view::visible(s) == open {
        s.search.quiet = true;
        s.search.invalidate_retained = true;
    }
}

#[cfg(not(feature = "probe"))]
pub(crate) fn tray_changed(s: &mut State) {
    if !s.search.videos && !s.search.shown_for.is_empty() {
        let settings = preferences::suggestions(s, &s.search.shown_for);
        if settings != s.search.settings {
            let search = &mut s.search;
            search.settings = settings;
            search.new_list();
            if search.count() == 0 {
                search.shown_for.clear();
            }
        }
    }
}

pub(crate) fn playlists_changed(s: &mut State) {
    let search = &mut s.search;
    let before = search.shown.results.clone();
    s.browse.saves.suggestions(&mut search.shown.results);
    if search.shown.results != before {
        search.new_list();
    }
}

/// The service puts an English kind before the byline. Translate only that
/// part at display time, also for recent picks saved in another language.
pub(crate) fn result_subtitle(
    result: &featherplay_ytm::SuggestedResult,
) -> std::borrow::Cow<'_, str> {
    use featherplay_core::tr;
    use featherplay_ytm::HomeItem;

    let text = result.subtitle.as_str();
    let kind = text
        .split_once('•')
        .map_or(text, |(part, _)| part.trim_end());
    let label = match (&result.item, kind) {
        (HomeItem::Track(_), "Song") => tr!("Song"),
        (HomeItem::Track(_), "Video") => tr!("Video"),
        (HomeItem::Track(_), "Episode") => tr!("Episode"),
        (HomeItem::Playlist(_), "Podcast") => tr!("Podcast"),
        (HomeItem::Album(_), "Album") => tr!("Album"),
        (HomeItem::Album(_), "Single") => tr!("Single"),
        (HomeItem::Album(_), "EP") => tr!("EP"),
        (HomeItem::Artist(_), "Artist") => tr!("Artist"),
        (HomeItem::Playlist(_), "Playlist") => tr!("Playlist"),
        _ => return text.into(),
    };
    if label == kind {
        text.into()
    } else if kind == text {
        label.into()
    } else {
        format!("{label}{}", &text[kind.len()..]).into()
    }
}

fn show(s: &mut State, mut music: SearchSuggestions) {
    s.browse.saves.suggestions(&mut music.results);
    let settings = preferences::suggestions(s, &s.search.edit.text);
    s.search.show(music, settings, true);
}

fn act(s: &mut State, next: Next) {
    match next {
        Next::None => {}
        Next::Hide => {
            dismiss(s);
        }
        Next::Timer(delay) => schedule(s, delay),
        Next::Show(rows) => show(s, rows),
        Next::Fetch { ask, query } => {
            let Some(source) = s.search.source.clone() else {
                return;
            };
            schedule(s, INTERVAL);
            let generation = s.search.generation;
            let post = s.post();
            let handle = task::boxed_on(&s.transport.runtime, async move {
                let result = source.search_suggestions(&query).await;
                post.send(move |s: &mut State| {
                    if generation != s.search.generation || !current(s) {
                        s.search.quiet = true;
                        return;
                    }
                    s.search.requests.retain(|(id, _)| *id != ask);
                    quietly(s, |s| {
                        let follow_up = match result {
                            Ok(rows) => {
                                let (shown, next) = s.search.suggester.answered(ask, &query, rows);
                                if let Some(rows) = shown
                                    && query == s.search.edit.text.trim()
                                {
                                    show(s, rows);
                                }
                                next
                            }
                            Err(_) => {
                                let (fresh, next) = s.search.suggester.failed(ask);
                                if fresh && query == s.search.edit.text.trim() {
                                    // Local settings remain searchable offline. Never cache a failure.
                                    show(s, SearchSuggestions::default());
                                    s.search.unavailable = true;
                                }
                                next
                            }
                        };
                        act(s, follow_up);
                    });
                });
            });
            s.search.track_request(ask, handle);
        }
    }
}

fn play_first(s: &mut State, tx: &mut Tx) {
    if s.search.shown.results.is_empty() {
        s.search.selected = None;
        submit(s, tx);
    } else {
        play(s, 0, tx);
    }
}

fn request_first(s: &mut State, tx: &mut Tx) {
    let text = s.search.edit.text.trim();
    if s.search.videos || text.is_empty() || classify(text) != Query::Music {
        submit(s, tx);
        return;
    }
    // A restored query can have no request yet.
    if s.search.count() == 0 {
        edited(s, tx);
    }
    if !current(s) {
        return;
    }
    if !s.search.pending && s.search.shown_for == s.search.edit.text.trim() {
        play_first(s, tx);
    } else {
        if !s.search.pending {
            s.search.waiting();
        }
        s.search.wants_play = true;
    }
}

fn play(s: &mut State, index: usize, tx: &mut Tx) {
    if current(s)
        && let Some(result) = s.search.shown.results.get(index)
    {
        let item = result.item.clone();
        dismiss(s);
        tx.blur();
        crate::quick::play_item(s, &item);
    }
}

fn submit(s: &mut State, tx: &mut Tx) {
    if !bind(s) {
        return;
    }
    if let Some(index) = s.search.selected {
        view::submit_choice(s, index, tx);
    } else {
        let query = s.search.edit.text.trim().to_owned();
        if !query.is_empty() {
            tx.blur();
            typed(s, query);
        }
    }
}

fn pick(s: &mut State, index: usize, tx: &mut Tx) {
    if !current(s) {
        return;
    }
    if s.search.all() == Some(index) {
        tx.blur();
        typed(s, s.search.edit.text.trim().to_owned());
        return;
    }
    let index = index - usize::from(s.search.all().is_some());
    let rows = &s.search.shown;
    let results = rows.results.len();
    let completions = results + s.search.settings.len();
    if (results..completions).contains(&index) {
        let title = s.search.settings[index - results].clone();
        dismiss(s);
        tx.blur();
        s.search.edit.clear();
        s.navigate(Page::Settings);
        preferences::search(s, title);
        return;
    }
    // The catalog stores completions before playable results.
    let slot = if index < results {
        rows.queries.len() + index
    } else {
        index - completions
    };
    if let Some(pick) = pick_of(rows, slot) {
        tx.blur();
        match pick {
            Pick::Search(query) => typed(s, query),
            Pick::Open(place) => {
                dismiss(s);
                s.search.edit.clear();
                browse::open_place(s, place);
            }
            Pick::Play(track) => {
                dismiss(s);
                if let Some(source) = s.search.source.clone() {
                    s.pick_song(*track, source);
                }
            }
        }
    }
}

#[cfg(all(feature = "perf-harness", not(feature = "probe")))]
pub(crate) fn perf_search(s: &mut State, query: String) {
    if bind(s) {
        search(s, query.trim().to_owned());
    }
}

fn toggle(s: &mut State, tx: &mut Tx) {
    if s.search.edit.is_composing() || !bind(s) {
        return;
    }
    dismiss(s);
    s.search.videos = !s.search.videos;
    let hint = if s.search.videos {
        s.tr("Search all of YouTube for videos")
    } else {
        s.tr("Search songs, albums, artists")
    };
    tx.announce(hint, rune::LiveRegion::Polite);
    let query = s.search.edit.text.trim().to_owned();
    if !query.is_empty() && classify(&query) == Query::Music {
        let edit = std::mem::take(&mut s.search.edit);
        let filter = if s.search.videos {
            SearchFilter::AllVideos
        } else {
            browse::music_tab(s)
        };
        s.search.remember(&query);
        browse::search_filtered(s, query, filter);
        s.search.edit = edit;
    }
    tx.focus("search", false);
}

fn typed(s: &mut State, query: String) {
    let filter = if s.search.videos {
        SearchFilter::AllVideos
    } else if s.browse.podcast_search {
        SearchFilter::Podcasts
    } else {
        SearchFilter::All
    };
    submit_query(s, query, filter);
}

// Quick search and links from other pages always use Music.
pub(crate) fn search(s: &mut State, query: String) {
    submit_query(s, query, SearchFilter::All);
}

fn submit_query(s: &mut State, query: String, filter: SearchFilter) {
    if query.is_empty() {
        return;
    }
    dismiss(s);
    s.search.edit.clear();
    match classify(&query) {
        Query::Destination(Link::Episode(id)) => browse::open_episode(s, id),
        Query::Destination(Link::Album(id)) => browse::open_place(s, Place::Album(id)),
        Query::Destination(Link::Artist(id)) => browse::open_place(s, Place::Artist(id)),
        Query::Destination(Link::Playlist(id)) => browse::open_place(s, Place::Playlist(id)),
        Query::Elsewhere(service, playlist) => crate::imports::from_link(s, service, playlist),
        Query::Invite => s.navigate(Page::Room),
        Query::Unsupported => s.notice(s.tr("Couldn't open the link.")),
        Query::Destination(Link::Track(id)) => browse::search(s, link::track_link(&id)),
        Query::Music => {
            s.search.videos = filter == SearchFilter::AllVideos;
            s.search.remember(&query);
            browse::search_filtered(s, query, filter);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_typed_query_comes_first_and_only_once() {
        let mut search = Search::default();
        search.edit.text.push_str(" Café ");
        let queries = ["café", "CAFÉ", "café music"].map(|text| QuerySuggestion {
            text: text.into(),
            history: text == "café",
            typed: 0,
        });
        search.show(
            SearchSuggestions {
                queries: queries.into(),
                results: vec![],
            },
            vec![],
            true,
        );
        assert_eq!(search.active(), Some(0));
        assert_eq!(search.count(), 2);
        search.step(true);
        assert_eq!(search.selected, Some(1));
        assert_eq!(search.shown.queries[0].text, "café music");
        search.step(true);
        assert_eq!(search.selected, Some(0));
    }

    #[test]
    fn arrows_cycle_through_recent_queries_and_the_unmodified_field() {
        let mut search = Search::default();
        for q in ["one", "two", "three", "four", "five", "six", "TWO"] {
            search.remember(q);
        }
        search.history();
        assert_eq!(search.recent, ["TWO", "six", "five", "four", "three"]);
        search.step(false);
        assert_eq!(search.selected, Some(4));
        search.step(true);
        assert_eq!(search.selected, None);
        search.step(true);
        assert_eq!(search.selected, Some(0));
        assert_eq!(pick_of(&search.shown, 0), Some(Pick::Search("TWO".into())));
    }

    #[cfg(feature = "probe")]
    #[test]
    fn find_podcasts_shows_and_forgets_music_searches_after_all_videos() {
        let mut s = crate::probe::start("home", true).unwrap();
        assert!(bind(&mut s));
        s.search.remember("Harbour radio");
        s.search.videos = true;
        s.search.remember("Paper planes");
        find_podcasts(&mut s, &mut Tx::default());
        assert!(s.browse.podcast_search && !s.search.videos);
        assert_eq!(s.search.shown.queries[0].text, "Harbour radio");
        s.search.forget(0);
        assert!(s.search.recent.is_empty() && s.search.shown.queries.is_empty());
        assert_eq!(s.search.recent_videos, ["Paper planes"]);
    }

    #[cfg(feature = "probe")]
    #[test]
    fn a_suggested_upload_plays_without_starting_radio() {
        let mut s = crate::probe::start("home", true).unwrap();
        let source = s.source();
        let Source::Fixtures(set) = source.as_ref() else {
            unreachable!()
        };
        let mut track = set.radio().unwrap().remove(0);
        track.video_type = featherplay_core::model::VideoType::UserVideo;
        assert!(!s.play_radio(&track, source.clone()));
        let before = s.transport.catalog.play_id();
        assert!(bind(&mut s));
        s.search
            .shown
            .results
            .push(featherplay_ytm::SuggestedResult {
                item: featherplay_ytm::HomeItem::Track(track),
                subtitle: String::new(),
            });
        pick(&mut s, 0, &mut Tx::default());
        assert_ne!(
            before,
            s.transport.catalog.play_id(),
            "the upload was ignored"
        );
    }

    #[test]
    fn account_switch_forgets_the_edit_cache_history_and_outstanding_work() {
        let mut search = Search::default();
        search.remember("artist");
        search.videos = true;
        search.remember("pottery");
        search.history();
        search.edit = TextEdit::new("art");
        let Next::Fetch { ask, query } = search.suggester.edited("art") else {
            unreachable!()
        };
        search.suggester.answered(ask, &query, search.shown.clone());
        let (generation, revision) = (search.generation, search.revision);
        search.new_session();
        assert_ne!(generation, search.generation);
        assert_ne!(revision, search.revision);
        assert!(search.edit.text.is_empty() && search.recent.is_empty());
        assert!(!search.videos && search.recent_videos.is_empty());
        assert_eq!(search.count(), 0);
        assert!(matches!(search.suggester.edited("art"), Next::Fetch { .. }));
    }

    #[cfg(feature = "probe")]
    #[test]
    fn slow_suggestions_finish_without_aborting_and_then_fetch_the_latest_text() {
        let mut s = crate::probe::start("home", true).unwrap();
        assert!(bind(&mut s));
        let mut tx = Tx::default();
        let replies = s.capture_replies(|s| {
            s.search.edit = TextEdit::new("daf");
            edited(s, &mut tx);
        });
        let generation = s.search.generation;
        let timer_id = s.search.timer_id;
        assert_eq!(s.search.requests.len(), 1);
        // Type another letter and let the interval fire while the first reply is still in flight.
        s.search.edit = TextEdit::new("daft");
        edited(&mut s, &mut tx);
        timer_due(&mut s, generation, timer_id);
        assert_eq!(
            s.search.generation, generation,
            "an interval tick must not cancel an in-flight suggestion request"
        );
        // First reply lands: it should be cached and immediately trigger the newer query.
        let first = replies
            .recv_timeout(Duration::from_secs(10))
            .expect("first suggestion reply");
        let follow_up = s.capture_replies(|s| first(s));
        let second = follow_up
            .recv_timeout(Duration::from_secs(10))
            .expect("follow-up suggestion reply for latest text");
        second(&mut s);
        assert_eq!(s.search.shown_for, "daft");
        assert!(
            matches!(s.search.suggester.edited("daf"), Next::Show(_)),
            "in-flight reply should land and populate the cache instead of being dropped"
        );
    }

    #[cfg(feature = "probe")]
    #[test]
    fn stalled_suggestions_do_not_block_newer_text_and_late_replies_do_not_overwrite() {
        let mut s = crate::probe::start("home", true).unwrap();
        assert!(bind(&mut s));
        let mut tx = Tx::default();
        let first_replies = s.capture_replies(|s| {
            s.search.edit = TextEdit::new("daf");
            edited(s, &mut tx);
        });
        let generation = s.search.generation;
        let timer_id = s.search.timer_id;
        // Type newer text while the first request hangs past the normal interval.
        s.search.edit = TextEdit::new("daft");
        edited(&mut s, &mut tx);
        timer_due(&mut s, generation, timer_id);
        assert!(
            s.search.timer.is_some(),
            "a stall timer must be armed when an in-flight request runs past the interval"
        );
        // Once the stall limit expires, the newest text goes out beside the hanging request.
        let stall_timer = s.search.timer_id;
        let second_replies = s.capture_replies(|s| timer_due(s, generation, stall_timer));
        assert_eq!(s.search.requests.len(), 2);
        // If a third edit also outlasts the stall limit, in-flight requests stay capped at two.
        s.search.edit = TextEdit::new("daft p");
        edited(&mut s, &mut tx);
        let t2 = s.search.timer_id;
        timer_due(&mut s, generation, t2);
        let t2_stall = s.search.timer_id;
        let third_replies = s.capture_replies(|s| timer_due(s, generation, t2_stall));
        assert_eq!(
            s.search.requests.len(),
            MAX_IN_FLIGHT,
            "at most two suggestion requests may run at once"
        );
        // Newest reply lands first, then the late older replies arrive and must not overwrite it.
        let third = third_replies
            .recv_timeout(Duration::from_secs(3))
            .expect("newest query should be sent after the stall limit");
        third(&mut s);
        assert_eq!(s.search.shown_for, "daft p");
        for late in [second_replies, first_replies] {
            if let Ok(reply) = late.recv_timeout(Duration::from_secs(3)) {
                reply(&mut s);
            }
        }
        assert_eq!(
            s.search.shown_for, "daft p",
            "a late older reply must not replace newer suggestion rows"
        );
    }
}
