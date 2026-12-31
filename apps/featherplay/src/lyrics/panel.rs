//! The session preference and what is currently drawable are separate.
//! A lookup that finds no lines leaves the cover on stage and the side tab usable.
use super::{Of, Page, State, page::Bookmark};

#[derive(Default)]
pub(super) struct Panel {
    preferred: bool,
    hold: bool,
    /// The Lyrics button opened the song from the library, and goes back there.
    way_back: bool,
    /// Only an explicit move from the side can carry a reading back there.
    from_side: Option<Of>,
    pub(super) large: Option<(Of, Bookmark)>,
    pub(super) side: Option<(Of, Bookmark)>,
    /// The pointer or the keyboard is on the Lyrics button, which shows a line.
    peek: bool,
}

impl Panel {
    fn carry(&mut self, of: Of, mark: Option<Bookmark>) {
        self.from_side = Some(of);
        self.large = mark.map(|m| (of, m));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Match {
    Looking,
    Found,
    Missing,
    Failed,
}

/// Whether there are words for this song, or someone still looks for them.
pub(crate) fn status(s: &State) -> Match {
    if s.live().is_some() || crate::browse::listening::episode(s) {
        return Match::Missing;
    }
    let l = &s.lyrics;
    match &l.sheet {
        Some(sheet) if !l.lines().is_empty() || !sheet.plain.is_empty() => Match::Found,
        _ if l.loading.is_some() || l.sheet.is_none() => Match::Looking,
        Some(sheet) if sheet.failed => Match::Failed,
        _ => Match::Missing,
    }
}

/// What is said when no words could be loaded.
pub(crate) fn failure(s: &State) -> &'static str {
    if s.lyrics.sheet.as_ref().is_some_and(|sheet| sheet.outage) {
        /* tr */
        "Lyrics are unavailable right now"
    } else {
        "Couldn't load lyrics"
    }
}

pub(crate) fn showing(s: &State) -> bool {
    s.page == Page::Lyrics
        && s.settings.lyrics
        && s.current().is_some()
        && match status(s) {
            Match::Found => true,
            Match::Looking => s.lyrics.panel.hold,
            _ => false,
        }
}

pub(crate) fn destination(s: &State) -> Page {
    if s.settings.lyrics && s.lyrics.panel.preferred && s.current().is_some() {
        Page::Lyrics
    } else {
        Page::NowPlaying
    }
}

pub(crate) fn entering(s: &mut State, next: Page) {
    if s.page != next {
        // F and the song on the bar can reopen the preferred page too.
        let side = next == Page::Lyrics && super::on_side(s);
        let l = &mut s.lyrics;
        l.panel.way_back = false;
        l.panel.large = None;
        l.panel.side = None;
        if l.panel.from_side.take() == Some(l.of)
            && s.page == Page::Lyrics
            && !next.is_stage()
            && let Some(mark) = l.mount.bookmark()
        {
            l.panel.side = Some((l.of, mark));
        }
        if next == Page::Lyrics {
            l.panel.hold = !s.page.is_stage();
            if side {
                l.panel.carry(l.of, l.follow.bookmark());
            }
        }
    }
    if next.is_stage() {
        s.lyrics.panel.preferred = next == Page::Lyrics;
    }
}

/// Whether the words are wanted, but Up next has their place or lies over them.
pub(crate) fn covered(s: &State) -> bool {
    use crate::song::Words;
    matches!(crate::song::words(s), Words::Hidden | Words::Behind)
}

/// Whether the page is open and there are no words to show on it.
pub(crate) fn none(s: &State) -> bool {
    s.page.is_stage()
        && s.settings.lyrics
        && !crate::browse::listening::episode(s)
        && s.live().is_none()
        && status(s) == Match::Missing
}

/// Show the words, and put Up next away where it has their place, or hide them.
pub(crate) fn toggle(s: &mut State) {
    if s.live().is_some() || !s.settings.lyrics || s.current().is_none() {
        return;
    }
    if crate::browse::listening::episode(s) {
        return;
    }
    if covered(s) {
        s.toggle_queue();
        return;
    }
    if showing(s) {
        s.navigate(Page::NowPlaying);
        return;
    }
    match status(s) {
        // The switch says that there are none.
        Match::Missing if s.page.is_stage() => {}
        Match::Looking if s.page == Page::Lyrics => s.navigate(Page::NowPlaying),
        state => {
            // A card or sheet can close before entering() sees the side tab.
            let closing = (s.page.is_stage() || s.queue_sheet_open()) && super::on_side(s);
            let reading = closing.then(|| (s.lyrics.of, s.lyrics.follow.bookmark()));
            if closing && s.page.is_stage() {
                s.toggle_queue();
            }
            s.navigate(Page::Lyrics);
            if let Some((of, mark)) = reading {
                s.lyrics.panel.carry(of, mark);
            }
            if state == Match::Failed {
                s.lyrics.panel.hold = false;
                super::reload(s);
            }
            if covered(s) {
                s.toggle_queue();
            }
        }
    }
}

/// The bar's Lyrics button and its shortcut. Pressed twice, it leaves you where
/// you were.
pub(crate) fn from_bar(s: &mut State) {
    if s.live().is_some() || crate::browse::listening::episode(s) {
        return;
    }
    if s.lyrics.panel.way_back && s.page.is_stage() && !covered(s) {
        s.back();
        return;
    }
    let back = s.lyrics.panel.way_back || !s.page.is_stage();
    toggle(s);
    s.lyrics.panel.way_back = back && s.page.is_stage();
}

pub(super) fn peeking(s: &State) -> bool {
    s.lyrics.panel.peek && !s.hidden
}

/// Looks the words up while the Lyrics button's tip shows.
pub(crate) fn peek(s: &mut State, on: bool) {
    if s.lyrics.panel.peek != on {
        s.lyrics.panel.peek = on;
        super::sync(s);
    }
}

/// The line that is being sung, or that there are none.
pub(crate) fn sung(s: &State) -> Option<String> {
    if crate::browse::listening::episode(s) {
        return None;
    }
    let l = &s.lyrics;
    match status(s) {
        Match::Missing => Some(s.tr(super::view::status_text(s))),
        Match::Found => {
            let line = &l.lines().get(l.active(s.position_ms)?)?.text;
            (!line.is_empty()).then(|| line.to_string())
        }
        Match::Failed => Some(s.tr(failure(s))),
        Match::Looking => None,
    }
}

/// Only keep the skeleton open across a lookup if it replaces visible lines.
pub(crate) fn poll_panel(s: &mut State) {
    s.lyrics.panel.hold = showing(s);
    if s.lyrics.panel.side.is_some() && !super::on_side(s) {
        s.lyrics.panel.side = None;
    }
}

/// Why there are no lyrics.
pub(crate) fn searched(s: &State) -> &'static str {
    if s.lyrics.sheet.as_ref().is_some_and(|sheet| sheet.picked) {
        return /* tr */ "You chose no lyrics for this song.";
    }
    match (s.settings.lyrics_word_timed, s.settings.lyrics_lrclib) {
        (true, true) =>
        /* tr */
        {
            "Searched Unison, LRCLIB and YouTube Music."
        }
        (true, false) => {
            /* tr */
            "Searched Unison and YouTube Music. LRCLIB is off in Settings."
        }
        (false, true) =>
        /* tr */
        {
            "Searched LRCLIB and YouTube Music."
        }
        (false, false) =>
        /* tr */
        {
            "Searched YouTube Music. LRCLIB is off in Settings."
        }
    }
}
