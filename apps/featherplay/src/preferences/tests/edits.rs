//! What is typed and not saved yet: it belongs to its field and to what it is
//! for, whatever else happens on the page.

use featherplay_controller::controller::ListenBrainzStatus;

use super::editor::Field;
use super::safety::{connected, is_there, sent, to_row};
use super::*;

const LOGIN: &str = "Proxy credentials";

fn hold(key: char) -> KeyEvent {
    KeyEvent {
        key: Key::Command(key),
        mods: crate::probe::PRIMARY,
    }
}

/// In the place of what stands in the field.
fn types(rt: &mut Runtime<State>, field: Field, text: &str) {
    let key = field.key();
    rt.update(|_, tx| {
        tx.scroll_key_to(key.as_str(), 200.);
        tx.focus(key.as_str(), true);
    });
    settle(rt);
    assert_eq!(rt.presented_focus_key(), Some(key.as_str()));
    press(rt, hold('a'));
    press(rt, Key::Text(text.into()));
}

fn finds(rt: &mut Runtime<State>, text: &str) {
    rt.click("preferences-search");
    settle(rt);
    press(rt, hold('a'));
    press(rt, Key::Text(text.into()));
}

fn draft(rt: &Runtime<State>, field: Field) -> &str {
    rt.state.preferences.drafts.text(field)
}

fn shown(rt: &Runtime<State>) -> String {
    format!("{:?}", rt.accessibility_tree())
}

/// The whole window has the colour that is under the pointer, and the row says
/// what becomes of it in the dark and in the light.
#[test]
fn the_window_follows_a_colour_that_is_dragged_and_keeps_only_the_last() {
    use featherplay_store::{Accent, AccentColour};

    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(|s| {
        s.settings.accent = Accent::Custom;
        s.settings.custom_accent = AccentColour(0x101010);
        s.update_theme();
    });
    to_row(&mut rt, "Accent");
    let texts = |rt: &Runtime<State>| -> Vec<String> {
        rt.elements().into_iter().filter_map(|e| e.text).collect()
    };
    let drawn = rt.state.theme.accent.hex()[..7].to_uppercase();
    assert_ne!(drawn, "#101010");
    assert!(texts(&rt).iter().any(|t| t.contains(&drawn)), "{drawn}");
    // The dark one is another colour than the light one, which stays.
    assert!(texts(&rt).iter().any(|t| t.contains("#101010")));

    let [x, y, w, h] = rt.presented("pref-Hue").unwrap().0;
    let at = |part: f32| (x + w * part, y + h * 0.5);
    let was = rt.state.theme.accent;
    let mut out = rt.state.transport.capture_actions();
    let (px, py) = at(0.2);
    rt.pointer_move(px, py);
    rt.pointer_down(px, py);
    let mut seen = vec![was];
    for part in [0.4, 0.6, 0.8] {
        let (px, py) = at(part);
        rt.pointer_move(px, py);
        settle(&mut rt);
        assert!(!seen.contains(&rt.state.theme.accent), "at {part}");
        assert_eq!(rt.state.look.accent, rt.state.theme.accent);
        seen.push(rt.state.theme.accent);
    }
    assert_eq!(rt.state.settings.custom_accent, AccentColour(0x101010));
    assert!(sent(&mut out).is_empty(), "nothing is saved on the way");
    // Taken back, it is as it was.
    press(&mut rt, Key::Escape);
    assert_eq!(rt.state.theme.accent, was);
    rt.pointer_up(px, py);
    settle(&mut rt);
    assert_eq!(rt.state.theme.accent, was);
    assert!(sent(&mut out).is_empty());

    let (px, py) = at(0.5);
    rt.pointer_move(px, py);
    rt.pointer_down(px, py);
    settle(&mut rt);
    rt.pointer_up(px, py);
    settle(&mut rt);
    assert_eq!(sent(&mut out).len(), 1);
    let kept = rt.state.theme.accent;
    assert_ne!(kept, was);
    rt.update(|s, _| s.update_theme());
    assert_eq!(rt.state.theme.accent, kept, "what is kept is what was seen");

    // The colours of a contrast theme win. The picker says that instead of
    // showing a colour that nothing has, also when it comes in the middle of a drag.
    rt.pointer_down(px, py);
    let (px, py) = at(0.7);
    rt.pointer_move(px, py);
    settle(&mut rt);
    let link = rune::Color::srgb(0x75e9fc);
    rt.set_system_contrast(Some(rune::SystemContrast {
        window: rune::Color::BLACK,
        text: rune::Color::WHITE,
        highlight: rune::Color::WHITE,
        highlight_text: rune::Color::BLACK,
        disabled: rune::Color::WHITE,
        button: rune::Color::BLACK,
        button_text: rune::Color::WHITE,
        link,
    }));
    settle(&mut rt);
    assert_eq!(rt.state.theme.accent, link);
    assert!(shown(&rt).contains("A Windows contrast theme sets the colours."));
    assert!(rt.find("pref-Hue").is_none());
    assert!(!texts(&rt).iter().any(|t| t.contains('#')), "a code shows");
    rt.pointer_up(px, py);
    rt.click("pref-Accent-1");
    settle(&mut rt);
    assert_eq!(rt.state.settings.accent, Accent::Custom);
    assert!(sent(&mut out).is_empty(), "a colour was saved");
    // Without it everything is as it was.
    rt.set_system_contrast(None);
    settle(&mut rt);
    assert_eq!(rt.state.theme.accent, kept);
    assert!(rt.find("pref-Hue").is_some());
}

