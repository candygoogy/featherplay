//! The page: the open section, and what a search finds, in one frame that
//! stays where it is from section to section.
//! Every section keeps the place it was scrolled to, and a search gives the
//! page back as it was. The ways from section to section are in `frame`, and
//! need only `jump`.

use std::time::Duration;

use featherplay_core::tr;
use rune::{Color, Cx, El, Key, KeyEvent, ScrollPos, Span, TextEdit, Tx, col, el, row, text};

use super::aside::{self, BETWEEN, Side};
use super::filter::Query;
use super::form::{Form, Row};
use super::services::card;
use super::table::{
    self, COUNT, Entry, Group, ON_SCREEN, PROFILE, SECTIONS, Section, Tab, section,
};
use super::{State, about, rows};
use crate::Page;
use crate::controls::measured;
use crate::ui::look::{Look, laid};
use crate::ui::motion::speed;
use crate::ui::parts::button::pill;
use crate::ui::parts::{self, Glyph, Say, target};
use crate::ui::tokens::Type;

pub(super) const LIST: &str = "preferences-scroll";
pub(super) const FILTERED: &str = "preferences-scroll-search";

/// The form stays at the left even when there is more room than this.
const FRAME: f32 = 1088.;
/// From this width on something does.
const TWO: f32 = 944.;
const PANEL: f32 = 14.;
/// From the edge of a panel to what stands in it, and to a row that hangs
/// under another one.
const INSET: f32 = 16.;
const HANGS: f32 = 34.;
/// The least height of a row.
const LEAST: f32 = 54.;

/// Where the page is to be scrolled, once it is laid out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Aim {
    Offset(f32),
    /// A row somebody was sent to.
    Row(&'static str),
}

pub(super) fn tab_key(tab: Tab) -> String {
    format!("preferences-tab-{}", tab as usize)
}

fn section_key(tab: Tab) -> String {
    format!("preferences-section-{}", tab as usize)
}

pub(super) fn row_key(name: &str) -> String {
    format!("pref-row-{name}")
}

fn needle(s: &State) -> Query {
    Query::new(&s.preferences.search.text, 2)
}

fn list_for(needle: &Query) -> &'static str {
    if needle.is_empty() { LIST } else { FILTERED }
}

/// What scrolls, which is another list while searching.
pub(crate) fn list_key(s: &State) -> &'static str {
    list_for(&needle(s))
}

/// Opens a section, from the list, the menu, the results and by its key. All of
/// them end a search.
pub(super) fn jump(s: &mut State, tab: Tab) {
    if needle(s).is_empty() {
        s.preferences.search = TextEdit::default();
        return go(s, tab);
    }
    found_enough(s);
    s.preferences.before = None;
    go(s, tab);
    come_in(s);
}

/// Go to a section, where it was left.
pub(super) fn go(s: &mut State, tab: Tab) {
    s.wheel.stop();
    let p = &mut s.preferences;
    if p.tab == tab {
        return;
    }
    p.look_away();
    p.landed = None;
    let below = tab as usize > p.tab as usize;
    p.tab = tab;
    p.asked = None;
    p.resting = None;
    p.aim_at(Aim::Offset(p.places[tab as usize]));
    if !s.wheel.reduced.get() {
        let from = if below { 12. } else { -12. };
        s.preferences.arrival.start([0., from], speed::MOVE);
    }
}

/// To one setting: its section with the row in view, marked until the next
/// press.
pub(super) fn land(s: &mut State, tab: Tab, entry: &'static Entry) {
    let name = if entry.folded(s) {
        entry.under
    } else {
        entry.name
    };
    let p = &mut s.preferences;
    p.stop_search();
    p.tab = tab;
    p.landed = Some(name);
    p.aim_at(Aim::Row(name));
    come_in(s);
}

/// Another page in the place of this one, from no side.
fn come_in(s: &mut State) {
    if !s.wheel.reduced.get() {
        s.preferences.arrival.start([0.; 2], speed::MOVE);
    }
}

/// Out of the search, back to where the section was.
pub(super) fn found_enough(s: &mut State) {
    let p = &mut s.preferences;
    let place = p.places[p.tab as usize];
    p.search = TextEdit::default();
    p.look_away();
    p.aim_at(Aim::Offset(place));
}

/// The query is another one: its results start at their top. It only decides
/// what is shown.
pub(super) fn searched(s: &mut State) {
    let place = s.preferences.places[s.preferences.tab as usize];
    let first = s.preferences.counts.get().is_none();
    s.preferences.look_away();
    s.preferences.landed = None;
    if needle(s).is_empty() {
        s.preferences.aim_at(Aim::Offset(place));
    } else {
        if first {
            come_in(s);
        }
        s.scene.at_top();
        s.preferences.aim_at(Aim::Offset(0.));
    }
}

pub(crate) fn interrupt(s: &mut State) {
    s.preferences.aim = None;
}

