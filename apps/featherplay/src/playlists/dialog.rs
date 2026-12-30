//! The playlist tools, destination picker and confirmation forms share one
//! overlay. A destructive action always names the list that was confirmed.
use crate::ui::parts::{
    self, Glyph, Say, dialog as frame_parts, menu,
    pop::{Aimed, Entry, meant},
    slots,
};
use crate::ui::tokens::Type;
use featherplay_controller::controller::PlayingFrom;
use featherplay_controller::link::Link;
use featherplay_controller::playlist_write;
use featherplay_ytm::{ApiError, HomeItem};
use rune::{GrowthSpec, Tx, col};

use super::marks::Holds;
use super::*;
use crate::menus::{choice, frame, request};
use crate::ui::{motion, muted, scroll};

pub(crate) fn panel(s: &State, window: (f32, f32)) -> Option<El> {
    let width = window.0;
    let d = s.playlists.dialog.as_ref()?;
    if !menus::current(s, &d.source) {
        return None;
    }
    Some(match &d.mode {
        Mode::Tools => {
            if let Some(p) = active(s, &d.source) {
                tools(s, width, d, p)
            } else {
                // Before the first page arrives only the link is known.
                let id = browse::playlist_id(s)?;
                let actions =
                    scroll("playlist-actions").child(menus::copy(s, Link::Playlist(id.clone())));
                frame(s, width, &s.tr("Playlist menu"), 144., actions)
            }
        }
        Mode::Add(_) => destinations(s, window, d),
        Mode::Delete(target) => {
            let revision = s.playlists.revision;
            let heading = tr!("Delete “{}”?", target.title);
            let detail =
                s.tr("It's removed from your library on every device. This can't be undone.");
            let keep = s.tr("Keep it");
            let remove = s.tr(if d.refreshing {
                "Checking…"
            } else {
                "Delete"
            });
            let (art, count) = edit_head(s, target);
            let picture = browse::sleeve(s, &target.id, art.as_deref(), 56.);
            let says = [
                frame_parts::head(s, picture, &heading, count.as_deref()),
                parts::words(&detail, Type::Text, s.look.ink2),
            ];
            let answers = frame_parts::answers(
                frame_parts::wide(width) - 2. * frame_parts::PAD,
                [
                    (
                        &keep,
                        frame_parts::answer(s, "playlist-keep", &keep, false)
                            .autofocus()
                            .on_entry(|s, _| _ = menus::close(s)),
                    ),
                    (
                        &remove,
                        frame_parts::danger(s, "playlist-delete-confirm", &remove)
                            .disabled(d.refreshing)
                            .busy(d.refreshing)
                            .on_entry(move |s, tx| {
                                if s.playlists.revision == revision {
                                    delete(s, tx);
                                }
                            }),
                    ),
                ],
            );
            frame_parts::question(s, "actions-panel", &heading, width, says, answers)
        }
        Mode::SaveQueue | Mode::Rename(_) | Mode::Create(_) | Mode::Copy(_) | Mode::Import(_) => {
            return None;
        }
    })
}

/// The cover of a list that is asked about, and how many songs it has.
pub(super) fn edit_head(s: &State, target: &EditTarget) -> (Option<String>, Option<String>) {
    let list = browse::playlist(s).filter(|p| same(&p.summary.id, &target.id));
    let (saved, number) = s.home.playlist_detail(bare_playlist_id(&target.id.0));
    let art = list.and_then(|p| p.summary.thumbnail.as_deref()).or(saved);
    let count = list
        .and_then(|p| p.summary.count)
        .or(number)
        .map(|n| trn!("{n} song" | "{n} songs" % n));
    (art.map(str::to_owned), count)
}