#[test]
fn rejected_values_show_the_correction_above_the_player() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = sized(480., |s| {
        open_all(s);
        s.settings.accent = featherplay_store::Accent::Custom;
        s.settings.colour_theme = ColourTheme::Default;
        s.settings.zoom = 150;
    });
    rt.set_viewport((480., 600.), 1.);
    let _actions = rt.state.transport.capture_actions();
    for (field, name, bad) in [
        (Field::Colour, "Accent", "#12"),
        (Field::Port, "Port", "0"),
        (Field::Proxy, "Proxy", "wrong address"),
        (Field::Minutes, "Minutes", "-1"),
        (Field::LyricFormat, "Lyric format", "oops"),
        (Field::LyricOffset, "Lyrics offset", "10001"),
        (Field::DiscordId, "Custom app ID", "123"),
    ] {
        if field == Field::Proxy {
            // Reject two drafts in turn without leaving the same page.
            assert!(rt.presented("pref-correction-Port").is_some());
        } else {
            let (tab, entry) = table::find(name).unwrap();
            rt.update(|s, _| page::land(s, tab, entry));
            settle(&mut rt);
        }
        let key = field.key();
        let bar = rt.state.wheel.bar_top.get();
        types(&mut rt, field, bad);
        for save in [false, true] {
            if save {
                press(&mut rt, Key::Tab);
                assert_eq!(
                    rt.presented_focus_key(),
                    Some(format!("pref-save-{field:?}").as_str())
                );
            }
            // Leave room for the focused control, but not the correction.
            let target = rt.presented_focus_key().unwrap().to_owned();
            let top = rt.presented(LIST).unwrap().0[1];
            let h = rt.presented(&target).unwrap().0[3];
            rt.update(|_, tx| tx.scroll_key_to(target, bar - top - h - 12.));
            settle(&mut rt);
            press(&mut rt, Key::Enter);
            let why = rt.state.preferences.drafts.wrong(field).unwrap();
            let hint = format!("pref-correction-{field:?}");
            assert!(rt.presented(&hint).is_some());
            if field == Field::Proxy {
                assert!(rt.presented("pref-correction-Port").is_none());
                assert_eq!(draft(&rt, Field::Port), "0");
            }
            let all = rt.elements();
            let note = all.iter().find(|e| e.text.as_deref() == Some(why)).unwrap();
            let [_, y, _, h] = note.rect;
            let [_, title, _, height] = rt.presented(frame::PICKER).unwrap().0;
            assert!(
                rt.presented(&key).unwrap().0[1] >= title + height + 24.,
                "{field:?}"
            );
            assert!(
                y + h <= bar + 1. && !note.text_cut,
                "{field:?} from Save {save}"
            );
        }
    }
}