pub(crate) fn wheel(s: &mut State, key: &str) {
    if matches!(key, LIST | FILTERED) {
        interrupt(s);
    }
}

/// Whether the page is another one now.
pub(crate) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    let hearing = s.preferences.hearing.is_some();
    if std::mem::replace(&mut s.preferences.hushed, hearing) != hearing {
        crate::desktop::hush(s, hearing);
    }
    if !s.preferences.slides.hue.held() {
        super::window::try_on(s, None);
    }
    if s.page != Page::Settings {
        let p = &mut s.preferences;
        p.resting = None;
        p.last = None;
        p.stood = None;
        p.arrival.land();
        p.keys.open.jump(f32::from(s.settings.hotkeys.is_some()));
        p.lyrics
            .open
            .jump(f32::from(s.settings.discord_options.live_lyrics));
        return false;
    }
    // The nearest remaining row can be Start minimised. Don't give a
    // vanished tray control's next Enter to that switch.
    if !crate::desktop::can_hide(s)
        && matches!(
            tx.focused(),
            Some("pref-When I close the window" | "pref-Turn off the mini player")
        )
    {
        tx.focus("preferences-search", tx.focus_visible());
    }
    super::frame::follow(s, tx);
    let gone = s.preferences.open.filter(|open| !open.stands(s));
    if let Some(open) = gone {
        // What it needs went away, and so does what was typed for it.
        if tx.focus_within(&row_key(open.of())) {
            super::editor::shut(s, tx);
        } else {
            super::editor::end(s);
        }
    }
    // Somebody joined the room meanwhile. The list would come back when they go.
    let shut = s
        .preferences
        .dropdown
        .is_some_and(|of| !table::usable(s, of));
    if shut {
        super::close_dropdown(s);
    }
    aim(s, tx);
    let moves = !s.hidden && !s.wheel.reduced.get();
    let p = &mut s.preferences;
    if !moves {
        p.arrival.land();
    }
    let open = s.settings.hotkeys.is_some();
    if open && p.keys_were != s.settings.hotkeys {
        p.keys_were.clone_from(&s.settings.hotkeys);
    }
    let mut moving = p.arrival.step((&*tx).into());
    for (fold, tab, show) in [
        (&mut p.keys, Tab::Keyboard, open),
        (
            &mut p.lyrics,
            Tab::Discord,
            s.settings.discord_options.live_lyrics,
        ),
    ] {
        let (to, was) = (f32::from(show), fold.open.value());
        if moves && p.tab == tab {
            fold.open.go(to, speed::MOVE, tx.clock());
            fold.open.step(tx.clock());
        } else {
            fold.open.jump(to);
        }
        if fold.open.value() != was {
            fold.ink.at(&fold.open.value());
        }
        moving |= fold.open.moving();
    }
    if moving {
        tx.wake_after(Duration::ZERO);
    }
    let tidied = super::editor::tidy(s, tx);
    aside::poll(s, tx) || gone.is_some() || shut || tidied
}

fn aim(s: &mut State, tx: &mut Tx) {
    let Some((aim, tries)) = s.preferences.aim.take() else {
        return;
    };
    let list = list_key(s);
    let p = &mut s.preferences;
    let last = tries == 1;
    let view = p.position.viewport[1];
    let done = match aim {
        Aim::Offset(y) => {
            tx.scroll_to_instant(list, 0., y);
            (p.position.offset[1] - y).abs() < 0.5
        }
        // A row may be taller than what is left of the page.
        Aim::Row(_) if last => {
            super::frame::clear_of_bar(list, tx);
            true
        }
        Aim::Row(name) => {
            tx.scroll_key_to(row_key(name), view * 0.34);
            // Once the row is drawn it takes the focus, which may scroll by
            // itself, so this is aimed at again from there.
            false
        }
    };
    if !done && !last {
        p.aim = Some((aim, tries - 1));
        tx.request_poll();
    }
}

/// Home, End and the page keys belong to the page wherever the focus is.
pub(crate) fn page_key(s: &mut State, e: &KeyEvent, tx: &mut Tx) -> bool {
    if !e.mods.is_empty() || tx.text_focused() {
        return false;
    }
    let list = list_key(s);
    match e.key {
        Key::Home => tx.scroll_to_instant(list, 0., 0.),
        Key::End => tx.scroll_to_bottom_instant(list),
        Key::PageUp => tx.scroll_page(list, -1),
        Key::PageDown => tx.scroll_page(list, 1),
        _ => return false,
    }
    s.wheel.stop();
    interrupt(s);
    true
}

fn scrolled(s: &mut State, list: &'static str, tab: Tab, at: ScrollPos, tx: &mut Tx) {
    crate::scene::scrolled(s, list, at.offset[1]);
    let p = &mut s.preferences;
    p.position = at;
    p.resting = None;
    if list == LIST && p.tab == tab {
        p.places[tab as usize] = at.offset[1];
    }
    tx.live_only();
}