fn tools(s: &State, width: f32, d: &Dialog, p: &Playlist) -> El {
    let selection = s
        .playlists
        .selection
        .visible(&d.source, browse::playlist_order(s));
    let n = selection.len();
    let heading = if n == 0 {
        p.summary.title.clone()
    } else {
        trn!("{n} song" | "{n} songs" % n)
    };
    let mut list = scroll("playlist-actions").gap(3.);
    let item = |key: &str, label: &'static str, action: Bulk| {
        choice(s, key, &s.tr(label)).on_press(move |s: &mut State| bulk(s, action))
    };
    if browse::playlist_order(s).map_or(!p.tracks.is_empty(), |rows| !rows.is_empty()) {
        if !s.following() {
            list = list
                .child(item("playlist-next", "Play next", Bulk::Next))
                .child(item("playlist-queue", "Add to queue", Bulk::Queue));
        }
        list = list.child(item("playlist-add", "Add to playlist", Bulk::Add));
    }
    if n > 0 {
        if s.signed_in
            && p.editable
            && selection
                .iter()
                .all(|&i| p.entries.get(i).is_some_and(Option::is_some))
        {
            if browse::custom_order(s) {
                if selection[0] > 0 {
                    list = list.child(item("playlist-up", /* tr */ "Move up", Bulk::Up));
                }
                if selection[n - 1] + 1 < p.tracks.len() {
                    list = list.child(item("playlist-down", /* tr */ "Move down", Bulk::Down));
                }
            }
            list = list.child(item(
                "playlist-remove",
                /* tr */ "Remove from playlist",
                Bulk::Remove,
            ));
        }
        list = list.child(
            choice(s, "playlist-unpick", &s.tr("Clear selection")).on_press(|s: &mut State| {
                s.playlists.selection = Selection::default();
                close(s);
            }),
        );
        return frame(s, width, &heading, 356., list);
    }
    if copy::offered(&p.summary.id) && !p.tracks.is_empty() {
        list = list.child(
            choice(s, COPY, &s.tr("Copy to a new playlist…")).on_entry(|s, tx| {
                if let Some(d) = s.playlists.dialog.take()
                    && let Some(p) = active(s, &d.source)
                {
                    let from = (Some("playlist-tools".to_owned()), true);
                    copy::ask(s, tx, d.source, p.summary.clone(), from);
                }
            }),
        );
    }
    if !s.following() && !p.tracks.is_empty() {
        list = list.child(choice(s, "playlist-radio", &s.tr("Start radio")).on_press(radio));
    }
    list = list.child(menus::copy(s, Link::Playlist(p.summary.id.clone())));
    let owner = owned(s, &p.summary.id.0).is_some();
    if owner && !editing(s, &p.summary.id.0) {
        list = list
            .child(
                choice(s, "playlist-rename", &s.tr("Rename…"))
                    .on_press(|s: &mut State| edit(s, false)),
            )
            .child(
                choice(s, "playlist-delete", &s.tr("Delete…"))
                    .on_press(|s: &mut State| edit(s, true)),
            );
    }
    if !owner && (p.saved.is_some() || !s.signed_in) {
        let label = if p.saved == Some(true) {
            "Remove from library"
        } else {
            "Save to library"
        };
        list = list.child(
            choice(s, "playlist-save", &s.tr(label))
                .disabled(saving(s) || browse::removes(s))
                .on_press(toggle),
        );
    }
    list = list.child(choice(s, "playlist-create", &s.tr("New playlist…")).on_press(create));
    frame(s, width, &heading, 431., list)
}

fn retry(s: &State, width: f32) -> El {
    let busy = s.playlists.dialog.as_ref().is_some_and(|d| d.refreshing);
    let label = if busy {
        tr!("Trying…")
    } else if slots::wide(tr!("Try again"), Type::Text.style(), 10.) > width {
        tr!("short" => "Try again")
    } else {
        tr!("Try again")
    };
    choice(s, "playlist-retry", label)
        .w(width)
        .disabled(busy)
        .on_press(read_destinations)
}

/// Keep Try again available after consent in the browser.
fn trouble(d: &Dialog) -> Option<crate::home::Trouble> {
    let error = d.library.as_ref()?.error.as_ref()?;
    let why = crate::home::Trouble::of(error);
    why.help.is_some().then_some(why)
}

fn help(s: &State, d: &Dialog) -> Option<El> {
    trouble(d)?
        .action(s, "playlist-help", false)
        .map(|act| act.h(menus::CHOICE))
}

// If an answer takes the focused row away, leave the focus on the dialog.
// Rune would otherwise give Enter to its first command, New playlist.
pub(super) fn keep_focus(s: &State, d: &Dialog, tx: &mut Tx) {
    let here = match tx.focused() {
        Some("playlist-retry") => d
            .library
            .as_ref()
            .is_some_and(|p| !p.complete && !d.refreshing),
        key @ Some("playlist-help" | "review-consent") => {
            key == trouble(d).and_then(|why| why.action_key("playlist-help"))
        }
        key => key
            .and_then(|k| k.strip_prefix("destination:"))
            .is_none_or(|id| owned(s, id).is_some()),
    };
    if !here {
        tx.focus("actions-panel", true);
    }
}

// Include the fixed back button and any retry row in the same keyboard
// order as the virtual list. Offscreen choices have no focus targets yet.
pub(crate) fn step_picker(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(d) = &s.playlists.dialog else {
        return false;
    };
    let (retry, rows) = match &d.library {
        Some(page) => (!page.complete && !d.refreshing, page.rows.as_slice()),
        None => (false, &[][..]),
    };
    let rows: Vec<_> = rows
        .iter()
        .filter(|p| owned(s, &p.id.0).is_some())
        .collect();
    let count = rows.len();
    let advice = trouble(d).and_then(|why| why.action_key("playlist-help"));
    let back = menus::picked_track(s).is_some();
    // Arrows move between destinations. Tab also visits Close beside Back.
    if back && event.key == Key::Tab {
        match (tx.focused(), event.mods) {
            (Some("picker-back"), Mods::NONE) | (Some("destination-new"), Mods::SHIFT) => {
                tx.focus("actions-dismiss", true);
                return true;
            }
            (Some("actions-dismiss"), Mods::SHIFT) => {
                tx.focus("picker-back", true);
                return true;
            }
            _ => {}
        }
    }
    let first = 2;
    let last = first + count + usize::from(retry);
    let at = match tx.focused() {
        Some("picker-back" | "actions-dismiss") => Some(0),
        Some("destination-new") => Some(1),
        Some("playlist-retry") if retry => Some(first + count),
        Some(k) if Some(k) == advice => Some(last),
        Some(k) => k
            .strip_prefix("destination:")
            .and_then(|id| rows.iter().position(|p| bare_playlist_id(&p.id.0) == id))
            .map(|i| first + i),
        None => None,
    };
    let Some(next) = menus::menu_step(event, at, last + usize::from(advice.is_some())) else {
        return false;
    };
    s.wheel.stop();
    match next {
        0 => tx.focus(
            if back {
                "picker-back"
            } else {
                "actions-dismiss"
            },
            true,
        ),
        1 => {
            tx.scroll_to_instant("playlist-destinations", 0., 0.);
            tx.focus("destination-new", true);
        }
        i if retry && i == first + count => tx.focus("playlist-retry", true),
        i if i == last => tx.focus(advice.unwrap(), true),
        _ => {
            let i = next - first;
            let key = destination_key(rows[i]);
            tx.scroll_into_view(&key);
            tx.focus_when_shown(key, true);
        }
    }
    true
}