#[test]
fn unblocking_an_artist_returns_to_the_list_button() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(|s| {
        s.filters.artists = ["One", "Two"]
            .map(|name| ArtistRef {
                id: None,
                name: name.into(),
            })
            .to_vec();
    });
    let mut actions = rt.state.transport.capture_actions();
    let (tab, entry) = table::find("Blocked artists").unwrap();
    rt.update(|s, _| page::land(s, tab, entry));
    settle(&mut rt);
    press(&mut rt, Key::Enter);
    press(&mut rt, Key::Tab);
    press(&mut rt, Key::Enter);
    let unblocked = std::iter::from_fn(|| actions.try_recv().ok()).find_map(|a| match a {
        Action::BlockArtist(artist, false) => Some(artist),
        _ => None,
    });
    let Some(artist) = unblocked else {
        panic!("no request to unblock the first artist");
    };
    assert_eq!(artist.name, "Two");
    let mut filters = rt.state.filters.clone();
    assert!(filters.unblock(&artist));
    rt.state
        .post()
        .send(move |s| s.event(UiEvent::Filters(filters)));
    settle(&mut rt);
    assert_eq!(rt.presented_focus_key(), Some("pref-Blocked artists"));
    press(&mut rt, Key::Enter);
    assert!(sent(&mut actions).is_empty());
}

#[test]
fn unblocking_the_last_artist_closes_the_list_and_keeps_focus() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(|s| {
        s.filters.artists = vec![ArtistRef {
            id: None,
            name: "One".into(),
        }];
    });
    let mut actions = rt.state.transport.capture_actions();
    let (tab, entry) = table::find("Blocked artists").unwrap();
    rt.update(|s, _| page::land(s, tab, entry));
    settle(&mut rt);
    press(&mut rt, Key::Enter);
    press(&mut rt, Key::Tab);
    press(&mut rt, Key::Enter);
    let unblocked = std::iter::from_fn(|| actions.try_recv().ok()).find_map(|a| match a {
        Action::BlockArtist(artist, false) => Some(artist),
        _ => None,
    });
    let artist = unblocked.expect("no request to unblock the last artist");
    let mut filters = rt.state.filters.clone();
    assert!(filters.unblock(&artist));
    assert!(filters.artists.is_empty());
    rt.state
        .post()
        .send(move |s| s.event(UiEvent::Filters(filters)));
    settle(&mut rt);
    assert!(
        rt.state.preferences.open.is_none(),
        "Open::Blocked should close once no blocked artists remain"
    );
    assert!(
        rt.presented_focus_key().is_some(),
        "keyboard focus should not be dropped when the last blocked artist is removed"
    );
    finds(&mut rt, "nothing like it");
    assert!(
        rt.find(&row("Blocked artists")).is_none(),
        "empty Blocked artists row should not stay pinned in Settings search"
    );
}

