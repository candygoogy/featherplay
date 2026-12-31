//! Settings as somebody uses them, whatever way leads to the sections.

use rune::{Key, KeyEvent, Mods, Runtime, TextEdit, tooling::HeadlessScopeGuard};

use featherplay_core::{
    model::{ArtistRef, TrackId},
    tr,
};
use featherplay_store::{
    ColourTheme, DiscordTime, Loudness, LyricsSize, ReduceMotion, Settings, StripPlace, StripSize,
};

use super::page::{FILTERED, LIST};
use super::table::{self, LOGIN, SECTIONS};
use super::*;

mod each;
mod edits;
mod file;
mod fits;
mod headphones;
mod moves;
mod safety;
mod ways;

fn window(set: impl FnOnce(&mut State)) -> Runtime<State> {
    sized(1280., set)
}

fn sized(width: f32, set: impl FnOnce(&mut State)) -> Runtime<State> {
    let mut s = crate::probe::start("still-settings", true).unwrap();
    s.settings.reduce_motion = ReduceMotion::On;
    preview_discord(&mut s);
    s.preferences.tab = Tab::Playback;
    set(&mut s);
    let mut rt = crate::browse::tests::window(s, (width, 800.));
    rt.frame(0.5);
    rt
}

/// Every setting that others hang under.
fn open_all(s: &mut State) {
    let p = &mut s.settings;
    p.crossfade = 2;
    p.sleep_timer = true;
    p.find_speakers = true;
    p.lyrics = true;
    p.lyrics_translation = true;
    p.desktop_lyrics.on = true;
    p.scrobbling = true;
    p.keep_listening_stats = true;
    p.discord_options.clear_on_pause = true;
    p.discord_options.live_lyrics = true;
    p.colour_theme = ColourTheme::Nord;
    p.shortcuts = true;
    p.hotkeys = Some(editor::default_keys());
    p.quick_search = true;
    p.proxy = "http://localhost:8080".into();
    p.local_api = true;
    p.check_for_updates = true;
}

fn settle(rt: &mut Runtime<State>) {
    for _ in 0..5 {
        rt.frame(1. / 60.);
    }
}

/// The covers are read on other threads, and each brings a view when it lands.
fn covers_landed(rt: &mut Runtime<State>) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !crate::art::perf_ready(&rt.state) {
        assert!(std::time::Instant::now() < until, "the covers never came");
        std::thread::park_timeout(std::time::Duration::from_millis(2));
        rt.frame(1. / 60.);
    }
}

fn press(rt: &mut Runtime<State>, key: impl Into<KeyEvent>) {
    crate::probe::tap(rt, key);
    settle(rt);
}

fn second_section(rt: &mut Runtime<State>) {
    // Option types in a focused Mac editor. Use the shortcut from outside it.
    if rt.key_platform() == rune::KeyPlatform::Mac
        && rt.presented_focus_key() == Some("preferences-search")
    {
        rt.update(|_, tx| tx.blur());
        settle(rt);
    }
    press(
        rt,
        KeyEvent {
            key: Key::Text("2".into()),
            mods: Mods::ALT,
        },
    );
}

fn open(rt: &mut Runtime<State>, tab: Tab) {
    rt.click(&format!("preferences-tab-{}", tab as usize));
    settle(rt);
}

fn look_for(rt: &mut Runtime<State>, text: &str) {
    rt.update(|s, _| {
        s.preferences.search = TextEdit::new(text.to_owned());
        page::searched(s);
    });
    settle(rt);
}

fn row(name: &str) -> String {
    format!("pref-row-{name}")
}

fn offset(rt: &Runtime<State>, list: &str) -> f64 {
    rt.scroll_offset_f64(list).unwrap().1
}

/// Somebody was sent to this setting, and the next key there does no harm: the
/// focus is on the row, its own control, one of its answers or its field. Whatever
/// else is in a row removes, resets, sends or fetches something.
fn landed(rt: &Runtime<State>, tab: Tab, e: &table::Entry) {
    let label = e.label(&rt.state);
    assert_eq!(rt.state.preferences.tab, tab, "{label}");
    let at = rt.presented_focus_key().unwrap_or_default();
    let own = format!("pref-{}", e.name);
    let typed = match e.name {
        "Port" => "pref-edit-Port",
        "Minutes" => "pref-edit-Minutes",
        "Custom app ID" => "pref-edit-DiscordId",
        "Lyric format" => "pref-edit-LyricFormat",
        "Lyrics offset" => "pref-edit-LyricOffset",
        "Proxy" => "pref-edit-Proxy",
        _ => own.as_str(),
    };
    let main = at == typed || typed == own && at.starts_with(&format!("{own}-"));
    // On Wayland these rows have an explanation in place of a switch.
    let safe = match e.name {
        "Desktop lyrics" if !table::floats(&rt.state) => at == "info-Desktop lyrics",
        "Quick search from anywhere" if !table::hears_keys(&rt.state) => {
            at == "info-Quick search from anywhere"
        }
        _ => at == row(e.name) || (main && e.name != "Clear activity"),
    };
    assert!(safe, "{label} leads to {at:?}");
    let (_, y) = rt.find(&row(e.name)).unwrap();
    assert!((0. ..800.).contains(&y), "{label} is out of view: {y}");
}