pub(super) const COPY: &str = "playlist-copy";
const NEW: &str = "destination-new";

pub(super) fn destination_key(row: &PlaylistSummary) -> String {
    format!("destination:{}", bare_playlist_id(&row.id.0))
}

/// A row of the picker, the most that all of them take, and the room below the last one.
const ROW: f32 = 52.;
const MOST: f32 = 344.;
const LAST: f32 = 16.;
const TICK: f32 = 18.;
const STRIP: f32 = menus::CHOICE + LAST;

/// Keep the same rows in view for this opening, even if a reply arrives
/// before the first frame. Leave room for recovery below the scroll area.
pub(super) fn opening_height(page: Option<&LibraryRead<Vec<PlaylistSummary>>>) -> f32 {
    let high = page.map_or(MOST, |p| ROW * (1 + p.rows.len().max(1)) as f32 + LAST);
    high.min(MOST - STRIP)
}

fn destinations(s: &State, (width, height): (f32, f32), d: &Dialog) -> El {
    const COVER: f32 = 56.;
    const GAP: f32 = 14.;
    const HEAD: f32 = frame_parts::PAD + COVER + GAP;
    // It is gone once the new one opens.
    let place = rune::memo::window_layout(NEW);
    let revision = s.playlists.revision;
    let new = s.tr("New playlist…");
    let plus = el()
        .size(36., 36.)
        .radius(5.)
        .border(1., s.look.field_edge)
        .fill(s.look.tone)
        .center()
        .child(Glyph::Plus.el(18., s.look.ink2));
    let y = ((s.wheel.bar_top.get() - HEAD - d.opening_height) * 0.5)
        .round()
        .max(crate::chrome::BELOW);
    let retries = d.library.as_ref().is_some_and(|page| !page.complete);
    let words = |line: &'static str| {
        let line = muted(&s.theme, &s.tr(line));
        row().h(ROW).px(12.).center_y().child(line)
    };
    let mut list = crate::ui::low_scroll("playlist-destinations")
        .scroll_fade(rune::ScrollFade::strength(24.))
        .scroll_margin(20.)
        .h(d.opening_height)
        .pb(LAST)
        .child(
            destination_button(s, NEW, &new, plus, None, None).on_entry(move |s, tx| {
                if s.playlists.revision != revision {
                    return;
                }
                if let Some(Dialog {
                    source,
                    mode: Mode::Add(songs),
                    picks,
                    ..
                }) = s.playlists.dialog.take()
                {
                    let menu = if picks {
                        Some("picked-add".to_owned())
                    } else {
                        menus::picker_button(s)
                    };
                    s.playlists.sheet.grow_from_picker(place, menu, tx);
                    let art = first_cover(&songs);
                    present(s, source, Mode::Create(songs), "", picks);
                    s.playlists.sheet.art = art;
                }
            }),
        );
    match &d.library {
        Some(page) if page.rows.is_empty() && page.complete => {
            list = list.child(words(/* tr */ "No playlists yet"))
        }
        Some(page) => {
            let revision = s.playlists.revision;
            let count = page.rows.len();
            // The longest membership message shares the row with the name.
            // At high zoom it can leave as little as a single letter.
            let below = frame_parts::wide(width) < 360.;
            list = list.child(
                col()
                    .w_full()
                    .key("playlist-choices")
                    .growth(GrowthSpec::default())
                    .virtual_rows(
                        count,
                        ROW,
                        move |s: &State, i| {
                            picker_row(s, revision, i)
                                .map(destination_key)
                                .unwrap_or_else(|| format!("retired-{revision}-{i}"))
                                .into()
                        },
                        move |s: &State, i| {
                            menu::virtual_row(
                                destination_row(s, revision, i, below),
                                "playlist-destinations",
                                None,
                            )
                        },
                    )
                    // A row that is kept learns of its mark by this.
                    .virtual_rows_version((
                        revision,
                        s.home.playlist_version(),
                        s.playlists.marks.seen(),
                        count,
                        below,
                    )),
            );
        }
        None => {
            list = list.child(motion::waiting(
                words(/* tr */ "Loading").key("playlist-wait"),
            ))
        }
    }
    // Keep a second press at the old retry button inside the panel.
    if retries {
        d.footer.set(true);
    }
    // A translated heading and the song can each take two lines. Let
    // the list shrink by their actual height, leaving the same room for
    // recovery before and after the first failed reply.
    let reserve = if d.footer.get() { 0. } else { STRIP };
    let list = col()
        .w_full()
        .shrink()
        .min_h(0.)
        .child(menu::guarded(list))
        .children(d.footer.get().then(|| {
            let retry_width = (frame_parts::wide(width) - 24.) * 0.45;
            // If even the short label would be cut, give both buttons more room.
            let tight =
                slots::wide(tr!("short" => "Try again"), Type::Text.style(), 10.) > retry_width;
            let fit = |button: El| if tight { button.px(8.) } else { button };
            row()
                .w_full()
                .h(STRIP)
                .shrink_by(0.)
                .pb(LAST)
                .children(retries.then(|| fit(retry(s, retry_width))))
                .children(help(s, d).map(fit))
        }));
    let track = menus::picked_track(s);
    let songs: &[_] = match &d.mode {
        Mode::Add(songs) => songs,
        _ => &[],
    };
    let art = first_cover(songs);
    let picture = frame_parts::sleeve(s, art.as_deref(), COVER);
    let title = s.tr("Add to playlist");
    let detail = match track {
        Some(t) if t.artists.is_empty() => t.title.clone(),
        Some(t) => format!("{}, {}", t.title, crate::controls::artists(t)),
        None => selection_name(songs),
    };
    let header = frame_parts::head(s, picture, &title, Some(&detail))
        .shrink()
        .min_w(0.);
    let close = icon_button(
        &s.theme,
        "actions-dismiss",
        &s.tr("Close"),
        Icon::Close,
        false,
    )
    .on_entry(|s, _| _ = menus::close(s));
    let back = track.map(|_| {
        icon_button(&s.theme, "picker-back", &s.tr("Back"), Icon::Back, false)
            .on_entry(menus::back_to_song)
    });
    let panel = frame_parts::panel(s, "actions-panel", &title, width)
        .focusable(true)
        .tab_index(-1);
    let panel = if d.picks {
        panel.focus_return("picked-add")
    } else {
        panel
    };
    let x = ((width - frame_parts::wide(width)) * 0.5).round();
    panel
        .absolute(x, y)
        .max_h((height - y - reserve - 8.).max(0.))
        .px(12.)
        .pb(0.)
        .gap(GAP)
        .clip_rounded(frame_parts::CORNER)
        .child(
            row()
                .w_full()
                .shrink_by(0.)
                .px(12.)
                .center_y()
                .gap(8.)
                .children(back)
                .child(header.pr(24.)),
        )
        .child(list)
        .child(menu::reveal_on_resize("playlist-destinations", height))
        .child(close.absolute(frame_parts::wide(width) - 48., 16.))
        .on_key_preview(|s: &mut State, event, tx| {
            if event.key == Key::Escape && menus::picked_track(s).is_some() {
                menus::back_to_song(s, tx);
                true
            } else {
                step_picker(s, event, tx)
            }
        })
}