#[test]
fn a_value_that_is_typed_stays_until_it_is_saved_or_taken_back() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(connected);
    let port = row("Port");
    to_row(&mut rt, "Port");
    types(&mut rt, Field::Port, "24680");
    for text in ["a", "mono"] {
        finds(&mut rt, text);
        assert_eq!(draft(&rt, Field::Port), "24680", "{text}");
        assert!(rt.find("pref-save-Port").is_some(), "{text}");
    }
    // It is not something that was found.
    assert_eq!(rt.state.preferences.first.get(), Some("Mono"));
    let counts = rt.state.preferences.counts.get().unwrap();
    assert_eq!(counts[Tab::Network as usize], 0);
    // Too few letters for a search go too as a section is opened.
    finds(&mut rt, "a");
    second_section(&mut rt);
    assert_eq!(rt.state.preferences.tab, Tab::Sound);
    assert_eq!(rt.state.preferences.search.text, "");
    to_row(&mut rt, "Port");
    assert_eq!(draft(&rt, Field::Port), "24680");
    finds(&mut rt, "nothing like it");
    assert!(rt.find(&port).is_some());
    rt.click("pref-save-Port");
    settle(&mut rt);
    assert_eq!(rt.state.settings.local_api_port, 24680);
    assert!(rt.find(&port).is_none(), "nothing is typed there any more");

    // As it was, it is still being typed until the field is left.
    to_row(&mut rt, "Port");
    types(&mut rt, Field::Port, "1");
    finds(&mut rt, "mono");
    types(&mut rt, Field::Port, "24680");
    assert!(rt.find(&port).is_some());
    rt.click("preferences-search");
    settle(&mut rt);
    assert!(rt.find(&port).is_none(), "it is as it is saved");

    // Escape takes it back, and so does leaving the page.
    for leaves in [false, true] {
        to_row(&mut rt, "Port");
        types(&mut rt, Field::Port, "1");
        if leaves {
            rt.update(|s, _| s.navigate(crate::Page::Home));
            settle(&mut rt);
            rt.update(|s, _| s.navigate(crate::Page::Settings));
            settle(&mut rt);
        } else {
            press(&mut rt, Key::Escape);
            // The keyboard is where it goes from a switch, also with nothing typed.
            let section = format!("preferences-tab-{}", Tab::Network as usize);
            assert_eq!(rt.presented_focus_key(), Some(section.as_str()));
            rt.update(|_, tx| tx.focus(Field::Port.key(), true));
            settle(&mut rt);
            press(&mut rt, Key::Escape);
            assert_eq!(rt.presented_focus_key(), Some(section.as_str()));
        }
        assert_ne!(draft(&rt, Field::Port), "1");
    }
    // Enter saves it, and the keyboard stays in the field.
    to_row(&mut rt, "Port");
    types(&mut rt, Field::Port, "24681");
    press(&mut rt, Key::Enter);
    assert_eq!(rt.state.settings.local_api_port, 24681);
    let field = Field::Port.key();
    assert_eq!(rt.presented_focus_key(), Some(field.as_str()));
    // Among what a search found, the value goes back first and then the search.
    finds(&mut rt, "port");
    types(&mut rt, Field::Port, "1");
    press(&mut rt, Key::Escape);
    assert_ne!(draft(&rt, Field::Port), "1");
    assert_eq!(rt.state.preferences.search.text, "port");
    assert_eq!(rt.presented_focus_key(), Some(field.as_str()));
    press(&mut rt, Key::Escape);
    assert_eq!(rt.state.preferences.search.text, "");
    // One that nobody types in follows what is saved, and asks for no frame.
    to_row(&mut rt, "Port");
    rt.update(|s, _| s.settings.local_api_port = 13579);
    settle(&mut rt);
    assert!(shown(&rt).contains("13579"));
    // What Home asked for before builds this page too, whenever it comes.
    crate::probe::journeys::desk::landed(&mut rt);
    let commits = rt.stats.commits;
    settle(&mut rt);
    assert_eq!(rt.stats.commits, commits, "a field at rest builds the page");

    // A colour goes with its field, as another accent is chosen.
    rt.update(|s, _| {
        s.settings.colour_theme = ColourTheme::Default;
        s.settings.accent = featherplay_store::Accent::Custom;
        s.update_theme();
    });
    to_row(&mut rt, "Accent");
    types(&mut rt, Field::Colour, "#12");
    assert_eq!(draft(&rt, Field::Colour), "#12");
    rt.click("pref-Accent-1");
    settle(&mut rt);
    finds(&mut rt, "mono");
    assert!(rt.find(&row("Accent")).is_none());
    // High contrast has an accent of its own, and that is all that is said.
    rt.update(|s, _| {
        s.settings.colour_theme = ColourTheme::HighContrastDark;
        s.settings.accent = featherplay_store::Accent::Cover;
        s.update_theme();
    });
    to_row(&mut rt, "Accent");
    assert!(shown(&rt).contains("Set by the theme"));
    assert!(!shown(&rt).contains("Grey when it has no colour"));
}