#[test]
fn a_setting_that_waits_for_another_one_says_so_and_leads_there() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(|s| {
        s.settings.crossfade = 0;
        s.settings.lyrics_translation = false;
        s.settings.local_api = false;
        s.settings.discord = false;
    });
    let waits: Vec<_> = table::all()
        .filter(|(_, e)| e.available(&rt.state))
        .filter_map(|(tab, e)| Some((tab, e, e.blocker(&rt.state)?)))
        .collect();
    assert!(waits.len() > 15, "only {}", waits.len());
    for (tab, e, first) in waits {
        open(&mut rt, tab);
        let needs = tr!("Needs {}", table::find(first).unwrap().1.label(&rt.state));
        // Every one of its controls, also for somebody who hears them.
        let tree = rt.accessibility_tree();
        let own = format!("pref-{}", e.name);
        let controls: Vec<_> = tree
            .nodes
            .iter()
            .filter(|(_, node)| {
                let id = node.author_id().unwrap_or_default();
                let typed = match e.name {
                    "Port" => id == "pref-edit-Port",
                    "Custom app ID" => id == "pref-edit-DiscordId",
                    "Lyric format" => id == "pref-edit-LyricFormat",
                    "Lyrics offset" => id == "pref-edit-LyricOffset",
                    "Access token" => id == "pref-token-copy",
                    _ => false,
                };
                typed || id == own || id.strip_prefix(&own).is_some_and(|n| n.starts_with('-'))
            })
            .collect();
        if e.folded(&rt.state) {
            assert!(controls.is_empty(), "{} is folded away", e.name);
            continue;
        }
        assert!(!controls.is_empty(), "{} has no control", e.name);
        assert!(
            controls.iter().all(|(_, node)| node.is_disabled()
                && node
                    .description()
                    .is_some_and(|said| said.starts_with(&needs))),
            "{} does not say {needs}",
            e.name
        );
        // Somebody who is sent there can go on, and nothing is done.
        let was = rt.state.settings.clone();
        rt.update(|s, _| search(s, e.label(s)));
        settle(&mut rt);
        landed(&rt, tab, e);
        assert_eq!(rt.presented_focus_key(), Some(row(e.name).as_str()));
        if rt.find(&own).is_some() {
            rt.click(&own);
        }
        let here = rt.presented_focus_key().map(str::to_owned);
        press(&mut rt, Key::Enter);
        assert_eq!(rt.state.settings, was, "{}", e.name);
        press(&mut rt, Key::Tab);
        assert!(rt.presented_focus_key().is_some());
        assert_ne!(rt.presented_focus_key(), here.as_deref(), "{}", e.name);
        let link = format!("pref-needs-{}", e.name);
        if rt.find(&link).is_some() {
            rt.click(&link);
            settle(&mut rt);
            assert_eq!(rt.state.preferences.landed, Some(first));
        }
    }

    // The language of a translation comes before the lines are sent anywhere.
    open(&mut rt, Tab::Lyrics);
    rt.update(|_, tx| tx.scroll_key_to("pref-Translation language", 300.));
    settle(&mut rt);
    rt.click("pref-Translation language");
    settle(&mut rt);
    rt.click("pref-Translation language-1");
    settle(&mut rt);
    assert_eq!(rt.state.settings.lyrics_translation_target, "en");
    assert!(!rt.state.settings.lyrics_translation);
    rt.state.settings.lyrics = false;
    let (_, language) = table::find("Translation language").unwrap();
    assert_eq!(language.blocker(&rt.state), Some("Show lyrics"));

    // Read what would be sent before deciding to enable the prerequisite.
    look_for(&mut rt, "romanize");
    let link = "pref-needs-Romanize";
    let before = rt.state.settings.clone();
    let (_, romanize) = table::find("Romanize").unwrap();
    assert!(
        rt.elements()
            .iter()
            .any(|el| el.text.as_deref() == Some(romanize.text))
    );
    let info = "info-Romanize";
    rt.update(|_, tx| tx.focus(info, true));
    settle(&mut rt);
    press(&mut rt, Key::Enter);
    assert_eq!(rt.state.info, Some(romanize.name));
    press(&mut rt, Key::Escape);
    assert_eq!(rt.presented_focus_key(), Some(info));
    let tree = rt.accessibility_tree();
    let (_, node) = tree
        .nodes
        .iter()
        .find(|(_, n)| n.author_id() == Some(link))
        .unwrap();
    assert_eq!(format!("{:?}", node.role()), "Link");
    rt.update(|_, tx| tx.focus(link, true));
    settle(&mut rt);
    assert_eq!(rt.presented_focus_key(), Some(link));
    press(&mut rt, Key::Enter);
    assert_eq!(rt.presented_focus_key(), Some("pref-Show lyrics"));
    assert_eq!(rt.state.settings, before);
}