/// A new one with these songs, out of the row of a menu that was at `place`. The focus goes back
/// to the button of that menu.
pub(crate) fn create_from_row(
    s: &mut State,
    tx: &Tx,
    (source, songs): (Arc<Source>, Vec<Track>),
    place: [f32; 4],
    button: Option<String>,
) {
    if writable(s, &source) {
        s.playlists.sheet.grow_from_row(place, button, tx);
        let art = first_cover(&songs);
        show(s, source, Mode::Create(songs), "");
        s.playlists.sheet.art = art;
    }
}

fn first_cover(songs: &[Track]) -> Option<String> {
    crate::art::track_url(songs.first()?).map(|url| url.into_owned())
}

fn destination_button(
    s: &State,
    key: &str,
    title: &str,
    picture: El,
    count: Option<u32>,
    has: Option<Has>,
) -> El {
    let count = count.map(|n| trn!("{n} song" | "{n} songs" % n));
    let mut label = title.to_owned();
    let holds = match has.as_ref().and_then(|has| has.holds) {
        Some(Holds::All) => Some(s.tr(/* tr */ "already added")),
        Some(Holds::Some) => Some(s.tr(SOME)),
        None => None,
    };
    for more in count.iter().chain(&holds) {
        label = format!("{label}, {more}");
    }
    let button = parts::target(&s.look, Say::new(key, &label), true)
        .justify_start()
        .w_full()
        .h(ROW)
        .px(12.)
        .gap(14.)
        .radius(10.)
        .hover_fill(s.look.hover)
        .child(picture);
    let title = parts::say(title, Type::RowTitle, s.look.ink)
        .min_w(0.)
        .help_when_truncated(title);
    let below = has.as_ref().is_some_and(|h| h.below);
    let end = has.map(|has| ending(s, count.unwrap_or_default(), has));
    if below {
        button.child(col().grow(1.).min_w(0.).child(title.w_full()).children(end))
    } else {
        button.child(title.grow(1.)).children(end)
    }
}

/// What a playlist has of the songs that are added.
struct Has {
    holds: Option<Holds>,
    /// It was pressed, and says that it has them.
    told: bool,
    several: bool,
    below: bool,
}

const SOME: &str = /* tr */ "Some already in it";

