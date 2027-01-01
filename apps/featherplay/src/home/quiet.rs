//! What a page says when it has nothing to show, and what still plays or opens
//! from there.

use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::Arc;

use featherplay_ytm::convert::podcast_playlist;
use featherplay_ytm::{ApiError, HomeItem};
use rune::{El, Tx, col, row};

use super::shelves::{artwork, captions};
use super::{Tab, request, shortcuts};
use crate::ui::parts::list::{self, Card, Frame};
use crate::ui::parts::quiet::{self as parts, quiet};
use crate::ui::parts::{Can, Glyph, Say, button, say};
use crate::ui::tokens::Type;
use crate::{Page, State};

/// Below this the words go under the sleeve.
const BESIDE: f32 = 560.;
/// Below this the button of a missing part goes under its words. One line lands clear
/// of the player bar when it comes where the page ends.
const IN_LINE: f32 = 400.;
const LEAST: f32 = 122.;
const GAP: f32 = 20.;
const ROWS: usize = 2;

/// What went wrong, and whether there's a better next step than retrying.
pub(crate) struct Trouble {
    pub glyph: Glyph,
    pub title: &'static str,
    pub line: Option<&'static str>,
    pub help: Option<Help>,
}

pub(crate) enum Help {
    SignIn,
    Consent,
}

pub(crate) const CONSENT: &str = /* tr */ "Review Google's consent options in your browser.";
pub(crate) const REFUSED: &str = /* tr */ "The music service refused this request.";

impl Trouble {
    pub(crate) fn of(error: &ApiError) -> Self {
        let (glyph, title, line) = match error {
            ApiError::SignInRequired => (Glyph::Artist, /* tr */ "Sign in to see this", None),
            ApiError::AuthExpired => (
                Glyph::Artist,
                /* tr */ "Your session has ended",
                Some("Sign in to see this."),
            ),
            ApiError::ConsentRequired => (Glyph::Artist, CONSENT, None),
            ApiError::Network(_) if error.refused() => (Glyph::Note, REFUSED, None),
            ApiError::Network(_) => (
                Glyph::Offline,
                /* tr */ "Can't reach the music service",
                Some(/* tr */ "Check the connection, then try again."),
            ),
            ApiError::Parse(_) => (
                Glyph::Note,
                /* tr */ "This page didn't load",
                Some("The music service sent something unexpected."),
            ),
            ApiError::NotFound => (Glyph::Note, /* tr */ "This isn't available", None),
        };
        let help = match error {
            ApiError::SignInRequired | ApiError::AuthExpired => Some(Help::SignIn),
            ApiError::ConsentRequired => Some(Help::Consent),
            _ => None,
        };
        Self {
            glyph,
            title,
            line,
            help,
        }
    }

    pub(crate) fn action_key<'a>(&self, login: &'a str) -> Option<&'a str> {
        Some(match self.help.as_ref()? {
            Help::SignIn => login,
            Help::Consent => "review-consent",
        })
    }

    pub(crate) fn action(&self, s: &State, login: &str, solid: bool) -> Option<El> {
        let key = self.action_key(login)?;
        let (label, press): (_, fn(&mut State)) = match self.help.as_ref()? {
            Help::SignIn => ("Sign in", crate::account::sign_in),
            Help::Consent => (/* tr */ "Open in browser", crate::account::consent),
        };
        Some(button::pill(&s.look, Say::new(key, &s.tr(label)), solid, None).on_press(press))
    }
}

/// The page that says it, with its one button.
pub(crate) fn page(s: &State, of: Glyph, words: [&str; 2], act: Option<El>, width: f32) -> El {
    let [title, line] = words;
    let line = (!line.is_empty()).then_some(line);
    quiet(&s.look, Some(of), title, line, act, width < BESIDE)
}

/// The page stands, but what `title` says did not come. What is on it does not move
/// while that is tried again.
pub(super) fn part(s: &State, what: &Trouble, title: &'static str, act: El, width: f32) -> El {
    let (title, line) = (s.tr(title), what.line.map(|line| s.tr(line)));
    let narrow = width < IN_LINE;
    parts::part(&s.look, what.glyph, &title, line.as_deref(), act, narrow).w(width)
}

pub(crate) fn act(s: &State, key: &str, label: &'static str) -> El {
    button::pill(&s.look, Say::new(key, &s.tr(label)), true, None)
}

pub(crate) fn sign_in(s: &State, key: &str) -> El {
    act(s, key, "Sign in").on_press(crate::account::sign_in)
}

/// Try again. It stays where it is while the answer is awaited.
pub(crate) fn again(s: &State, key: &str, trying: bool, go: fn(&mut State)) -> El {
    try_with(s, key, trying, true, go)
}