#[test]
fn accessibility_focus_reveals_reset_and_its_question_above_the_bar() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(open_all);
    open(&mut rt, Tab::Lyrics);
    let reset = "pref-Reset lyrics settings";
    let bar = rt.presented("player-bar").unwrap().0[1];
    let in_view = |rt: &Runtime<State>, key| {
        let [_, y, _, h] = rt.presented(key).unwrap().0;
        y >= 48. && y + h <= bar
    };
    assert!(!in_view(&rt, reset));
    assert!(rt.accessibility_action(reset, rune::a11y::Action::Focus, None));
    settle(&mut rt);
    assert_eq!(rt.presented_focus_key(), Some(reset));
    let shown = in_view(&rt, reset);
    press(&mut rt, Key::Enter);
    assert_eq!(rt.presented_focus_key(), Some("pref-no"));
    assert_eq!(
        [shown, in_view(&rt, "pref-no"), in_view(&rt, "pref-yes")],
        [true; 3]
    );
}

#[test]
fn a_reset_of_the_lyrics_leaves_what_is_on_and_who_is_asked() {
    let _scope = HeadlessScopeGuard::enter();
    let song = TrackId("song".into());
    let mut kept = Settings {
        lyrics: true,
        lyrics_lrclib: !Settings::default().lyrics_lrclib,
        lyrics_word_timed: !Settings::default().lyrics_word_timed,
        lyrics_translation: true,
        lyrics_translation_target: "de".into(),
        lyrics_effects: !Settings::default().lyrics_effects,
        mini_lyrics: !Settings::default().mini_lyrics,
        ..Settings::default()
    };
    kept.desktop_lyrics.on = true;
    kept.desktop_lyrics.hinted = true;
    kept.reduce_motion = ReduceMotion::On;
    let mut rt = window(|s| {
        s.settings = kept.clone();
        s.settings.lyrics_size = LyricsSize::Large;
        let strip = &mut s.settings.desktop_lyrics;
        strip.size = StripSize::Large;
        strip.locked = true;
        strip.place = Some(StripPlace {
            x: 900,
            bottom: 400,
            screen: [0, 0, 1920, 1040],
        });
        crate::lyrics::delay(s, &song, 500);
    });
    open(&mut rt, Tab::Lyrics);
    rt.update(|_, tx| tx.scroll_key_to("pref-Reset lyrics settings", 200.));
    settle(&mut rt);
    rt.click("pref-Reset lyrics settings");
    assert!(crate::lyrics::chosen(&rt.state, &song), "not asked first");
    rt.click("pref-yes");
    assert_eq!(rt.state.settings, kept);
    assert!(!crate::lyrics::chosen(&rt.state, &song));
}

#[test]
fn a_section_keeps_its_place_through_others_and_a_search() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(|_| {});
    rt.update(|_, tx| tx.scroll_to_instant(LIST, 0., 240.));
    settle(&mut rt);
    assert_eq!(offset(&rt, LIST), 240.);
    open(&mut rt, Tab::Sound);
    assert_eq!(offset(&rt, LIST), 0., "a section opens at its top");
    open(&mut rt, Tab::Playback);
    assert_eq!(offset(&rt, LIST), 240., "another section");

    rt.click("preferences-search");
    press(&mut rt, Key::Text("play".into()));
    assert_eq!(offset(&rt, FILTERED), 0.);
    rt.update(|_, tx| tx.scroll_to_instant(FILTERED, 0., 150.));
    settle(&mut rt);
    press(&mut rt, Key::Text("b".into()));
    assert_eq!(offset(&rt, FILTERED), 0., "other results");
    press(&mut rt, Key::Escape);
    assert_eq!(offset(&rt, LIST), 240., "a search");
    let back = format!("preferences-tab-{}", Tab::Playback as usize);
    assert_eq!(rt.presented_focus_key(), Some(back.as_str()));

    // An open editor must not pull the results or its own section back to it.
    safety::to_row(&mut rt, Open::Token.of());
    rt.click("pref-Scrobble to ListenBrainz");
    settle(&mut rt);
    assert_eq!(rt.state.preferences.open, Some(Open::Token));
    for place in [0., 200.] {
        rt.update(|_, tx| tx.scroll_to_instant(LIST, 0., place));
        settle(&mut rt);
        rt.click("preferences-search");
        press(&mut rt, Key::Text("on".into()));
        assert_eq!(offset(&rt, FILTERED), 0.);
        press(&mut rt, Key::Escape);
        assert_eq!(offset(&rt, LIST), f64::from(place));
        open(&mut rt, Tab::Sound);
        open(&mut rt, Tab::Scrobbling);
        assert_eq!(offset(&rt, LIST), f64::from(place));
        assert_eq!(rt.state.preferences.open, Some(Open::Token));
    }
    rt.update(|s, _| s.navigate(crate::Page::Home));
    settle(&mut rt);
    rt.update(|s, _| s.back());
    settle(&mut rt);
    assert_eq!(rt.state.preferences.open, None);
    assert_eq!(offset(&rt, LIST), 200.);
}