/// How many songs it has, or what it has of these. There is room for each from the start, so
/// that the name stays as it is.
fn ending(s: &State, count: String, has: Has) -> El {
    let some = has.holds == Some(Holds::Some);
    let look = &s.look;
    let mut all = vec![
        (count, look.ink2, !some && !has.told),
        (s.tr(/* tr */ "Already in it"), look.ink, has.told),
    ];
    if has.several {
        all.push((s.tr(SOME), look.ink2, some && !has.told));
    }
    let wide = |words: &str| slots::wide(words, Type::SecondLine.style(), 0.);
    let width = all.iter().map(|(words, ..)| wide(words)).fold(0., f32::max);
    let high = if has.below { 18. } else { ROW };
    let one = |(words, ink, on): (String, _, _)| {
        let line = row().size(width, high).center_y();
        let line = if has.below { line } else { line.justify_end() };
        let words = line.child(parts::say(&words, Type::SecondLine, ink));
        // The last words are gone at once, so that no two lie on each other.
        motion::lit(words, on, s.wheel.reduced.get() || !on).absolute(0., 0.)
    };
    el().size(width, high)
        .shrink_by(0.)
        .a11y_hidden()
        .children(all.into_iter().map(one))
}

/// The tick of a playlist that has the songs. Its place is always there, so that nothing
/// moves when it comes.
pub(crate) fn tick(s: &State, on: bool) -> El {
    let tick = Glyph::Check.el(TICK, s.look.ink).a11y_hidden();
    motion::lit(tick, on, s.wheel.reduced.get())
}

fn picker_row(s: &State, revision: u64, index: usize) -> Option<&PlaylistSummary> {
    s.playlists
        .dialog
        .as_ref()
        .filter(|_| s.playlists.revision == revision)
        .and_then(|d| d.library.as_ref())
        .and_then(|page| page.rows.get(index))
}

fn destination_row(s: &State, revision: u64, index: usize, below: bool) -> El {
    let Some(p) = picker_row(s, revision, index) else {
        return el();
    };
    let art = p
        .thumbnail
        .as_deref()
        .or_else(|| s.home.playlist_detail(bare_playlist_id(&p.id.0)).0);
    let picture = browse::sleeve(s, &p.id, art, 36.);
    let holds = s.playlists.marks.of(&p.id);
    let id = p.id.clone();
    let on = holds == Some(Holds::All);
    let has = Has {
        holds,
        told: s.playlists.marks.tells(&p.id),
        several: s.playlists.marks.several(),
        below,
    };
    let key = destination_key(p);
    let (title, enabled) = current_playlist(s, &id.0).unwrap_or((&p.title, false));
    let to = id.clone();
    destination_button(s, &key, title, picture, p.count, Some(has))
        .child(tick(s, on))
        .disabled(!enabled)
        .opacity(if enabled { 1. } else { 0.5 })
        // A mark can arrive while the pointer is down.
        .on_aimed_press(
            move |s| (s.playlists.revision, id.clone(), s.playlists.marks.of(&id)),
            move |s, tx| {
                if s.playlists.revision == revision && meant(s, tx) {
                    save_to(s, tx, to.clone());
                }
            },
        )
}

pub(super) fn import_wait(s: &State) -> Option<String> {
    let Mode::Import(of) = &s.playlists.dialog.as_ref()?.mode else {
        return None;
    };
    if of.starts() == 0 {
        Some(s.tr("Choose at least one song."))
    } else {
        crate::imports::writes(s).then(|| s.tr("Wait until the last playlist is made"))
    }
}

pub(super) fn submit(s: &mut State) {
    let title = s.playlists.draft.text.trim().to_owned();
    if title.is_empty() {
        s.tell(s.tr("Enter a playlist name."));
        return;
    }
    if playlist_write::bad_name(&title).is_some() {
        return;
    }
    match copy::asked(s).map(copy::Copy::ready) {
        Some(copy::Ready::Waits) => return,
        Some(copy::Ready::Again) => return copy::read(s),
        Some(copy::Ready::Yes) | None => {}
    }
    if s.playlists.copying.is_some()
        && s.playlists
            .dialog
            .as_ref()
            .is_some_and(|d| matches!(&d.mode, Mode::Create(songs) if !songs.is_empty()))
    {
        s.mention(s.tr("Wait until the last copy is done"));
        return;
    }
    if import_wait(s).is_some() {
        return;
    }
    let Some(d) = s.playlists.dialog.take() else {
        return;
    };
    let privacy = std::mem::take(&mut s.playlists.privacy);
    s.playlists.draft = TextEdit::default();
    s.playlists.sheet.leave(&title, privacy);
    if !writable(s, &d.source) {
        return;
    }
    match d.mode {
        Mode::Create(songs) => {
            if d.picks && s.playlists.selection.on(&d.source) {
                clear_selection(s);
            }
            if songs.is_empty() {
                new_playlist(s, d.source, title, privacy);
            } else {
                let new = playlist_write::New {
                    name: title,
                    privacy,
                    songs: songs.iter().map(|song| song.id.clone()).collect(),
                };
                copy::picked(s, d.source, first_cover(&songs), new);
            }
        }
        Mode::Copy(copy) => copy::begin(s, d.source, *copy, title, privacy),
        Mode::Import(of) => crate::imports::made(s, &of, title, privacy),
        Mode::Rename(target) if target.title != title => {
            check(s, d.source, target, Change::Rename(title, true));
        }
        Mode::SaveQueue if s.player.as_deref().is_some_and(|p| p.queue_savable()) => {
            s.send(Action::Playlist(PlaylistAction::SaveQueueAsPlaylist {
                title: Some(title),
                privacy,
            }));
        }
        _ => {}
    }
}