/// Read the state of devices and services once a visit, as their section opens.
fn arrive(s: &mut State, tab: Option<Tab>, tx: &mut Tx) {
    let fresh =
        |s: &mut State, tab: Tab| !std::mem::replace(&mut s.preferences.seen[tab as usize], true);
    let mut quiet = true;
    let here = |at: Tab| tab.is_none_or(|tab| tab == at);
    if here(Tab::General) || here(Tab::Network) {
        super::system::ask(s);
    }
    if here(Tab::Sound) && fresh(s, Tab::Sound) {
        super::scan_devices(s);
        quiet = false;
    }
    if [Tab::Scrobbling, Tab::Discord, Tab::Network]
        .into_iter()
        .any(here)
        && fresh(s, Tab::Discord)
    {
        super::services::refresh(s);
        quiet = false;
    }
    if here(Tab::Look) && fresh(s, Tab::Look) {
        super::refresh_themes(s);
    }
    if here(Tab::General) && fresh(s, Tab::General) {
        super::startup_apps::refresh(s);
        quiet = false;
    }
    if quiet {
        tx.live_only();
    }
}

/// `height` is what the player bar leaves of the page.
pub(crate) fn view(s: &State, cx: &mut Cx<State>, (width, height): (f32, f32), gutter: f32) -> El {
    let look = &s.look;
    let prefs = &s.preferences;
    let needle = needle(s);
    let searching = !needle.is_empty();
    let list = list_for(&needle);
    let tab = prefs.tab;
    let frame = width.min(FRAME);
    let side = if searching || frame < TWO {
        Side::Alone
    } else {
        Side::of(s, tab)
    };
    let column = if side == Side::Alone {
        frame
    } else {
        frame - BETWEEN - side.wide()
    };
    let f = Form {
        s,
        cx,
        look,
        col: (column - 2. * INSET).max(0.),
        still: s.wheel.reduced.get(),
        page: width,
        side,
        needs: None,
        of: "",
        reads: false,
    };
    prefs.keys.ink.clear();
    prefs.lyrics.ink.clear();
    let body = if searching {
        let mut found: Vec<_> = SECTIONS
            .iter()
            .map(|section| (section, find(&f, section, &needle)))
            .collect();
        prefs
            .counts
            .set(Some(std::array::from_fn(|i| found[i].1.hits())));
        // The sidebar counts stay in section order. The results put a
        // named section or control ahead of a mention in another's help.
        found.sort_by_key(|(_, rows)| rows.best());
        let first = found.iter().find_map(|(_, rows)| rows.first());
        prefs.first.set(first);
        results(&f, found, &needle).w(column)
    } else {
        prefs.counts.set(None);
        prefs.first.set(None);
        open_section(&f, section(tab), column).w(frame)
    };
    const AFTER_TITLE: f32 = crate::ui::tokens::space::PAGE_GAP;
    let heading = super::frame::section_name(s, frame);
    // Keep the only way to switch sections in reach on a small screen.
    let (heading, gap) = if super::beside(s) {
        (heading, AFTER_TITLE)
    } else {
        let picker = col().w_full().child(heading).pb(8.).sticky_top(6.);
        (picker, AFTER_TITLE - 8.)
    };
    let body = col().w(frame).gap(gap).child(heading).child(body);
    // It reaches the edges of the page, so that the wheel works beside a row.
    let list = crate::wheel::listen(crate::ui::plain_scroll(list), list)
        .mx(-gutter)
        .px(gutter)
        .items_start()
        .child(body.pb(24.))
        .on_scroll_offset_state(move |s: &mut State, at, tx| scrolled(s, list, tab, at, tx));
    let mut page = col()
        .key("preferences-section")
        .grow(1.)
        .min_h(0.)
        .child(list);
    if matches!(side, Side::Answer | Side::Sample) {
        let y = s.class().title_lead() + super::frame::TITLE_HEIGHT + AFTER_TITLE;
        let beside = aside::beside(&f, tab, height - 14. - y);
        page = page.child(beside.absolute(column + BETWEEN, y));
    }
    let page = prefs.arrival.on(page);
    if prefs.landed.is_none() {
        return page;
    }
    page.on_any_press(|s: &mut State, _, _, _| s.preferences.landed = None)
        .on_key_preview(|s: &mut State, _, _| {
            s.preferences.landed = None;
            false
        })
}

/// Into the form, to the first thing in it that takes the focus.
pub(super) fn enter_form(s: &mut State, tx: &mut Tx) {
    tx.focus_next_in(list_key(s), true);
}

