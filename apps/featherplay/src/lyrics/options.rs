use featherplay_controller::{catalog::Source, controller::Change, task};
use featherplay_core::tr;
use featherplay_lyrics::lrclib::Record;
use featherplay_store::{LyricsPick, LyricsSize};
use rune::{El, Key, KeyEvent, TextEdit, TextStyle, Tx, col, row, text_input};

use super::{Job, change, lookup, online, pick};
use crate::{
    State,
    ui::{
        Icon, body, hit, icon_button, muted,
        parts::{Say, button, pop::Aimed as _, words},
        scroll, section, times,
        tokens::Type,
    },
};

mod demo;

pub(super) fn size_key(s: &mut State, event: &KeyEvent, tx: &Tx) -> bool {
    let m = event.mods;
    if m.shift || m.alt || !(m.cmd || m.ctrl) || (m.logo && !cfg!(target_os = "macos")) {
        return false;
    }
    let sign = match &event.key {
        Key::Command(sign) => Some(*sign),
        Key::Text(k) => k.chars().next().filter(|_| k.len() == 1),
        _ => None,
    };
    let by = match sign {
        Some('=' | '+') => 1,
        Some('-') => -1,
        // Back to the size it comes with.
        Some('0') => 0,
        _ => return false,
    };
    if tx.key_repeat()
        || s.lyrics
            .sheet
            .as_ref()
            .is_none_or(|sheet| sheet.plain.is_empty() && s.lyrics.lines().is_empty())
    {
        return true;
    }
    let size = match (s.settings.lyrics_size, by) {
        (LyricsSize::Medium, 1) => LyricsSize::Large,
        (LyricsSize::Medium, -1) => LyricsSize::Small,
        (LyricsSize::Small, 1) | (LyricsSize::Large, -1) | (_, 0) => LyricsSize::Medium,
        _ => return true,
    };
    if size != s.settings.lyrics_size {
        change(s, Change::LyricsSize(size));
    }
    true
}

#[derive(Default)]
pub(super) struct Picker {
    pub open: bool,
    side: bool,
    query: TextEdit,
    revision: u64,
    job: Option<Job>,
    failed: bool,
    answer: Option<Box<Matches>>,
}

struct Matches {
    query: String,
    rows: Vec<(Record, bool, String)>,
}

impl Picker {
    fn matches(&self) -> &[(Record, bool, String)] {
        self.answer.as_ref().map_or(&[], |a| a.rows.as_slice())
    }

    #[cfg(all(test, feature = "probe"))]
    pub fn turned(&mut self) {
        self.revision += 1;
        if let Some(answer) = &mut self.answer
            && !answer.rows.is_empty()
        {
            answer.rows.rotate_left(1);
        }
    }

    pub fn visible(&self, s: &State) -> bool {
        self.open
            && if self.side {
                crate::queue::side_lyrics(s)
            } else {
                s.page.is_stage()
            }
    }

    /// A search opened from the queue belongs to that tab even after a resize.
    pub fn in_side(&self) -> bool {
        self.open && self.side
    }

    /// The queue sheet above the player can be too short to show a match.
    pub(super) fn inline(&self, s: &State) -> bool {
        self.in_side() && !s.queue_sheet_open()
    }

    pub fn close(&mut self) {
        if self.open {
            *self = Self {
                revision: self.revision.wrapping_add(1),
                ..Self::default()
            };
        }
    }
}

pub(crate) fn open(s: &mut State, tx: &mut Tx) {
    let Some(track) = s.current() else { return };
    let title = track.display_title();
    let artist = track.artists.first().map_or("", |a| a.name.as_str());
    s.lyrics.picker.query = TextEdit::new(format!("{title} {artist}").trim().to_owned());
    s.lyrics.picker.side = !s.page.is_stage();
    s.lyrics.picker.open = true;
    tx.focus("lyrics-query", true);
    search(s);
}

pub(super) fn dismiss(s: &mut State, tx: &mut Tx) {
    s.lyrics.picker.close();
    let stage = s.page.is_stage();
    let from = if stage {
        super::menu::TRIGGER
    } else {
        "lyrics-choose"
    };
    tx.focus(from, true);
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn asking_again_keeps_the_lyrics_matches_only_for_the_same_query() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-lyrics", true).unwrap();
    s.settings.lyrics_lrclib = true;
    let mut rt = crate::probe::mount(s, (1100., 800.));
    rt.update(open);
    crate::browse::tests::wait_for(&mut rt, "matches", |rt| rt.find("lyrics-match-0").is_some());
    rt.update(|s, _| {
        search(s);
        assert!(!s.lyrics.picker.matches().is_empty());
        s.lyrics.picker.query = TextEdit::new("other");
        search(s);
        assert!(s.lyrics.picker.matches().is_empty());
    });
}