fn new_playlist(s: &mut State, source: Arc<Source>, title: String, privacy: PlaylistPrivacy) {
    let revision = s.playlists.revision;
    let origin = source.clone();
    let service = copy::Service::new(s, &source);
    let new = playlist_write::New {
        name: title.clone(),
        songs: Vec::new(),
        privacy,
    };
    let work = move |_| async move {
        use playlist_write::Unmade;
        match playlist_write::create_once(&service, &new).await {
            Ok(id) => Ok(Some(id)),
            Err(Unmade::Unsure) => Ok(None),
            Err(Unmade::Failed(e)) => Err(e),
        }
    };
    request(s, source, work, move |s, result| match result {
        Ok(Some(id)) => {
            let Some(list) = confirmed(s, &id, &title, true, Some(0), []) else {
                return;
            };
            let message = Message::of(list.title.as_str(), tr!("Playlist created")).done();
            let now = s.playlists.revision == revision;
            announce(s, list, message, now);
        }
        Ok(None) => {
            let line = s.tr("The music service didn't answer. Look in your library.");
            let new_title = title.clone();
            let message = Message::of(title, line).failed();
            let again = move |s: &mut State| {
                new_playlist(s, origin.clone(), new_title.clone(), privacy);
            };
            s.tell(
                message
                    .act(s.tr("Make a new one"), again)
                    .open(s.tr("Library"), browse::library),
            );
        }
        Err(e) => {
            let message = menus::failed(s, &title, tr!("Couldn't create the playlist."), &e);
            let again = move |s: &mut State| {
                new_playlist(s, origin.clone(), title.clone(), privacy);
            };
            menus::failure_again(s, message, &e, again);
        }
    });
}

fn latest(s: &State, id: &PlaylistId) -> bool {
    matches!(s.playlists.edits.get(bare_playlist_id(&id.0)), Some(Edit::Told(n))
        if messages::aim(s) == Some(messages::Id::Own(*n)))
}

fn rename(s: &mut State, source: Arc<Source>, target: EditTarget, name: String, undoable: bool) {
    let (id, title) = (target.id.clone(), name.clone());
    let owner = crate::imports::rename_owner(s, &id);
    let work = move |src: Arc<Source>| async move {
        src.rename_playlist(&id, &title).await?;
        Ok(owner.await)
    };
    request(s, source.clone(), work, move |s, result| {
        let owner = match result {
            Ok(owner) => owner,
            Err(e) => return failed(s, source, target, Change::Rename(name, undoable), e),
        };
        let id = &target.id;
        playlist_changed(s, id, Some((&target.title, &name)));
        if let Some(owner) = owner {
            crate::imports::renamed(s, id, &name, &owner);
        }
        let message = Message::of(&name, tr!("Playlist renamed"))
            .done()
            .playlist(s, id, None);
        s.tell(if undoable {
            let from = EditTarget {
                id: id.clone(),
                title: name,
            };
            let undo = Change::Rename(target.title, false);
            message.act(s.tr("Undo"), move |s| {
                if latest(s, &from.id) {
                    check(s, source.clone(), from.clone(), undo.clone());
                }
            })
        } else {
            message
        });
        told(s, id);
    });
}

fn playlist_changed(s: &mut State, id: &PlaylistId, change: Option<(&str, &str)>) {
    match change {
        Some((previous, name)) => s.browse.renamed(id, previous, name),
        None => s.browse.saves.edit(&id.0, None),
    }
    let title = change.map(|(_, name)| name);
    crate::home::playlist_changed(s, id, title);
    if let Some(player) = &mut s.player
        && player.queue.playing_from.playlist_changed(id, title)
    {
        s.queue.changed();
    }
    s.send(Action::PlaylistChanged(
        id.clone(),
        title.map(str::to_owned),
        s.source(),
    ));
    crate::search::playlists_changed(s);
    crate::quick::playlists_changed(s);
}

fn save_to(s: &mut State, tx: &mut Tx, to: PlaylistId) {
    let Some(Dialog {
        source,
        mode: Mode::Add(songs),
        picks,
        ..
    }) = &s.playlists.dialog
    else {
        return;
    };
    let consume = *picks && s.playlists.selection.on(source);
    let (source, songs) = (source.clone(), songs.clone());
    // One that has them stays to choose another.
    if marks::press(s, tx, source, to, songs) {
        if consume {
            clear_selection(s);
        }
        s.playlists.dialog = None;
    }
}

fn edit(s: &mut State, delete: bool) {
    if let Some(d) = s.playlists.dialog.take()
        && matches!(d.mode, Mode::Tools)
        && let Some(p) = active(s, &d.source)
    {
        confirm(s, d.source, p.summary.id.clone(), delete, None);
    }
}

pub(crate) fn sidebar_edit(s: &mut State, id: &str, delete: bool) {
    confirm(s, s.source(), PlaylistId(id.into()), delete, None);
}