#[test]
fn a_sign_in_waits_for_its_address_and_goes_with_it() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(connected);
    let mut actions = rt.state.transport.capture_actions();
    let first = "Save the address first.";
    let form = |rt: &mut Runtime<State>| {
        to_row(rt, LOGIN);
        rt.click(&format!("pref-{LOGIN}"));
        settle(rt);
    };

    // Another address is typed and not saved, and then a password for it.
    to_row(&mut rt, "Proxy");
    types(&mut rt, Field::Proxy, "http://b.invalid:8080");
    form(&mut rt);
    assert!(shown(&rt).contains(first));
    types(&mut rt, Field::ProxyPassword, "for-b");
    press(&mut rt, Key::Enter);
    assert_eq!(sent(&mut actions), [""; 0], "it went to the other address");
    rt.update(|_, tx| tx.scroll_key_to("pref-save-Proxy", 200.));
    settle(&mut rt);
    rt.click("pref-save-Proxy");
    settle(&mut rt);
    assert_eq!(sent(&mut actions).len(), 1);
    assert_eq!(rt.state.settings.proxy, "http://b.invalid:8080");
    assert!(!shown(&rt).contains(first));
    rt.click("pref-save");
    settle(&mut rt);
    let login = sent(&mut actions);
    assert_eq!(login.len(), 1);
    assert!(login[0].contains("http://b.invalid:8080"), "{login:?}");
    assert!(!login[0].contains("for-b"), "{login:?}");

    // A password that was typed for the one before.
    form(&mut rt);
    types(&mut rt, Field::ProxyPassword, "for-b");
    types(&mut rt, Field::Proxy, "http://c.invalid:8080");
    assert!(shown(&rt).contains(first));
    rt.click("pref-save-Proxy");
    settle(&mut rt);
    assert_eq!(rt.state.preferences.open, None);
    assert_eq!(draft(&rt, Field::ProxyPassword), "");
    assert_eq!(sent(&mut actions).len(), 1);
}

#[test]
fn what_is_removed_takes_its_form_along() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(connected);
    let mut actions = rt.state.transport.capture_actions();
    let brainz = "Scrobble to ListenBrainz";
    for (name, change, field, remove) in [
        (
            LOGIN,
            "pref-Proxy credentials",
            Field::ProxyPassword,
            "pref-proxy-forget",
        ),
        (
            brainz,
            "pref-brainz-change",
            Field::Token,
            "pref-brainz-disconnect",
        ),
    ] {
        to_row(&mut rt, name);
        rt.click(change);
        settle(&mut rt);
        types(&mut rt, field, "a-secret");
        // Another section and a search leave it alone.
        open(&mut rt, Tab::Sound);
        finds(&mut rt, "mono");
        assert!(rt.find(&field.key()).is_some(), "{name}");
        assert_eq!(draft(&rt, field), "a-secret");
        to_row(&mut rt, name);
        sent(&mut actions);
        rt.click(remove);
        settle(&mut rt);
        assert_eq!(rt.state.preferences.open, None, "{name}");
        assert_eq!(draft(&rt, field), "", "{name}");
        press(&mut rt, Key::Enter);
        let out = sent(&mut actions);
        assert!(!out.iter().any(|a| a.contains("Save")), "{name}: {out:?}");

        // Leaving the page is the end of it too.
        if is_there(&rt, change) {
            rt.click(change);
            settle(&mut rt);
            types(&mut rt, field, "a-secret");
            rt.update(|s, _| s.navigate(crate::Page::Home));
            settle(&mut rt);
            assert_eq!(draft(&rt, field), "", "{name}");
            rt.update(|s, _| s.navigate(crate::Page::Settings));
            settle(&mut rt);
        }
    }

    // Disconnected or connected from somewhere else.
    for (was, then) in [
        (ListenBrainzStatus::SignedIn, ListenBrainzStatus::SignedOut),
        (ListenBrainzStatus::SignedOut, ListenBrainzStatus::SignedIn),
    ] {
        rt.update(|s, _| s.preferences.services.brainz = Some(was));
        to_row(&mut rt, brainz);
        rt.click(if was == ListenBrainzStatus::SignedIn {
            "pref-brainz-change"
        } else {
            "pref-Scrobble to ListenBrainz"
        });
        settle(&mut rt);
        types(&mut rt, Field::Token, "a-secret");
        rt.update(|s, _| s.preferences.services.brainz = Some(then));
        settle(&mut rt);
        assert_eq!(rt.state.preferences.open, None);
        assert_eq!(draft(&rt, Field::Token), "");
    }
}