fn search(s: &mut State) {
    let source = s.source();
    if !s.settings.lyrics_lrclib || !(online(&source) || matches!(&*source, Source::Fixtures(_))) {
        return;
    }
    let Some(track) = s.current().cloned() else {
        return;
    };
    let post = s.post();
    let picker = &mut s.lyrics.picker;
    let query = picker.query.text.trim().to_owned();
    if query.is_empty() || !picker.open {
        return;
    }
    picker.revision = picker.revision.wrapping_add(1);
    let revision = picker.revision;
    picker.failed = false;
    picker.answer.take_if(|a| a.query != query);
    picker.job = Some(Job(task::boxed_on(&s.transport.runtime, async move {
        let records = if let Source::Fixtures(f) = &*source {
            let f = f.clone();
            task::blocking(move || demo::records(&f, &track)).await.ok()
        } else {
            match lookup::LIBRARY.as_ref() {
                Some(client) => client.search_text(&query).await.ok(),
                None => None,
            }
        };
        let failed = records.is_none();
        let matches = records
            .unwrap_or_default()
            .into_iter()
            .filter_map(|record| {
                record.id?;
                let (synced, first) = match record.lyrics()? {
                    featherplay_lyrics::Lyrics::Synced(lines) => {
                        let first = lines.into_iter().map(|l| l.text).find(|s| !s.is_empty());
                        (true, first.unwrap_or_default())
                    }
                    featherplay_lyrics::Lyrics::Plain(text) => (
                        false,
                        text.lines().next().unwrap_or_default().trim().to_owned(),
                    ),
                };
                Some((record, synced, first))
            })
            .take(30)
            .collect();
        post.send(move |s: &mut State| {
            let picker = &mut s.lyrics.picker;
            if picker.revision == revision {
                if !failed {
                    // A press on an old row cannot select its replacement.
                    picker.revision = picker.revision.wrapping_add(1);
                    picker.answer = Some(Box::new(Matches {
                        query,
                        rows: matches,
                    }));
                }
                picker.failed = failed;
                picker.job = None;
            }
        });
    })));
}

fn choose(s: &mut State, revision: u64, index: usize) {
    let picker = &s.lyrics.picker;
    if picker.revision != revision {
        return;
    }
    let Some((record, ..)) = picker.matches().get(index) else {
        return;
    };
    let Some(id) = record.id else { return };
    let selected = LyricsPick::Lrclib {
        id,
        plain: record.plain_lyrics.clone(),
        synced: record.synced_lyrics.clone(),
        // The search gives it with the record: without one there is none to ask for.
        lyricsfile: Some(record.lyricsfile.clone().unwrap_or_default()),
    };
    pick(s, Some(selected));
}

pub(super) fn chooser(s: &State) -> El {
    choices(s, false)
}