#[test]
fn the_keyboard_goes_through_sections_then_rows_and_answers_choose_with_the_arrows() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = sized(1440., |s| s.settings.loudness = Loudness::Off);
    let (_actions, _events) = headphones::scripted_output(&mut rt.state);
    let first = format!("preferences-tab-{}", Tab::Playback as usize);
    rt.update(|_, tx| tx.focus(first, true));
    settle(&mut rt);
    press(&mut rt, Key::Down);
    assert_eq!(rt.state.preferences.tab, Tab::Sound);
    let chosen = format!("preferences-tab-{}", Tab::Sound as usize);
    assert_eq!(rt.presented_focus_key(), Some(chosen.as_str()));
    rt.update(|s, _| s.event(headphones::local(None)));
    settle(&mut rt);
    // Into the form and back out, then on: one stop for the three answers.
    press(&mut rt, Key::Right);
    assert_eq!(rt.presented_focus_key(), Some("pref-Sound path"));
    press(&mut rt, Key::Escape);
    assert_eq!(rt.presented_focus_key(), Some(chosen.as_str()));
    press(&mut rt, Key::Right);
    for stop in [
        "info-Output device",
        "pref-devices-refresh",
        "pref-Output device",
        "info-Tuned for your headphones",
        "pref-Tuned for your headphones",
        "info-Equalizer",
        "pref-Equalizer-0",
    ] {
        press(&mut rt, Key::Tab);
        assert_eq!(rt.presented_focus_key(), Some(stop));
    }
    let back = KeyEvent {
        key: Key::Tab,
        mods: Mods::SHIFT,
    };
    press(&mut rt, back.clone());
    assert_eq!(rt.presented_focus_key(), Some("info-Equalizer"));
    // The five faders now lie between the preset and the volume group.
    for stop in [
        "pref-Equalizer-0",
        "pref-60 Hz",
        "pref-250 Hz",
        "pref-1 kHz",
        "pref-4 kHz",
        "pref-12 kHz",
        "pref-Match song volumes",
        "pref-Even out loudness-0",
    ] {
        press(&mut rt, Key::Tab);
        assert_eq!(rt.presented_focus_key(), Some(stop));
    }
    for (key, at, value) in [
        (Key::Right, 1, Loudness::Light),
        (Key::Right, 2, Loudness::Strong),
        (Key::Right, 0, Loudness::Off),
        (Key::End, 2, Loudness::Strong),
    ] {
        press(&mut rt, key);
        let key = format!("pref-Even out loudness-{at}");
        assert_eq!(rt.presented_focus_key(), Some(key.as_str()));
        assert_eq!(rt.state.settings.loudness, value);
    }
    press(&mut rt, Key::Tab);
    assert_eq!(rt.presented_focus_key(), Some("pref-Mono"));
    press(&mut rt, back);
    assert_eq!(rt.presented_focus_key(), Some("pref-Even out loudness-2"));
}

#[test]
fn a_typed_value_waits_for_save_and_a_list_gives_the_focus_back() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(|s| s.settings.discord_options.time = DiscordTime::Bar);
    open(&mut rt, Tab::Discord);
    let id = "12345678901234567";
    rt.update(|_, tx| tx.focus("pref-edit-DiscordId", true));
    settle(&mut rt);
    press(&mut rt, Key::Text("12".into()));
    press(&mut rt, Key::Enter);
    assert!(
        rt.state
            .preferences
            .drafts
            .wrong(editor::Field::DiscordId)
            .is_some()
    );
    press(&mut rt, Key::Text(id[2..].into()));
    assert!(rt.state.settings.discord_options.custom_app_id.is_empty());
    rt.click("pref-save-DiscordId");
    settle(&mut rt);
    assert_eq!(rt.state.settings.discord_options.custom_app_id, id);

    let list = form::LIST;
    rt.update(|_, tx| tx.scroll_key_to("pref-Time", 300.));
    settle(&mut rt);
    rt.click("pref-Time");
    settle(&mut rt);
    assert!(rt.find(list).is_some());
    press(&mut rt, Key::Escape);
    assert!(rt.find(list).is_none());
    assert_eq!(rt.presented_focus_key(), Some("pref-Time"));
    assert_eq!(rt.state.settings.discord_options.time, DiscordTime::Bar);
    press(&mut rt, Key::Enter);
    rt.click("pref-Time-1");
    settle(&mut rt);
    assert_eq!(rt.state.settings.discord_options.time, DiscordTime::Elapsed);
}

/// Files of today's player, from before the high contrast themes became a switch
/// and the theme's accent a dot. Opening Settings changes nothing in them.
#[test]
fn saved_looks_show_as_before_and_stay_as_they_are() {
    let _scope = HeadlessScopeGuard::enter();
    own_themes(&[("Harbour", "extends = 'nord'")]);
    for (file, on, off) in [
        ("", "Theme-0 Accent-0", "High contrast"),
        (
            "colour_theme = 'high-contrast-dark'\ntheme = 'dark'",
            "High contrast",
            "Theme-0",
        ),
        (
            "colour_theme = 'high-contrast-light'\ntheme = 'light'",
            "High contrast",
            "Theme-0",
        ),
        (
            "colour_theme = 'nord'\naccent = 'teal'",
            "Theme-4 Accent-theme",
            "Accent-4 High contrast",
        ),
        (
            "colour_theme = 'nord'\naccent = 'teal'\ntheme_accent = false",
            "Theme-4 Accent-4",
            "Accent-theme",
        ),
        (
            "colour_theme = 'custom'\ncustom_theme = 'Harbour'\naccent = 'red'",
            "Theme-7 Accent-theme",
            "Accent-1 Theme-0",
        ),
        (
            "colour_theme = 'custom'\ncustom_theme = 'Gone'\naccent = 'red'",
            "Theme-0 Accent-1",
            "Theme-7",
        ),
        (
            "theme_accent = false\naccent = 'red'",
            "Theme-0 Accent-1",
            "",
        ),
    ] {
        let saved: Settings = toml::from_str(file).unwrap();
        let mut rt = window(|s| {
            s.settings = saved.clone();
            s.update_theme();
        });
        open(&mut rt, Tab::Look);
        let tree = rt.accessibility_tree();
        for (names, state) in [(on, true), (off, false)] {
            let names = names.replace("High contrast", "High_contrast");
            for name in names.split(' ').filter(|name| !name.is_empty()) {
                let key = format!("pref-{}", name.replace('_', " "));
                let node = tree
                    .nodes
                    .iter()
                    .find(|(_, node)| node.author_id() == Some(key.as_str()));
                let toggled = node.unwrap_or_else(|| panic!("{key}: {file}")).1.toggled();
                let on = format!("{toggled:?}") == "Some(True)";
                assert_eq!(on, state, "{key}: {file}");
            }
        }
        assert_eq!(rt.state.settings, saved, "{file}");
    }
}