fn confirm(s: &mut State, source: Arc<Source>, id: PlaylistId, delete: bool, draft: Option<&str>) {
    let Some(title) = owned(s, &id.0) else {
        return;
    };
    let target = EditTarget {
        id,
        title: title.into(),
    };
    if editing(s, &target.id.0) {
        return;
    }
    if delete {
        show(s, source, Mode::Delete(target), "");
    } else {
        let draft = draft.unwrap_or(&target.title).to_owned();
        show(s, source, Mode::Rename(target), &draft);
    }
}

fn delete(s: &mut State, tx: &mut Tx) {
    let Some(Dialog {
        source,
        mode: Mode::Delete(target),
        refreshing: false,
        ..
    }) = &s.playlists.dialog
    else {
        return;
    };
    tx.focus("playlist-keep", tx.focus_visible());
    check(s, source.clone(), target.clone(), Change::Delete);
}

#[derive(Clone)]
pub(super) enum Change {
    Delete,
    Rename(String, bool),
}

fn told(s: &mut State, id: &PlaylistId) {
    let key = bare_playlist_id(&id.0).to_owned();
    s.playlists.edits.insert(key, Edit::Told(s.messages.last()));
}

fn reopen(source: Arc<Source>, id: PlaylistId, draft: Option<String>) -> impl Fn(&mut State) {
    let delete = draft.is_none();
    move |s| {
        if latest(s, &id) {
            match current_playlist(s, &id.0) {
                Some((_, true)) => {
                    return confirm(s, source.clone(), id.clone(), delete, draft.as_deref());
                }
                Some((_, false)) => s.notice(s.tr("You don't own this playlist.")),
                None => s.notice(s.tr("This playlist isn't in your library any more")),
            }
            told(s, &id);
        }
    }
}

fn failed(s: &mut State, source: Arc<Source>, target: EditTarget, change: Change, error: ApiError) {
    let what = match &change {
        Change::Rename(name, _) => tr!("Couldn't rename it to “{}”.", name),
        Change::Delete => s.tr("Couldn't delete the playlist."),
    };
    let message = if matches!(error, ApiError::Parse(_)) && !error.refused() {
        Message::of(&target.title, what).failed()
    } else {
        menus::failed(s, &target.title, &what, &error)
    };
    let draft = match change {
        Change::Rename(name, _) => Some(name),
        Change::Delete => None,
    };
    let again = reopen(source, target.id.clone(), draft);
    menus::failure_again(s, message, &error, again);
    told(s, &target.id);
}

/// A menu or an old notice supplies the question, never permission to write.
pub(super) fn check(s: &mut State, source: Arc<Source>, target: EditTarget, change: Change) {
    let key = bare_playlist_id(&target.id.0).to_owned();
    if s.browse.saves.gone(&key) || crate::account::pending(s) || !writable(s, &source) {
        return;
    }
    let delete = matches!(change, Change::Delete);
    if editing(s, &key) {
        return;
    }
    if let Some(Edit::Told(notice)) = s.playlists.edits.remove(&key) {
        s.withdraw(notice);
    }
    if delete {
        let Some(d) = &mut s.playlists.dialog else {
            return;
        };
        d.refreshing = true;
    } else {
        s.playlists.edits.insert(key.clone(), Edit::Pending);
    }
    let revision = s.playlists.revision;
    let login = s.source();
    let service = copy::Service::new(s, &source);
    let id = target.id.clone();
    let work = move |_| async move { service.head(&id).await };
    request(s, source.clone(), work, move |s, result| {
        if !Arc::ptr_eq(&login, &s.source()) {
            return;
        }
        if delete {
            if s.playlists.revision != revision || !close(s) {
                return;
            }
        } else {
            s.playlists.edits.remove(&key);
        }
        if !s.signed_in || crate::account::pending(s) || s.browse.saves.gone(&key) {
            return;
        }
        let denied = |s: &mut State, title: &str, mut line: String| {
            if let Change::Rename(name, _) = &change {
                line = format!("{} {line}", tr!("Couldn't rename it to “{}”.", name));
            }
            s.tell(Message::of(title, line).failed());
            told(s, &target.id);
        };
        let mut row = match result {
            Ok(row) => row,
            Err(ApiError::NotFound) => {
                forget_creation(s, &target.id);
                let line = s.tr("This playlist isn't in your library any more");
                return denied(s, &target.title, line);
            }
            Err(error) => return failed(s, source, target, change, error),
        };
        if row.owned && s.browse.saves.lags(&key, &target.title, &row.title) {
            row.title.clone_from(&target.title);
        }
        if !row.owned {
            forget_creation(s, &target.id);
        }
        s.home.playlist_answers(std::iter::once(&row), false);
        if !row.owned {
            let line = s.tr("You don't own this playlist.");
            return denied(s, &row.title, line);
        }
        if row.title != target.title {
            if let Change::Rename(name, _) = change
                && (menus::visible(s) || s.asking())
            {
                let what = tr!("Couldn't rename it to “{}”.", name);
                let message = Message::of(row.title, what).failed();
                let again = reopen(source, target.id.clone(), Some(name));
                s.tell(message.act(s.tr("Rename…"), again));
                return told(s, &target.id);
            }
            s.presses.opened();
            return confirm(s, source, target.id, delete, None);
        }
        s.playlists.edits.insert(key, Edit::Pending);
        match change {
            Change::Delete => remove_playlist(s, source, target),
            Change::Rename(name, undoable) => rename(s, source, target, name, undoable),
        }
    });
}