pub(super) fn arrows(
    s: &mut State,
    event: &KeyEvent,
    counts: Option<[usize; COUNT]>,
    tx: &mut Tx,
) -> bool {
    if !event.mods.is_empty() {
        return false;
    }
    let Some(now) = SECTIONS
        .iter()
        .position(|section| tx.focused() == Some(tab_key(section.tab).as_str()))
    else {
        return false;
    };
    let to = match event.key {
        Key::Up => now.checked_sub(1),
        Key::Down => Some(now + 1).filter(|to| *to < COUNT),
        Key::Home => Some(0),
        Key::End => Some(COUNT - 1),
        // During a search Enter opens the section.
        Key::Enter if counts.is_some() => return false,
        Key::Right | Key::Enter => {
            enter_form(s, tx);
            return true;
        }
        _ => return false,
    };
    match to {
        Some(to) => {
            let tab = SECTIONS[to].tab;
            if counts.is_none() {
                go(s, tab);
                if tx.key_repeat() {
                    s.preferences.arrival.land();
                }
            }
            tx.focus(tab_key(tab), true);
        }
        // Over the first one is the search.
        None if event.key == Key::Up => super::seek(s, tx),
        None => {}
    }
    true
}

/// It takes the room of its words, for what stands beside it.
fn heading(look: &Look, name: &str) -> El {
    text(name)
        .font(Type::SettingGroup.style())
        .color(look.ink)
        .wrap()
        .role("heading")
}

fn open_section(f: &Form<'_>, section: &'static Section, column: f32) -> El {
    let (s, tab) = (f.s, section.tab);
    let mut whole = row()
        .key(format!("preferences-body-{}", tab as usize))
        .role("tabpanel")
        .label(s.tr(section.name))
        .items_start()
        .gap(BETWEEN)
        .on_mount(move |s: &mut State, tx| arrive(s, Some(tab), tx));
    if let Some([question, answer]) = section.asked(s) {
        whole = whole.description(format!("{} {}", s.tr(question), s.tr(answer)));
    }
    let mut body = col().w(column);
    let mut above = 0.;
    if tab == Tab::About {
        body = body.child(about::version(f).px(INSET).pt(10.));
        above = 26.;
    }
    for group in section.groups {
        let rows: Vec<_> = group.rows.iter().filter(|e| e.available(s)).collect();
        if rows.is_empty() {
            continue;
        }
        if above > 0. && group.apart {
            above += 8.;
        }
        body = body.child(whole_group(f, group, &rows).pt(above));
        above = 26.;
    }
    // Nothing else is long there, so the keys may scroll with the rows.
    let keys = (f.side == Side::Keys).then(|| aside::keys(f));
    whole.child(body).children(keys)
}

/// The ground that a group's rows lie on. On a dark page it is a little
/// lighter than other panels, as it has no edge.
fn panel(s: &State) -> El {
    let look = &s.look;
    let base = col().w_full().radius(PANEL);
    match look.edge {
        Some(edge) => base.fill(look.raised).border(1., edge),
        None if s.theme.dark => base.fill(laid(look.raised, look.ink.alpha(0.02))),
        None => base.fill(look.raised),
    }
}