#[test]
fn a_saved_sign_in_is_not_shown_and_its_form_opens_where_it_was_found() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(connected);
    let ask = format!("pref-{LOGIN}");
    finds(&mut rt, "ada");
    assert!(rt.find(&row(LOGIN)).is_none(), "its name is searched");
    finds(&mut rt, "saved credentials");
    assert!(!shown(&rt).contains("ada"));
    rt.click(&ask);
    settle(&mut rt);
    let user = Field::ProxyUser.key();
    assert_eq!(rt.presented_focus_key(), Some(user.as_str()));
    assert_eq!(draft(&rt, Field::ProxyUser), "ada");
    assert!(!shown(&rt).contains("ada"));
    finds(&mut rt, "mono");
    assert!(rt.find(&user).is_some(), "gone while it is being typed");
    to_row(&mut rt, LOGIN);
    rt.click("pref-cancel");

    // A password alone is a sign-in too.
    featherplay_proxy::set_custom("http://:secret@localhost:8080").unwrap();
    rt.update(|_, tx| tx.request_poll());
    settle(&mut rt);
    let tree = rt.accessibility_tree();
    let mut nodes = tree.nodes.iter().map(|(_, node)| node);
    let node = nodes.find(|n| n.author_id() == Some(ask.as_str())).unwrap();
    assert!(node.label().unwrap().starts_with("Change"));
}

#[test]
fn a_rejected_value_keeps_its_hint_in_the_current_language() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(open_all);
    let _actions = rt.state.transport.capture_actions();
    to_row(&mut rt, "Lyrics offset");
    let field = Field::LyricOffset;
    types(&mut rt, field, "10001");
    press(&mut rt, Key::Enter);
    for language in ["pt-BR", "en"] {
        rt.update(|s, _| assert!(save(s, Change::Language(language.into()))));
        settle(&mut rt);
        let hint = rt.state.tr("Enter milliseconds from -10000 to 10000.");
        assert_eq!(draft(&rt, field), "10001");
        assert_eq!(
            rt.state.preferences.drafts.wrong(field),
            Some(hint.as_str())
        );
        assert!(
            rt.elements()
                .iter()
                .any(|e| !e.exiting && e.text.as_deref() == Some(hint.as_str()))
        );
    }
}

#[test]
fn discord_lyrics_validate_the_format_and_offset_and_preview_without_sharing() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(|s| {
        s.settings.discord = false;
        s.preferences.services.discord =
            Some(featherplay_controller::presence::Status::Unavailable);
    });
    to_row(&mut rt, "Live lyrics");
    let named = |rt: &Runtime<State>, name: &str| {
        rt.accessibility_tree()
            .nodes
            .iter()
            .any(|(_, node)| node.label() == Some(name))
    };
    assert!(named(&rt, "Live lyrics"));
    assert!(!named(&rt, "Romanize lyrics"));
    rt.update(|_, tx| tx.focus("pref-Live lyrics", true));
    settle(&mut rt);
    press(&mut rt, Key::Enter);
    assert!(rt.state.settings.discord_options.live_lyrics);
    assert!(named(&rt, "Romanize lyrics"));
    to_row(&mut rt, "Lyric format");
    types(&mut rt, Field::LyricFormat, "missing the placeholder");
    press(&mut rt, Key::Enter);
    assert!(
        rt.state
            .preferences
            .drafts
            .wrong(Field::LyricFormat)
            .is_some()
    );
    types(&mut rt, Field::LyricFormat, "♪ {lyrics}");
    press(&mut rt, Key::Enter);
    assert_eq!(rt.state.settings.discord_options.lyric_format, "♪ {lyrics}");
    assert!(
        rt.elements()
            .iter()
            .any(|el| el.text.as_deref() == Some("♪ A little light along the way"))
    );
    types(&mut rt, Field::LyricOffset, "10001");
    press(&mut rt, Key::Enter);
    assert_eq!(rt.state.settings.discord_options.lyric_offset_ms, 0);
    types(&mut rt, Field::LyricOffset, "-750");
    press(&mut rt, Key::Enter);
    assert_eq!(rt.state.settings.discord_options.lyric_offset_ms, -750);
    assert!(!rt.state.settings.discord);
}