#[test]
fn discord_previews_the_sent_album_and_only_the_member_follows_the_status_choice() {
    use featherplay_store::DiscordStatusText::{App, Artist, Title};
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = sized(1100., |s| {
        s.preferences.tab = Tab::Discord;
        // A sample line is available without sending a status.
        s.settings.discord = false;
        s.settings.discord_options.live_lyrics = true;
    });
    let song = featherplay_controller::controller::now_playing(
        rt.state.current().unwrap(),
        true,
        std::time::Duration::ZERO,
    );
    let album = song.album.as_deref().expect("fixture album");
    for (choice, lyric) in [(Title, false), (Artist, false), (App, false), (App, true)] {
        rt.update(|s, _| {
            let o = &mut s.settings.discord_options;
            o.status_text = choice;
            o.lyric_status = lyric;
            o.play_button = !lyric;
        });
        settle(&mut rt);
        let all = rt.elements();
        let text = |key| {
            all.iter()
                .find(|e| e.key.as_deref() == Some(key))
                .and_then(|e| e.text.as_deref())
                .unwrap_or_default()
        };
        assert_eq!(text("discord-heading"), tr!("Listening to featherplay"));
        assert_eq!(text("discord-album"), "", "no album beside a lyric");
        let member = text("discord-member-status");
        if lyric {
            assert!(member.starts_with("Listening to ") && member != text("discord-heading"));
        } else {
            let name = match choice {
                Artist => song.artist.clone(),
                Title => format!("{} · {}", song.title, song.artist),
                App => "featherplay".into(),
            };
            assert_eq!(member, tr!("Listening to {}", name));
        }
        assert_eq!(
            all.iter().any(
                |e| e.text.as_deref() == Some("Discord shows Play song to others, not to you.")
            ),
            !lyric
        );
    }
    rt.update(|s, _| s.settings.discord_options.live_lyrics = false);
    settle(&mut rt);
    let shown = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("discord-album"));
    assert_eq!(
        shown.and_then(|e| e.text.map(|t| t.to_string())).as_deref(),
        Some(album)
    );
}

#[test]
fn a_long_member_status_stays_inside_the_discord_card() {
    let _scope = HeadlessScopeGuard::enter();
    for width in [2560., 1100., 480.] {
        let rt = sized(width, |s| {
            s.preferences.tab = Tab::Discord;
            s.settings.discord_options.status_text = featherplay_store::DiscordStatusText::Title;
            let song = s.player.as_mut().unwrap().current.as_mut().unwrap();
            song.title = "An afternoon on the road ".repeat(6);
        });
        let [left, _, wide, _] = rt.presented("pref-discord-preview").unwrap().0;
        let [x, _, w, _] = rt.presented("discord-member-status").unwrap().0;
        assert!(
            w > 0. && x >= left && x + w <= left + wide,
            "{width}: {} past {}",
            x + w,
            left + wide
        );
        let line = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("discord-member-status"))
            .unwrap();
        assert!(
            line.text_cut && line.help.is_some(),
            "no hover text at {width}"
        );
        assert_eq!(line.help, line.text);
    }
}