fn whole_group(f: &Form<'_>, group: &'static Group, rows: &[&'static Entry]) -> El {
    let (s, look) = (f.s, f.look);
    // When all of it waits for one setting elsewhere, its name says so once.
    let waits = rows
        .first()
        .filter(|_| rows.len() > 1)
        .and_then(|e| e.blocker(s))
        .filter(|first| !group.rows.iter().any(|e| e.name == *first))
        .filter(|first| rows.iter().all(|e| e.blocker(s) == Some(first)));
    let name = if group.named() { group.name } else { "" };
    let head = (!name.is_empty() || waits.is_some()).then(|| {
        row()
            .w_full()
            .flex_wrap()
            .pb(10.)
            .gap(16.)
            .justify_between()
            .children((!name.is_empty()).then(|| heading(look, &s.tr(name))))
            .children(waits.map(|first| needs(f, group.name, first).shrink()))
    });
    let mut all = panel(s);
    if f.side == Side::Alone {
        if group.name == PROFILE && card::available(s) {
            all = all.child(card::view(f).px(INSET));
        }
        if group.name == ON_SCREEN && s.settings.lyrics {
            all = all.child(aside::sample(f).mx(INSET).mt(INSET).mb(6.));
        }
    }
    let mut keys = col()
        .key(if s.preferences.tab == Tab::Discord {
            "discord-lyrics-options"
        } else {
            "global-keys"
        })
        .w_full();
    let under = rows.iter().filter(|e| e.opens()).count();
    for (i, e) in rows.iter().enumerate() {
        if e.name == table::LICENCES {
            let list = about::licences(f).key(row_key(e.name)).radius(PANEL);
            let list = list.px(INSET).pb(10.);
            all = all.child(if s.preferences.landed == Some(e.name) {
                sent_to(s, list, e.name, None)
            } else {
                list
            });
            continue;
        }
        // Siblings hanging from the same switch share the first link.
        // Leave the setting's own explanation in the following rows.
        let hangs = i > 0 && e.hangs(group);
        let shared = hangs && !rows[i - 1].free && rows[i - 1].under == e.under;
        let place = Place {
            line: i > 0,
            hangs,
            told: waits.is_some() || shared,
            opens: e.opens().then(|| {
                let above = rows[..i].iter().filter(|e| e.opens()).count();
                (above, under)
            }),
        };
        let one = setting(f, e, place, None);
        if e.opens() {
            // They stay while the room for them goes.
            keys = keys.child(if e.folded(s) {
                one.inert().a11y_hidden()
            } else {
                one
            });
            if rows.get(i + 1).is_none_or(|next| !next.opens()) {
                let open = !e.folded(s);
                let keys = std::mem::replace(&mut keys, el());
                all = all.child(crate::ui::motion::opens(keys, open, f.still));
            }
            continue;
        }
        all = all.child(one);
    }
    let note = (!group.note.is_empty()).then(|| f.note(&s.tr(group.note)).px(INSET).pt(8.));
    col().w_full().children(head).child(all).children(note)
}

/// Of a row's own opening: when its name comes, and when the rest does.
const LINE_ONE: [f32; 2] = [0.5, 0.7];
const LINE_TWO: [f32; 2] = [0.76, 0.92];

/// How a row stands among the others.
#[derive(Clone, Copy, Default)]
struct Place {
    line: bool,
    hangs: bool,
    /// The group heading or the preceding sibling says what it needs.
    told: bool,
    /// Which one it is of the rows that open together, and how many they are.
    opens: Option<(usize, usize)>,
}

impl Place {
    /// The ink of a part of the row, for those shares of its opening.
    fn inks(self, s: &State, el: El, share: [f32; 2]) -> El {
        let Some(row) = self.opens else {
            return el;
        };
        let p = &s.preferences;
        let ink = move |open: &f32| crate::ui::motion::seen(*open, row, share);
        let fold = if p.tab == Tab::Discord {
            &p.lyrics
        } else {
            &p.keys
        };
        el.live_opacity(&fold.ink.live(&fold.open.value(), ink))
    }
}

/// One setting with what it needs, if that is off.
fn setting(f: &Form<'_>, e: &'static Entry, place: Place, found: Option<&Found>) -> El {
    // A row that folds away stays as it was, and only the search says why.
    let leaves = found.is_none() && e.folded(f.s);
    let first = e.blocker(f.s).filter(|_| !leaves);
    let bar = e.bar(f.s).filter(|_| !leaves).map(|bar| f.s.tr(bar));
    let needs = first
        .map(|first| needed(f.s, first).0)
        .or_else(|| bar.clone());
    let f = Form {
        needs: needs.as_deref(),
        of: e.name,
        col: f.col - if place.hangs { HANGS - INSET } else { 0. },
        ..*f
    };
    let mut of = rows::row(&f, e);
    // Said under its name too, unless the row has more to say of it.
    of.text = of.text.or(bar);
    setting_row(&f, e, of, place, first.filter(|_| !place.told), found)
}

/// "Needs Crossfade", and where in it the name stands.
pub(super) fn needed(s: &State, first: &'static str) -> (String, std::ops::Range<usize>) {
    let name = table::find(first).map_or_else(String::new, |(_, e)| e.label(s));
    let said = tr!("Needs {}", name);
    let at = said.find(&name).unwrap_or_default();
    (said, at..at + name.len())
}

/// The same as a way to that setting.
fn needs(f: &Form<'_>, of: &str, first: &'static str) -> El {
    let look = f.look;
    let (said, name) = needed(f.s, first);
    let key = format!("pref-needs-{of}");
    let link = Span::new(name.start, name.end)
        .color(look.ink)
        .underline(look.field_edge);
    let words = text(&said)
        .font(Type::Text.style())
        .color(look.ink2)
        .spans([link])
        .wrap();
    target(look, Say::new(&key, &said), false)
        .role("link")
        .radius(4.)
        .min_w(0.)
        .justify_start()
        .child(words)
        .on_press(move |s: &mut State| {
            if let Some((tab, entry)) = table::find(first) {
                land(s, tab, entry);
            }
        })
}

/// The words at the left, the control at the right, or under them when they
/// have too little room beside each other.
fn setting_row(
    f: &Form<'_>,
    e: &Entry,
    of: Row,
    place: Place,
    waits: Option<&'static str>,
    found: Option<&Found>,
) -> El {
    let (s, look) = (f.s, f.look);
    let label = e.label(s);
    let said = of.text.unwrap_or_else(|| s.tr(e.text));
    let mark = found.map(|found| found.needle);
    let ink = if f.needs.is_some() {
        look.ink2
    } else {
        look.ink
    };
    let title = marked(&label, look, ink, mark, true);
    let asked = e.asked(s).map(|[_, answer]| s.tr(answer));
    let more = if e.more.is_empty() {
        asked.clone().filter(|_| f.side != Side::Answer)
    } else {
        Some(s.tr(e.more))
    };
    let told = more.is_some() && s.preferences.told.contains(e.name);
    let title = match found {
        // Its name leads to where it stands.
        Some(found) => {
            let (tab, name) = (found.tab, e.name);
            let key = format!("pref-show-{name}");
            let tip = tr!("Show it in {}", s.tr(section(tab).name));
            let base = target(look, Say::new(&key, &label), false)
                .description(&tip)
                .radius(4.)
                .help(tip);
            row()
                .w_full()
                .child(
                    base.shrink()
                        .min_w(0.)
                        .child(title)
                        .on_press(move |s: &mut State| {
                            if let Some((tab, entry)) = table::find(name) {
                                land(s, tab, entry);
                            }
                        }),
                )
        }
        None => title,
    };
    let title = if more.is_some() && !e.sent {
        // No wider than its words, for what follows them.
        let style = Type::SettingTitle.style();
        let title = title.max_w(measured(&label, style.size, style.weight).ceil() + 1.);
        row()
            .w_full()
            .gap(2.)
            .child(title.shrink().min_w(0.))
            .child(tells(f, e, &label, told))
    } else {
        title
    };
    let title = place.inks(s, title, LINE_ONE);
    // The equalizer has only a title and an info button beside its list.
    let compact = e.name == "Equalizer" && of.choice_width.is_none();
    let mut words = col()
        .key("pref-words")
        .grow(1.)
        .flex_basis(if compact { 0. } else { 200. })
        .min_w(0.)
        .shrink()
        .child(title.key("pref-title"));
    let detail = if let Some(first) = waits {
        Some(row().w_full().child(needs(f, e.name, first)))
    } else if !said.is_empty() {
        let line = marked(&said, look, look.ink2, mark, false).mt(2.);
        let line = if said.contains('%') {
            crate::ui::figures::in_line(line, &said)
        } else {
            line
        };
        let line = place.inks(s, line, LINE_TWO);
        let said = if of.turns {
            let line = crate::ui::motion::answers(line.key(&*said), f.still);
            col().w_full().mount_whole().child(line)
        } else {
            line
        };
        Some(said)
    } else {
        None
    };
    // A prerequisite can replace the summary, never the privacy disclosure.
    if let Some(detail) = detail {
        words = words.child(
            if e.sent {
                row()
                    .w_full()
                    .flex_wrap()
                    .gap(6.)
                    .child(detail.shrink())
                    .child(tells(f, e, &label, told))
            } else {
                detail
            }
            .key("pref-said"),
        );
    }
    if let Some(more) = more {
        let more = told.then(|| marked(&more, look, look.ink2, mark, false).pt(4.));
        let more = col()
            .key(format!("told-{}", e.name))
            .w_full()
            .children(more);
        words = words.child(crate::ui::motion::opens(more, told, f.still));
    }
    // A question comes in where the setting's words were.
    if of.warns == Some(true) {
        let words_in = words.key(format!("asks-{}", e.name));
        words = crate::ui::motion::answers(words_in, f.still);
    }
    let turns = of.turns;
    let controls = (!of.controls.is_empty()).then(|| {
        let holds = row().key("pref-holds");
        let holds = if turns { holds.mount_whole() } else { holds };
        holds
            .shrink()
            .flex_wrap()
            .min_w(0.)
            .min_h(30.)
            .center_y()
            .justify_end()
            .gap(10.)
            .children(
                of.controls
                    .into_iter()
                    .map(|control| {
                        [&said, asked.as_deref().unwrap_or_default(), &of.about]
                            .into_iter()
                            .fold(control, El::append_control_description)
                    })
                    .map(|control| {
                        if turns {
                            crate::ui::motion::answers(control, f.still)
                        } else {
                            control
                        }
                    }),
            )
    });
    let controls = controls.map(|all| place.inks(s, all, LINE_TWO));
    let top = row()
        .key("pref-top")
        .w_full()
        .flex_wrap()
        .center_y()
        .justify_end()
        .gap(16.)
        .child(words)
        .children(controls);
    let left = if place.hangs { HANGS } else { INSET };
    let mut whole = col()
        .key(row_key(e.name))
        .w_full()
        .justify_center()
        .min_h(LEAST)
        .py(12.)
        .pl(left)
        .pr(INSET)
        .radius(PANEL);
    if s.preferences.landed == Some(e.name) {
        // A disabled control cannot take the next key. Read the reason
        // on the row, with its help and prerequisite in the tab order.
        let safe = of.safe.filter(|_| f.needs.is_none());
        if safe.is_none() {
            whole = whole
                .role("group")
                .label(&label)
                .description(f.needs.unwrap_or(&said));
        }
        whole = sent_to(s, whole, e.name, safe);
    }
    if let Some(on) = of.warns {
        let amber = Color::srgb(if s.theme.dark { 0xe9985d } else { 0xb45a12 });
        let (edge, ground) = match look.edge {
            Some(edge) => (edge, Color::TRANSPARENT),
            None => (amber, amber.alpha(0.09)),
        };
        let line = el()
            .pin(Some(0.), Some(PANEL), None, Some(PANEL))
            .w(3.)
            .radius(1.5)
            .fill(edge);
        let warning = el()
            .pin(Some(0.), Some(0.), Some(0.), Some(0.))
            .radius(PANEL)
            .fill(ground)
            .inert()
            .a11y_hidden()
            .child(line);
        whole = whole.child(crate::ui::motion::lit(warning, on, f.still));
    }
    let name = e.name;
    match f.side {
        // The eye has a long way from the words to the control.
        Side::Alone => {
            let ground = el()
                .pin(Some(0.), Some(0.), Some(0.), Some(0.))
                .radius(PANEL)
                .fill(Color::TRANSPARENT)
                .group_fill(look.hover)
                .a11y_hidden();
            whole = whole.hover_group().child(ground);
        }
        Side::Answer if asked.is_some() => {
            whole = whole
                .on_hover_change(move |s: &mut State, over, tx| aside::rest(s, name, over, tx))
                .on_focus_within_change(move |s: &mut State, within, _| {
                    if within {
                        aside::ask(s, name);
                    }
                });
        }
        _ => {}
    }
    if place.line {
        whole = whole.child(
            el().pin(Some(left), Some(0.), Some(INSET), None)
                .h(1.)
                .fill(look.hair)
                .a11y_hidden(),
        );
    }
    let open = !of.below.is_empty();
    let below = of.below.into_iter().map(|part| part.mt(10.));
    let below = col()
        .key(format!("under-{}", e.name))
        .w_full()
        .children(below);
    let whole = whole
        .child(top)
        .child(crate::ui::motion::opens(below, open, f.still));
    match of.part {
        Some(part) => whole.hover_group_shared(part),
        None => whole,
    }
}

/// The row somebody was sent to: marked, and with the focus on this control of
/// it, or on the row where none of them is safe.
fn sent_to(s: &State, row: El, name: &'static str, safe: Option<String>) -> El {
    let look = &s.look;
    let row = if safe.is_none() {
        crate::ui::tokens::ring(look, row, true).focusable(true)
    } else {
        row
    };
    let safe = safe.unwrap_or_else(|| row_key(name));
    let mark = super::frame::tint(s).mark;
    let stroke = el()
        .pin(Some(0.), Some(PANEL), None, Some(PANEL))
        .key("pref-landed")
        .w(4.)
        .radius(2.)
        .fill(mark)
        .a11y_hidden()
        .on_mount(move |s: &mut State, tx| {
            tx.focus_when_shown(safe.as_str(), true);
            s.preferences.aim_at(Aim::Row(name));
            tx.live_only();
            tx.request_poll();
        });
    let ground = if look.edge.is_some() {
        look.ground
    } else {
        mark.alpha(0.14)
    };
    row.fill(ground).border(1., mark).child(stroke)
}

/// Shows the rest of what there is to say about a row, under its words.
fn tells(f: &Form<'_>, e: &Entry, label: &str, told: bool) -> El {
    let (look, name) = (f.look, e.name);
    let key = format!("pref-more-{name}");
    let sent = f.tr("What's sent");
    let word = if e.sent {
        format!("{sent}: {label}")
    } else {
        tr!("More about {}", label)
    };
    let base = target(look, Say::new(&key, &word), false)
        .expanded(told)
        .on_press(move |s: &mut State| {
            let told = &mut s.preferences.told;
            if !told.remove(name) {
                told.insert(name);
            }
        });
    if e.sent {
        let line = Span::new(0, sent.len()).underline(look.field_edge);
        let words = text(&sent)
            .font(Type::Text.style())
            .color(look.ink)
            .spans([line]);
        return base.min_h(24.).my(-3.).radius(4.).child(words);
    }
    let ink = if told { look.ink } else { look.ink2 };
    base.size(24., 24.)
        .my(-2.)
        .shrink_by(0.)
        .radius(12.)
        .hover_fill(look.hover)
        .help(word)
        .child(Glyph::Info.el(16., ink))
}

/// Text with what was searched for in it.
fn marked(said: &str, look: &Look, ink: Color, needle: Option<&Query>, title: bool) -> El {
    let style = if title {
        Type::SettingTitle
    } else {
        Type::Text
    };
    let base = parts::words(said, style, ink);
    let ranges = needle.map(|n| n.ranges(said)).unwrap_or_default();
    if ranges.is_empty() {
        return base;
    }
    let spans = ranges
        .into_iter()
        .map(|range| {
            let span = Span::new(range.start, range.end);
            if title {
                span.bg(look.tone_hover, 1.)
            } else {
                span.weight(600.).color(look.ink)
            }
        })
        .collect::<Vec<_>>();
    text(said)
        .font(style.style())
        .color(ink)
        .spans(spans)
        .w_full()
        .wrap()
}

/// A setting that was found, and what stands where its control would be.
struct Found<'a> {
    tab: Tab,
    needle: &'a Query,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Match {
    Exact,
    Section,
    Label,
    Other,
    Editing,
}