pub(crate) fn try_with(s: &State, key: &str, trying: bool, solid: bool, go: fn(&mut State)) -> El {
    let label = if trying && s.page_retry.is_none() {
        s.tr(/* tr */ "Trying…")
    } else {
        s.tr("Try again")
    };
    let can = if trying { Can::Busy } else { Can::Yes };
    let act = button::pill(&s.look, Say::new(key, &label).can(can), solid, None);
    if trying { act } else { act.on_press(go) }
}

/// The way on beside what stands, quieter than a page's own.
pub(super) fn way(s: &State, what: &Trouble, go: fn(&mut State)) -> El {
    what.action(s, "home-sign-in", false)
        .unwrap_or_else(|| try_with(s, "home-retry", s.home.loading(), false, go))
}

/// Covers under a name, as many as two rows hold.
fn covers<'a>(
    s: &State,
    name: &str,
    end: Option<El>,
    items: impl Iterator<Item = Cow<'a, HomeItem>>,
    width: f32,
) -> Option<El> {
    let gap = if width < BESIDE { 16. } else { GAP };
    let columns = ((width + gap) / (LEAST + gap)).floor().max(2.);
    let stride = (width + gap) / columns;
    let side = if s.fit_shelves() {
        stride
    } else {
        stride.floor()
    } - gap;
    let items: Vec<_> = items.take(columns as usize * ROWS).collect();
    if items.is_empty() {
        return None;
    }
    let head = list::head(&s.look, name, end.into_iter().collect());
    let mut rows = col().w_full().gap(22.);
    for (i, line) in items.chunks(columns as usize).enumerate() {
        let one =
            |(j, item): (usize, &Cow<'a, HomeItem>)| card(s, item, i * columns as usize + j, side);
        rows = rows.child(row().gap(gap).children(line.iter().enumerate().map(one)));
    }
    Some(
        col()
            .key("quiet-covers")
            .w_full()
            .pt(28.)
            .gap(10.)
            .child(head)
            .child(rows),
    )
}

fn card(s: &State, item: &HomeItem, i: usize, side: f32) -> El {
    let frame = match item {
        HomeItem::Artist(_) => Frame::Round,
        HomeItem::Playlist(p) if podcast_playlist(&p.id.0) => Frame::Soft,
        _ => Frame::Square,
    };
    let (name, by) = captions(item);
    let by = match item {
        _ if !by.is_empty() => by,
        HomeItem::Album(_) => s.tr("Album"),
        _ => s.tr("Playlist"),
    };
    let source = s.source();
    let menu = {
        let (item, source) = (item.clone(), source.clone());
        move |s: &mut State| crate::menus::open_card(s, item.clone(), source.clone())
    };
    let more = format!("quiet-more-{i}");
    let more = list::card_more(Say::new(&more, &s.tr("More")), side)
        .on_press(crate::menus::opener::button(&more, menu.clone()));
    let playing = crate::playing::item(s, item);
    let mut label = name.to_string();
    crate::playing::tell(s, &mut label, playing);
    let face = Card {
        side,
        hover_held: s.theme.hover_held,
        frame,
        playing,
        by: &by,
        ..Default::default()
    };
    let cover = artwork(s, item, side, Some(frame.corner(side)));
    let key = format!("quiet-card-{i}");
    let item = item.clone();
    let card = list::card(
        &s.look,
        Say::new(&key, &name),
        face,
        cover,
        None,
        more,
        |m| m,
    )
    .label(&label)
    .on_secondary_press(crate::menus::opener::secondary(menu))
    .on_press(move |s: &mut State| {
        // Only for whom it was shown to.
        if Arc::ptr_eq(&s.source(), &source) {
            s.open_item(item.clone());
        }
    });
    col().w(side).child(card)
}

/// Music for whoever has none here yet: what Home already has.
pub(crate) fn music(s: &State, name: &'static str, width: f32) -> Option<El> {
    let mut seen = HashSet::new();
    let items = s.home.feed.shelves.iter().flat_map(|shelf| &shelf.items);
    let items = items.filter(|item| match item {
        HomeItem::Track(_) => false,
        HomeItem::Artist(a) => seen.insert(a.id.0.as_str()),
        HomeItem::Album(a) => seen.insert(a.id.0.as_str()),
        HomeItem::Playlist(p) => seen.insert(p.id.0.as_str()),
    });
    let items = items.map(Cow::Borrowed);
    covers(s, &s.tr(name), None, items, width)
}

/// Home may never have been open.
pub(crate) fn find_music(s: &mut State, _: &mut Tx) {
    if s.home.tab == Tab::Feed && s.home.feed.shelves.is_empty() {
        request(s, false);
    }
}

/// What the PC keeps of the library, the kinds by turns.
pub(super) fn saved(s: &State, width: f32) -> Option<El> {
    let look = &s.look;
    let open = s.tr("Open");
    let label = format!("{open}: {}", s.tr("Library"));
    let open = crate::ui::parts::target(look, Say::new("home-saved", &label), false)
        .h(28.)
        .px(10.)
        .radius(14.)
        .hover_fill(look.hover)
        .child(say(&open, Type::Button, look.ink2))
        .on_press(|s: &mut State| s.navigate(Page::Library));
    covers(
        s,
        &s.tr(/* tr */ "Your saved library"),
        Some(open),
        shortcuts::saved(&s.home).map(Cow::Owned),
        width,
    )
}

/// Home stands, but its `next` part or its renewal did not come.
#[cfg(feature = "probe")]
fn preview_part(s: &mut State, next: bool, what: &str) -> Result<(), String> {
    // After "waiting" or "trying", no answer comes.
    if !s.home.appending {
        crate::probe::wait(s, super::perf_ready)?;
    }
    s.home.invalidate();
    s.home.appending = next;
    if next {
        s.home.feed.more.get_or_insert_with(|| "next".into());
    }
    let lost = Some(ApiError::Network("error sending request".into()));
    match what {
        "offline" => s.home.error = lost,
        "waiting" | "trying" => {
            s.home.tried = lost.filter(|_| what == "trying");
            let never = std::future::pending::<()>();
            s.home.task = Some(s.transport.runtime.spawn(never));
        }
        "failed" => s.home.error = Some(ApiError::Parse("cut short".into())),
        "ended" => s.home.error = Some(ApiError::AuthExpired),
        _ => return Err(format!("No bad day {what}")),
    }
    Ok(())
}

/// Home as it is on a bad day, with a library that the PC keeps.
#[cfg(feature = "probe")]
pub(crate) fn preview(s: &mut State, what: &str) -> Result<(), String> {
    if let Some((part, what)) = what.split_once('-') {
        return preview_part(s, part == "more", what);
    }
    use featherplay_store::LibraryList;
    let fixtures = s.transport.catalog.fixtures().ok_or("No demo catalog")?;
    let said = |e: ApiError| e.to_string();
    let albums = fixtures.library_albums().map_err(said)?;
    let artists = fixtures.library_artists().map_err(said)?;
    super::preview_returning(s)?;
    let albums: Vec<_> = albums.into_iter().map(HomeItem::Album).collect();
    let artists: Vec<_> = artists.into_iter().map(HomeItem::Artist).collect();
    super::library(&mut s.home, &albums, LibraryList::Albums);
    super::library(&mut s.home, &artists, LibraryList::Artists);
    s.home.invalidate();
    s.home.feed = Default::default();
    let lost = Some(ApiError::Network("error sending request".into()));
    match what {
        "offline" => s.home.error = lost,
        "trying" => {
            s.home.tried = lost;
            let never = std::future::pending::<()>();
            s.home.task = Some(s.transport.runtime.spawn(never));
        }
        "failed" => s.home.error = Some(ApiError::Parse("cut short".into())),
        "empty" => {}
        _ => return Err(format!("No bad day {what}")),
    }
    Ok(())
}

#[cfg(all(test, feature = "probe"))]
pub(super) mod tests {
    use rune::{Env, Runtime, tooling::HeadlessScopeGuard};

    use crate::browse::{self, tests::wait_for};
    use crate::{State, probe, shell};

    pub(in crate::home) fn window(page: &str, day: impl FnOnce(&mut State)) -> Runtime<State> {
        tall(page, 760., day)
    }

    fn tall(page: &str, height: f32, day: impl FnOnce(&mut State)) -> Runtime<State> {
        let mut s = probe::start(page, true).unwrap();
        day(&mut s);
        let mut rt = shell::app(s).headless_runtime((1100., height), Env::new(true, 1.));
        rt.set_system_reduced_motion(true);
        rt.frame(1. / 60.);
        rt
    }

    pub(in crate::home) fn says(rt: &Runtime<State>, words: &str) -> usize {
        let all = rt.elements().into_iter();
        all.filter(|e| e.text.as_deref() == Some(words)).count()
    }

    pub(in crate::home) fn click(rt: &mut Runtime<State>, key: &str) {
        let [x, y, w, h] = rt.presented(key).unwrap_or_else(|| panic!("no {key}")).0;
        let (x, y) = (x + w * 0.5, y + h * 0.5);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1. / 60.);
    }

    /// What went wrong stands there until the answer comes, and the button with
    /// it. What the PC keeps can be opened meanwhile.
    #[test]
    fn home_without_a_connection_keeps_its_words_while_it_tries_and_offers_what_is_kept() {
        let _scope = HeadlessScopeGuard::enter();
        let title = "Can't reach the music service";
        let mut rt = window("home", |s| super::preview(s, "trying").unwrap());
        assert_eq!(says(&rt, title), 1, "the page went while it was tried");
        assert_eq!(says(&rt, "Trying\u{2026}"), 1);
        // No answer comes here, so only another request would change this.
        let asked = rt.state.home.generation;
        click(&mut rt, "home-retry");
        assert_eq!(rt.state.home.generation, asked, "asked twice");

        let mut rt = window("home", |s| super::preview(s, "offline").unwrap());
        assert_eq!(says(&rt, title), 1);
        assert_eq!(says(&rt, "Your saved library"), 1);
        click(&mut rt, "home-retry");
        probe::wait(&mut rt.state, crate::home::perf_ready).unwrap();
        rt.update(|_, _| ());
        rt.frame(1. / 60.);
        assert_eq!(says(&rt, title), 0);
    }

    /// The page stands without its next part. What went wrong stays at its end while
    /// that is tried again, and goes when it comes.
    #[test]
    fn the_next_part_of_home_keeps_its_words_while_it_is_tried_and_goes_when_it_comes() {
        let _scope = HeadlessScopeGuard::enter();
        let title = "More of Home didn't load";
        let open = |day| {
            tall("still-recorded-home", 9000., |s| {
                super::preview(s, day).unwrap()
            })
        };
        let mut rt = open("more-trying");
        assert_eq!(says(&rt, title), 1, "it went while it was tried");
        assert_eq!(says(&rt, "Trying\u{2026}"), 1);
        let asked = rt.state.home.generation;
        click(&mut rt, "home-retry");
        assert_eq!(rt.state.home.generation, asked, "asked twice");

        // Another read's answer would try the page again, so none may be on its way.
        let mut rt = tall("still-recorded-home", 9000., |_| ());
        wait_for(&mut rt, "the shortcuts", |rt| {
            crate::home::settled(&rt.state)
        });
        rt.update(|s, _| super::preview(s, "more-offline").unwrap());
        rt.frame(1. / 60.);
        assert_eq!(says(&rt, title), 1);
        let at = |rt: &Runtime<State>| rt.presented("home-shelves").unwrap().0[..2].to_vec();
        let (stood, place) = (rt.state.home.shelves().len(), at(&rt));
        click(&mut rt, "home-retry");
        probe::wait(&mut rt.state, crate::home::perf_ready).unwrap();
        rt.update(|_, _| ());
        rt.frame(1. / 60.);
        assert_eq!(says(&rt, title), 0);
        assert!(rt.state.home.shelves().len() > stood, "nothing came");
        assert_eq!(at(&rt), place, "the shelves moved");
    }

    /// A list whose songs did not come still has its name, and says where the
    /// songs would be what happened. One that came in part says so at its end.
    #[test]
    fn a_list_that_did_not_come_keeps_its_name_and_one_in_part_says_how_much() {
        let _scope = HeadlessScopeGuard::enter();
        for day in ["failed", "partly", "waits"] {
            let mut name = String::new();
            let rt = window("playlist", |s| {
                super::super::preview_returning(s).unwrap();
                name = browse::playlist(s).unwrap().summary.title.clone();
                browse::preview(s, day).unwrap();
            });
            assert!(
                rt.elements()
                    .iter()
                    .any(|e| e.role == "heading" && e.text.as_deref() == Some(&name)),
                "{day}: no heading for {name}"
            );
            let all = usize::from(day == "failed");
            assert_eq!(says(&rt, "The songs didn't load"), all, "{day}");
            let count = browse::playlist(&rt.state).map_or(0, |p| p.tracks.len());
            let part = says(&rt, &format!("{count} of 23 songs loaded."));
            assert_eq!(part, usize::from(day == "partly"), "{day}");
            assert_eq!(
                rt.presented("browse-retry").is_some(),
                day != "waits",
                "{day}"
            );
        }
    }

    /// Nobody signed in, nothing saved and a library that did not come are three
    /// things, each with the one way on.
    #[test]
    fn a_library_without_a_shelf_says_which_it_is_and_has_one_way_on() {
        let _scope = HeadlessScopeGuard::enter();
        for (day, title, act) in [
            ("out", "Sign in to see your library", "browse-login"),
            ("empty", "Your library starts here", "library-first"),
            ("failed", "Your library didn't load", "browse-retry"),
        ] {
            let rt = window("library", |s| {
                probe::wait(s, browse::perf_ready).unwrap();
                browse::preview(s, day).unwrap();
            });
            assert_eq!(says(&rt, title), 1, "{day}");
            let acts = ["browse-login", "library-first", "browse-retry"];
            let there: Vec<_> = acts
                .into_iter()
                .filter(|key| rt.presented(key).is_some())
                .collect();
            assert_eq!(there, [act], "{day}");
        }
    }
}