#[test]
fn reading_a_setting_keeps_the_page_and_gives_focus_back() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = sized(1100., open_all);
    let mut seen = Vec::new();
    for (tab, e) in table::all() {
        if e.more.is_empty() || !e.available(&rt.state) {
            continue;
        }
        let key = format!("info-{}", e.name);
        rt.update(|s, _| page::go(s, tab));
        settle(&mut rt);
        rt.update(|_, tx| {
            tx.scroll_key_to(&key, 300.);
            tx.focus(&key, true);
        });
        settle(&mut rt);
        let before = rt.presented(&row(e.name)).unwrap().0;
        let button = rt.presented(&key).unwrap().0;
        assert_eq!(&button[2..], &[28., 28.], "{key}");
        let tree = rt.accessibility_tree();
        assert!(
            tree.nodes
                .iter()
                .any(|(_, n)| { n.author_id() == Some(&key) && n.is_expanded() == Some(false) }),
            "{key}"
        );
        press(&mut rt, Key::Enter);
        assert_eq!(rt.presented_focus_key(), Some("info-text"), "{key}");
        let [x, y, w, h] = rt.presented(&format!("info-block-{}", e.name)).unwrap().0;
        let [left, top, wide, high] = rt.presented("info-card").unwrap().0;
        if let Some(line) = rt
            .elements()
            .iter()
            .find(|el| el.path.contains(&row(e.name)) && el.key.as_deref() == Some("pref-said"))
        {
            assert!(
                y + h >= line.rect[1] + line.rect[3] - 1.,
                "{key} cut its description"
            );
        }
        assert!(
            (left - x).abs() <= 1. && wide <= 344. && wide <= w + 2.,
            "{key}: {left} vs {x}, {wide} vs {w}"
        );
        assert!(
            (top - y - h - 8.).abs() <= 1. || (top + high + 8. - y).abs() <= 1.,
            "{key}"
        );
        assert_eq!(before, rt.presented(&row(e.name)).unwrap().0, "{key}");
        assert_eq!(button, rt.presented(&key).unwrap().0, "{key}");
        assert!(
            rt.accessibility_tree().nodes.iter().any(|(_, n)| {
                n.author_id() == Some("info-text")
                    && n.label() == Some(e.more.replace("**", "").as_str())
            }),
            "{key}"
        );
        press(&mut rt, Key::Escape);
        assert_eq!(rt.presented_focus_key(), Some(key.as_str()), "{key}");
        seen.push(e.name);
    }
    for required in [
        "Discord status",
        "Live lyrics",
        "Equalizer",
        "Look up synced lyrics on LRCLIB",
        "Lyrics timed by the word",
        "Romanize",
        "Logs and bug reports",
        "Autoplay similar songs when a list ends",
        "API server",
        "Access token",
    ] {
        assert!(seen.contains(&required), "{required}");
    }
    #[cfg(windows)]
    assert!(seen.contains(&"Frosted glass"));
    let (_, translation) = table::find("Translate").unwrap();
    assert!(translation.more.is_empty() && translation.text.contains("Google Translate"));
}

#[test]
fn an_explanation_closes_on_an_outside_press_or_when_its_result_goes() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = sized(480., open_all);
    look_for(&mut rt, "Romanize");
    let key = "info-Romanize";
    rt.click(key);
    settle(&mut rt);
    assert!(rt.find("info-card").is_some());
    rt.pointer_down(18., 140.);
    rt.pointer_up(18., 140.);
    settle(&mut rt);
    assert_eq!(rt.presented_focus_key(), Some(key));
    // Space belongs to the player until the keyboard outline is on the button.
    rt.update(|_, tx| tx.focus(key, true));
    settle(&mut rt);
    press(&mut rt, Key::Text(" ".into()));
    assert!(rt.find("info-card").is_some());
    press(&mut rt, Key::Tab);
    assert_eq!(rt.presented_focus_key(), Some(key));
    rt.click(key);
    settle(&mut rt);
    assert!(rt.find("info-card").is_some());
    look_for(&mut rt, "Autoplay");
    assert!(rt.find("info-card").is_none());
    assert_eq!(rt.presented_focus_key(), Some("preferences-search"));
    look_for(&mut rt, "Romanize");
    assert!(rt.find("info-card").is_none());
}

/// The theme files as the folder would hold them.
fn own_themes(files: &[(&str, &str)]) {
    let home = std::path::PathBuf::from(std::env::var_os("FEATHERPLAY_HOME").unwrap());
    assert!(home.is_absolute());
    std::fs::create_dir_all(&home).unwrap();
    let dir = tempfile::TempDir::new_in(home).unwrap();
    for (stem, text) in files {
        std::fs::write(dir.path().join(format!("{stem}.toml")), text).unwrap();
    }
    crate::ui::use_themes(crate::ui::read_themes(dir.path(), false).unwrap());
}