fn remove_playlist(s: &mut State, source: Arc<Source>, target: EditTarget) {
    let id = target.id.clone();
    let work = move |src: Arc<Source>| async move { src.delete_playlist(&id).await };
    request(s, source.clone(), work, move |s, result| {
        if let Err(e) = result {
            return failed(s, source, target, Change::Delete, e);
        }
        let item = HomeItem::Playlist(named(&target.id.0, &target.title));
        let message = messages::of_card(s, &item, tr!("Playlist deleted"));
        if let HomeItem::Playlist(list) = &item {
            gone(s, list);
            crate::imports::deleted(s, &list.id);
        }
        s.tell(message.gone());
        told(s, &target.id);
    });
}

fn toggle(s: &mut State) {
    let Some(d) = s.playlists.dialog.take() else {
        return;
    };
    toggle_library(s, d.source);
}

pub(crate) fn toggle_library(s: &mut State, source: Arc<Source>) {
    if !menus::account(s, &source, "Sign in to save playlists to your library") {
        return;
    }
    let Some(p) = active(s, &source) else { return };
    let Some(saved) = p.saved else { return };
    let list = p.summary.clone();
    update_saved(s, source, list, saved);
}

pub(crate) fn sidebar_remove(s: &mut State, id: &str) {
    let source = s.source();
    if !menus::account(s, &source, "Sign in to save playlists to your library") {
        return;
    }
    let Some((title, false)) = s.home.sidebar_playlist(id) else {
        return;
    };
    let list = named(id, title);
    update_saved(s, source, list, true);
}

/// A playlist of which only this is known.
pub(super) fn named(id: &str, title: &str) -> PlaylistSummary {
    PlaylistSummary {
        id: PlaylistId(id.into()),
        title: title.to_owned(),
        author: None,
        count: None,
        views: None,
        avatar: None,
        thumbnail: None,
        web_only: false,
        owned: false,
    }
}

/// A deletion is permanent. Removing another person's playlist from the
/// library still lets the person open or save it again.
pub(super) fn gone(s: &mut State, list: &PlaylistSummary) {
    playlist_changed(s, &list.id, None);
    unlisted(s, list);
}

fn unlisted(s: &mut State, list: &PlaylistSummary) {
    s.playlists.created.retain(|id| !same(id, &list.id));
    s.browse.saves.forget_creation(&list.id);
    s.playlist_deleted(&list.id);
    browse::changed(s, &HomeItem::Playlist(list.clone()), None, false);
}

fn update_saved(s: &mut State, source: Arc<Source>, list: PlaylistSummary, saved: bool) {
    if browse::removes(s) {
        return;
    }
    // A page and the sidebar can write its id in two ways.
    let id = PlaylistId(bare_playlist_id(&list.id.0).to_owned());
    if !s.playlists.saving.insert(id.clone()) {
        return;
    }
    let (target, origin) = (id.clone(), source.clone());
    request(
        s,
        source,
        move |src| async move {
            if saved {
                src.remove_playlist_from_library(&target).await
            } else {
                src.save_to_library(&target).await
            }
        },
        move |s, result| {
            s.playlists.saving.remove(&id);
            match result {
                Ok(()) => {
                    let item = HomeItem::Playlist(list.clone());
                    let message = messages::of_card(s, &item, menus::in_library(!saved));
                    if saved {
                        crate::home::playlist_changed(s, &list.id, None);
                        unlisted(s, &list);
                        s.tell(message.gone());
                    } else {
                        s.tell(message);
                        browse::changed(s, &item, None, true);
                        refresh(s, &id);
                    }
                }
                Err(e) => {
                    let message =
                        menus::failed(s, &list.title, tr!("Couldn't update your library."), &e);
                    let again = move |s: &mut State| {
                        update_saved(s, origin.clone(), list.clone(), saved);
                    };
                    menus::failure_again(s, message, &e, again);
                }
            }
        },
    );
}

fn radio(s: &mut State) {
    let Some(d) = s.playlists.dialog.take() else {
        return;
    };
    let Some(p) = active(s, &d.source) else {
        return;
    };
    if s.following() {
        crate::rooms::blocked_pick(s);
        return;
    }
    let id = p.summary.id.clone();
    let title = p.summary.title.clone();
    let from = PlayingFrom::named(tr!("{} radio", p.summary.title));
    let token = s.transport.catalog.request_play();
    request(
        s,
        d.source.clone(),
        move |src| async move { src.playlist_radio_page(&id).await },
        move |s, result| {
            if !s.transport.catalog.still_wanted(token) || s.following() {
                return;
            }
            match result {
                Ok(page) if !page.tracks.is_empty() => {
                    s.edit_queue(
                        QueueAction::RadioFrom {
                            page,
                            start: 0,
                            from,
                        },
                        d.source,
                    );
                }
                Ok(_) => s.tell(s.tr("This playlist has no radio")),
                Err(e) => s.tell(menus::failed(
                    s,
                    &title,
                    tr!("Couldn't start the radio."),
                    &e,
                )),
            }
        },
    );
}