struct Rows(Vec<(&'static Entry, Match)>);

impl Rows {
    fn hits(&self) -> usize {
        self.0
            .iter()
            .take_while(|(_, hit)| *hit != Match::Editing)
            .count()
    }

    fn best(&self) -> Match {
        self.0.first().map_or(Match::Editing, |(_, hit)| *hit)
    }

    fn first(&self) -> Option<&'static str> {
        self.0
            .first()
            .filter(|(_, hit)| *hit != Match::Editing)
            .map(|(e, _)| e.name)
    }
}

/// The settings of a section that a search finds. A section whose own name
/// fits is there with all of them.
fn find(f: &Form<'_>, section: &'static Section, needle: &Query) -> Rows {
    let s = f.s;
    let f = &Form { reads: true, ..*f };
    let title = s.tr(section.name);
    let whole = needle.matches(&[&title]);
    let hit = |e: &'static Entry, label: &str, group: &str| {
        let said = s.tr(e.text);
        let [question, answer] = e.asked(s).unwrap_or_default().map(|line| s.tr(line));
        let more = s.tr(e.more);
        // A query can span the heading, the explanation and a choice.
        // Only ask the control for its choices if the words alone miss.
        needle.matches_with(
            &[
                label, e.name, e.words, &title, group, e.under, &said, &question, &answer, &more,
            ],
            || {
                if e.name == table::LICENCES {
                    return Default::default();
                }
                let row = rows::row(f, e);
                [row.answers, row.text.unwrap_or_default()]
            },
        )
    };
    let mut entries = Vec::new();
    for group in section.groups {
        let name = s.tr(group.name);
        for e in group.rows.iter().filter(|e| e.available(s)) {
            let label = e.label(s);
            let rank = if needle.is(&label) {
                Match::Exact
            } else if whole {
                Match::Section
            } else if needle.matches(&[&label]) {
                Match::Label
            } else if hit(e, &label, &name) {
                Match::Other
            } else if super::editor::edits(s, e.name) {
                Match::Editing
            } else {
                continue;
            };
            entries.push((e, rank));
        }
    }
    entries.sort_by_key(|(_, rank)| *rank);
    Rows(entries)
}