#[test]
fn own_themes_go_by_their_names_and_say_what_is_wrong_with_their_files() {
    let _scope = HeadlessScopeGuard::enter();
    own_themes(&[
        (
            "a",
            "name = 'Night harbour'\nextends = 'nord'\ntext2 = '#555555'",
        ),
        ("b", "extends = 'nord'\nmenu = 'oops'"),
        (
            "c",
            "extends = 'nord'\nmenu = '#101820'\ntoast = '#203040'\nfield = '#0A0F14'\nsidebar = '#0D1117'\ncover-empty = '#334455'\ntext3 = '#C0FFEE'",
        ),
    ]);
    let mut rt = window(|_| {});
    open(&mut rt, Tab::Look);
    let shows = |rt: &Runtime<State>, text: &str| {
        let tree = rt.accessibility_tree();
        tree.nodes.iter().any(|(_, node)| {
            [node.label(), node.value()]
                .into_iter()
                .flatten()
                .any(|said| said.contains(text))
        })
    };
    assert!(shows(&rt, "Not used: b.toml."));
    let why = "b.toml: menu: \"oops\" isn't a colour; write \"#RRGGBB\".";
    assert!(!shows(&rt, why));
    rt.click("info-Theme");
    settle(&mut rt);
    assert!(shows(&rt, why));
    press(&mut rt, Key::Escape);

    // Two of the three have a tile.
    assert!(rt.find("pref-Theme-9").is_none());
    rt.click_by_role("radio", "Night harbour");
    settle(&mut rt);
    let p = &rt.state.settings;
    assert_eq!(p.colour_theme, ColourTheme::Custom);
    assert_eq!(p.custom_theme.as_deref(), Some("a"));
    assert!(shows(&rt, "Night harbour is a dark theme."));

    own_themes(&[(
        "a",
        "name = 'Night harbour'\nextends = 'nord'\ntext2 = '#555555'",
    )]);
    rt.update(|s, _| s.update_theme());
    settle(&mut rt);
    assert!(shows(&rt, "a.toml is hard to read in places."));
    let [_, y, _, h] = rt.presented("pref-theme-note").unwrap().0;
    let [_, top, _, size] = rt.presented("info-Theme").unwrap().0;
    assert!((y..=y + h).contains(&(top + size * 0.5)));
    rt.click("info-Theme");
    settle(&mut rt);
    assert!(shows(&rt, "text2 on ground: "));
    press(&mut rt, Key::Escape);

    own_themes(&[
        ("a", "extends = 'nord'\nmenu = 'oops'"),
        ("b", "extends = 'nord'\nmenu = 'oops'"),
    ]);
    rt.update(|s, _| s.update_theme());
    settle(&mut rt);
    assert!(shows(&rt, "a.toml can't be used, so the Default shows."));
    rt.click("info-Theme");
    settle(&mut rt);
    assert!(shows(&rt, why));
    press(&mut rt, Key::Escape);
    #[cfg(windows)]
    assert!(shows(
        &rt,
        "Using Solid until you fix the theme file or choose Default."
    ));

    own_themes(&[("c", "name = 'Night harbour'\nextends = 'nord'")]);
    rt.update(|s, _| s.update_theme());
    settle(&mut rt);
    assert!(shows(&rt, "a.toml is gone, so the Default shows."));
    // Chosen or not, the Default one can be picked for good.
    rt.click("pref-Theme-0");
    settle(&mut rt);
    assert_eq!(rt.state.settings.colour_theme, ColourTheme::Default);
}

#[test]
fn long_theme_diagnostics_scroll_without_moving_settings() {
    let _scope = HeadlessScopeGuard::enter();
    let files: Vec<_> = (0..24).map(|i| format!("rejected-theme-{i:02}")).collect();
    own_themes(
        &files
            .iter()
            .map(|name| (name.as_str(), "menu = 'oops'"))
            .collect::<Vec<_>>(),
    );
    let mut rt = sized(480., |s| s.preferences.tab = Tab::Look);
    rt.click("info-Theme");
    settle(&mut rt);
    let [x, y, w, h] = rt.presented("info-text").unwrap().0;
    assert!(y > 0. && y + h < 800.);
    let before = offset(&rt, LIST);
    press(&mut rt, Key::PageDown);
    let next = offset(&rt, "info-text");
    assert!(next > 0.);
    rt.wheel(x + w * 0.5, y + h * 0.5, -800.);
    settle(&mut rt);
    assert!(offset(&rt, "info-text") > next);
    assert_eq!(offset(&rt, LIST), before);
    let tree = rt.accessibility_tree();
    let text = tree
        .nodes
        .iter()
        .find(|(_, n)| n.author_id() == Some("info-text"))
        .unwrap()
        .1
        .label()
        .unwrap();
    assert!(files.iter().all(|file| text.contains(file)));
    rt.wheel(15., 200., -100.);
    settle(&mut rt);
    assert!(rt.find("info-card").is_none());
}

#[test]
fn where_no_keys_are_heard_quick_search_gives_the_command_to_copy() {
    let _scope = HeadlessScopeGuard::enter();
    let mut rt = window(|s| s.preferences.wayland = Some(true));
    // The strip of lyrics says why it is not there, and has nothing to set.
    look_for(&mut rt, "desktop lyrics");
    assert!(rt.find(&row("Lock desktop lyrics")).is_none());
    assert!(rt.find(&row("Desktop lyrics size")).is_none());
    rt.click("info-Desktop lyrics");
    settle(&mut rt);
    assert!(format!("{:?}", rt.accessibility_tree()).contains("In an X11 session it works."));
    assert!(!rt.state.settings.desktop_lyrics.on);
    press(&mut rt, Key::Escape);
    rt.update(|s, _| search(s, s.tr("Desktop lyrics")));
    settle(&mut rt);
    assert_eq!(rt.presented_focus_key(), Some("info-Desktop lyrics"));
    press(&mut rt, Key::Enter);
    assert!(format!("{:?}", rt.accessibility_tree()).contains("In an X11 session it works."));
    assert!(!rt.state.settings.desktop_lyrics.on);
    press(&mut rt, Key::Escape);
    let name = "Quick search from anywhere";
    rt.update(|s, _| search(s, s.tr(name)));
    settle(&mut rt);
    let key = format!("info-{name}");
    assert_eq!(rt.presented_focus_key(), Some(key.as_str()));
    assert!(rt.find(&row("Global hotkeys")).is_none());
    assert!(rt.find("pref-command").is_none());
    press(&mut rt, Key::Enter);
    assert!(rt.find("pref-command").is_some());
    assert!(!rt.state.settings.quick_search);
    press(&mut rt, Key::Tab);
    assert_eq!(rt.presented_focus_key(), Some("pref-command-copy"));
    press(&mut rt, Key::Enter);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while rt.state.said().as_deref() != Some(tr!("Command copied")) {
        assert!(std::time::Instant::now() < until, "nothing was copied");
        std::thread::yield_now();
        rt.frame(0.01);
    }
    press(&mut rt, Key::Tab);
    assert_eq!(rt.presented_focus_key(), Some(key.as_str()));
}