pub(super) fn choices(s: &State, compact: bool) -> El {
    let t = &s.theme;
    let look = &s.look;
    let p = &s.lyrics.picker;
    let sheet = s.lyrics.sheet.as_deref();
    let description = match s.current().and_then(|track| track.duration) {
        Some(d) => tr!(
            "Matches from LRCLIB. This song is {} long. What you pick is kept for this song.",
            times::length(d)
        ),
        None => s.tr("Matches from LRCLIB. What you pick is kept for this song."),
    };
    // It can lie on a panel in the cover's colour.
    let quiet = |value: &str| words(value, Type::SecondLine, look.ink2).wrap_anywhere();
    let pill = |key, label: &str| button::pill(look, Say::new(key, label), false, None);
    let mut dialog = col()
        .key("lyrics-chooser")
        .grow(1.)
        .min_h(0.)
        .gap(if compact { 8. } else { 10. })
        .padding(if compact { 4. } else { 8. })
        .child(section(t, &s.tr("Choose other lyrics")).color(look.ink))
        .child(quiet(&description));
    dialog = dialog.child(
        row()
            .gap(8.)
            .center_y()
            .child(
                text_input(&p.query, TextStyle::new(14., 400.).lh(21.))
                    .key("lyrics-query")
                    .label(s.tr("Search LRCLIB"))
                    .single_line()
                    .grow(1.)
                    .min_w(0.)
                    .h(36.)
                    .px(10.)
                    .py(7.)
                    .radius(8.)
                    .fill(look.tone)
                    .border(1., look.field_edge)
                    .color(look.ink)
                    .selection_style(look.selection())
                    .focus_ring(2., 2., s.look.ink)
                    .on_edit(|s: &mut State| &mut s.lyrics.picker.query)
                    .on_input_key(|s: &mut State, ev: &KeyEvent, tx: &mut Tx| match ev.key {
                        Key::Enter => {
                            if !tx.key_repeat() {
                                search(s);
                            }
                            true
                        }
                        Key::Escape => super::immersive_key(s, ev, tx),
                        _ => false,
                    }),
            )
            .child(
                icon_button(
                    t,
                    "lyrics-search",
                    &s.tr("Search LRCLIB"),
                    Icon::Search,
                    false,
                )
                .on_press(search),
            ),
    );
    let mut list = scroll("lyrics-matches");
    if p.answer.is_some() || (p.job.is_none() && !p.failed) {
        if let Some(sheet) = sheet.filter(|sheet| sheet.from_song)
            && let Some(track) = s.current()
        {
            let first = sheet
                .lines
                .iter()
                .map(|l| &l.text)
                .chain(&sheet.plain)
                .find(|l| !l.trim().is_empty())
                .map_or("", String::as_str);
            let name = track.display_title();
            let source = s.tr("From YouTube Music");
            list = list.child(
                match_row(s, "lyrics-match-song", &name, &source, first, true).on_press(dismiss),
            );
        } else if p.matches().is_empty() {
            list = list.child(quiet(&s.tr("No matches on LRCLIB. Try other words.")));
        }
        let revision = p.revision;
        for (i, (record, synced, first)) in p.matches().iter().enumerate() {
            let name = record.track_name.as_deref().unwrap_or_default();
            let artist = record.artist_name.as_deref().unwrap_or_default();
            let kind = s.tr(if *synced { "Synced" } else { "Plain" });
            let album = record
                .album_name
                .as_deref()
                .filter(|v| !v.is_empty())
                .map(|v| format!(" · {v}"))
                .unwrap_or_default();
            let length = record
                .duration
                .filter(|d| d.is_finite() && *d > 0.)
                .map(|d| format!("{} · ", times::clock(d.round() as u64)))
                .unwrap_or_default();
            let label = format!("{name} · {artist}{album}");
            let detail = format!("{length}{kind}");
            let in_use = sheet.is_some_and(|sheet| sheet.record == record.id);
            let item = match_row(
                s,
                &format!("lyrics-match-{i}"),
                &label,
                &detail,
                first,
                in_use,
            );
            list = list.child(item.on_aimed_press(
                move |_| revision,
                move |s: &mut State, _| choose(s, revision, i),
            ));
        }
    }
    if p.failed {
        list = list.child(quiet(&s.tr("LRCLIB isn't answering. Try again later.")));
    } else if p.job.is_some() && p.answer.is_none() {
        let line = quiet(&s.tr("Finding lyrics…")).key("lyrics-finding");
        list = list.child(crate::ui::motion::waiting(line));
    }
    let action = |key, full: String, short: &'static str| {
        if compact {
            pill(key, &s.tr(short)).px(8.).help(full.as_str())
        } else {
            pill(key, &full)
        }
    };
    let choice = if sheet.is_some_and(|sheet| sheet.picked) {
        action(
            "lyrics-auto",
            s.tr("Back to the automatic match"),
            "Use the automatic match",
        )
        .on_press(|s: &mut State| pick(s, None))
    } else {
        action(
            "lyrics-none",
            s.tr("None of these: no lyrics for this song"),
            "No lyrics for this song",
        )
        .on_press(|s: &mut State| pick(s, Some(LyricsPick::None)))
    };
    dialog.child(crate::ui::parts::menu::guarded(list)).child(
        row()
            .gap(8.)
            .flex_wrap()
            .child(choice)
            .child(pill("lyrics-close", &s.tr("Close")).on_press(dismiss)),
    )
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn the_lyrics_match_ring_fits_inside_the_clipped_list() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-lyrics", true).unwrap();
    let item = match_row(&s, "match", "Title", "3:13", "First line", false);
    let ring = item.cold.get().unwrap().focus.ring;
    assert!(ring.is_some_and(|r| r.width > 0. && r.width + r.offset <= 0.));
}

fn match_row(s: &State, key: &str, name: &str, detail: &str, first: &str, in_use: bool) -> El {
    let t = &s.theme;
    let look = &s.look;
    // Duration and timing distinguish versions even when their names are cut.
    let label = format!("{name} · {detail}");
    let tail = rune::text::MiddleTruncate::tail(label[name.len()..].chars().count());
    let title = body(t, &label)
        .color(look.ink)
        .truncate_middle_with(tail)
        .help_when_truncated(label.as_str());
    // The first and last matches can sit flush with the clip on three sides.
    let mut item = hit(t, key, &label)
        .focus_ring(2., -2., look.ink)
        .padding(10.)
        .gap(6.)
        .child(
            col()
                .grow(1.)
                .min_w(0.)
                .gap(3.)
                .child(title)
                .child(muted(t, first).color(look.ink2).help_when_truncated(first)),
        );
    if in_use {
        item = item
            .child(Icon::Check.element(18., look.ink))
            .child(muted(t, &s.tr("In use")).color(look.ink2))
            .a11y_selected(true);
    }
    item
}