fn results(f: &Form<'_>, found: Vec<(&'static Section, Rows)>, needle: &Query) -> El {
    let (s, look) = (f.s, f.look);
    let mut body = col()
        .key("preferences-results")
        .on_mount(|s: &mut State, tx| arrive(s, None, tx));
    let mut first = true;
    if found.iter().all(|(_, rows)| rows.hits() == 0) {
        let title = s.tr("No matches");
        let help = s.tr("Check the spelling, or try a word for what the setting does.");
        let none = col()
            .key("preferences-none")
            .w_full()
            .gap(8.)
            .pb(8.)
            .child(parts::words(&title, Type::Empty, look.ink).role("heading"))
            .child(parts::words(&help, Type::Text, look.ink2));
        body = body.child(none);
        first = false;
    }
    for (section, Rows(entries)) in found {
        if entries.is_empty() {
            continue;
        }
        let (tab, name) = (section.tab, s.tr(section.name));
        let key = format!("preferences-open-{}", tab as usize);
        // Its name leads to all of the section.
        let head = target(look, Say::new(&key, &name), false)
            .role("link")
            .radius(4.)
            .gap(4.)
            .child(parts::say(&name, Type::SettingGroup, look.ink))
            .child(Glyph::Right.el(16., look.ink2))
            .on_press(move |s: &mut State| jump(s, tab));
        let head = row()
            .key(section_key(tab))
            .role("heading")
            .pt(if first { 0. } else { 26. })
            .pb(10.)
            .child(head);
        first = false;
        let of = Found {
            tab: section.tab,
            needle,
        };
        let rows = entries.iter().enumerate().map(|(i, (e, _))| {
            let place = Place {
                line: i > 0,
                ..Place::default()
            };
            setting(f, e, place, Some(&of))
        });
        let panel = panel(s).key(format!("preferences-found-{}", tab as usize));
        body = body.child(head);
        if entries.iter().any(|(e, _)| e.name == "Updates") {
            body = body.child(about::version(f).px(INSET).pb(16.));
        }
        body = body.child(panel.children(rows));
    }
    let query = s.preferences.search.text.trim();
    let label = tr!("Search music for “{}”", query);
    let say = Say::new("preferences-search-music", &label);
    body.child(
        row().pt(26.).child(
            pill(look, say, false, Some(Glyph::Search))
                .shrink()
                .min_w(0.)
                .on_press(|s: &mut State| {
                    // This ends the search here, also for the way back.
                    let text = s.preferences.search.text.trim().to_owned();
                    found_enough(s);
                    s.scene.at_top();
                    crate::search::search(s, text);
                }),
        ),
    )
}