/// A long list begins at the entry that is chosen, wherever it opens and by whichever way. That
/// one has the focus, also once more devices are found, until somebody goes elsewhere.
#[cfg(feature = "probe")]
#[test]
fn a_list_opens_with_its_chosen_entry_in_view() {
    const TICK: f64 = 1. / 60.;
    let _scope = HeadlessScopeGuard::enter();
    let plug = |s: &mut State, count: usize| {
        // With more than these the chosen one is not connected, and comes last.
        let numbers = (1..=count).filter(|n| count < 20 || *n != 16);
        let names: Vec<_> = numbers.map(|n| format!("Studio {n:02}")).collect();
        let names: Vec<_> = names.iter().map(String::as_str).collect();
        super::plugged(s, &names);
    };
    let [settings, bar] = [
        ("settings/sound", 1400., "preferences-options-rows"),
        ("still-queue", 560., "bar-popup-content"),
    ];
    for ((page, high, list), known) in [(bar, 0), (settings, 0), (settings, 16), (bar, 16)] {
        let what = format!("{page}, {known} known");
        let mut s = crate::probe::start(page, true).unwrap();
        s.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
        s.settings.find_speakers = false;
        plug(&mut s, known);
        s.settings.output_device = Some("Studio 16".into());
        let mut rt = crate::browse::tests::window(s, (1100., high));
        crate::probe::ceilings::settle(&mut rt);
        if page == bar.0 {
            // From the menu of a song, by the keys.
            rt.update(|s, tx| {
                let song = s.player.as_ref().unwrap().upcoming[1].clone();
                crate::menus::open(s, song, s.source());
                let at = rune::PointerPress { x: 200., y: 60. };
                crate::menus::anchor_at(s, tx, at);
            });
            rt.frame(0.);
            let press = |rt: &mut Runtime<State>, key: Key| {
                rt.key(key.clone().into());
                rt.key_up(key.into());
                rt.frame(TICK);
            };
            for _ in 0..12 {
                if rt.presented_focus_key() == Some("song-speakers") {
                    break;
                }
                press(&mut rt, Key::Up);
            }
            assert_eq!(rt.presented_focus_key(), Some("song-speakers"), "{what}");
            press(&mut rt, Key::Enter);
            assert!(rt.find(list).is_some(), "{what}");
        } else {
            let (x, y) = rt.find("pref-Output device").unwrap();
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
        }
        rt.frame(0.);
        let row = |rt: &Runtime<State>| {
            let all = rt.elements().into_iter();
            let mut row = all.filter(|e| {
                let name = e.accessible_name.as_deref().unwrap_or_default();
                e.role != "button" && name.starts_with("Studio 16") && !e.inert
            });
            let row = row.next().unwrap_or_else(|| panic!("{what}: no row"));
            (row.key.unwrap(), row.rect[1], row.rect[1] + row.rect[3])
        };
        let steps = |rt: &mut Runtime<State>, chosen: bool| {
            for frame in 0..40 {
                rt.frame(TICK);
                let ([_, top, _, h], _) = rt.presented(list).unwrap();
                let (key, y, end) = row(rt);
                if chosen {
                    assert!(
                        y >= top && end <= top + h + 0.5,
                        "{what}, frame {frame}: {y} to {end} in {top} to {}",
                        top + h
                    );
                    assert_eq!(rt.presented_focus_key(), Some(&*key), "{what}, {frame}");
                }
            }
        };
        if known == 0 {
            (0..3).for_each(|_| _ = rt.frame(TICK));
            rt.update(move |s, _| plug(s, 16));
            rt.frame(0.);
        }
        steps(&mut rt, true);
        // As many as before, and the chosen one in another place.
        for first in [14, 1] {
            rt.update(move |s, _| {
                let names: Vec<_> = (first..first + 16)
                    .map(|n| format!("Studio {n:02}"))
                    .collect();
                super::plugged(s, &names.iter().map(String::as_str).collect::<Vec<_>>());
            });
            rt.frame(0.);
            steps(&mut rt, true);
        }
        // Whoever looks elsewhere stays there, whatever is found.
        let (x, y) = rt.find(list).unwrap();
        rt.wheel(x, y, 200.);
        steps(&mut rt, false);
        let at = |rt: &Runtime<State>| rt.scroll_offset_f64(list).unwrap().1;
        let was = at(&rt);
        rt.update(move |s, _| plug(s, 24));
        steps(&mut rt, false);
        assert_eq!(at(&rt), was, "{what}");
        let (_, y, end) = row(&rt);
        let [_, top, _, h] = rt.presented(list).unwrap().0;
        assert!(y < top || end > top + h, "{what}");
        rt.key(Key::Enter.into());
        rt.key_up(Key::Enter.into());
        rt.frame(TICK);
        steps(&mut rt, true);
        let chosen = rt.state.settings.output_device.as_deref();
        assert_eq!(chosen, Some("Studio 16"), "{what}");
    }
}
