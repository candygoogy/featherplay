//! What the account's row in the sidebar opens, and the question before a
//! person is signed out.

use rune::{Align, El, Side, col, row};

use super::page::{self, Act, People};
use super::{people, revision};
use crate::State;
use crate::ui::motion;
use crate::ui::parts::choice::{self, Turn};
use crate::ui::parts::menu::{self, Row as Item};
use crate::ui::parts::pop::Entry;
use crate::ui::parts::{Glyph, Say, dialog, words};
use crate::ui::tokens::Type;

/// Who is signed in, as the row and the question name them.
pub(crate) fn who(people: &People) -> Option<&str> {
    let mut list = people.list.iter();
    let person = list.find(|p| p.active)?;
    Some(person.name.trim())
}

pub(super) fn menu(s: &State) -> El {
    const PHOTO: f32 = 32.;
    let look = &s.look;
    let revision = revision(s);
    let people = people(s);
    let label = s.tr("Account");
    let mut panel = menu::menu(look, "account-menu", &label, "account", menu::PANEL)
        .modal(true, |s: &mut State| s.post().send(super::close_menu))
        .modal_wheel_outside(true)
        .anchored_fit("account", Side::Top, Align::Start, 4.);
    for person in &people.list {
        let key = format!("account-menu-{}", person.id);
        let face = || page::face(s, person.name.trim(), person.photo.as_deref(), PHOTO);
        let of = Item {
            face: Some(&face),
            small: &person.detail,
            chosen: Some(person.active),
            ..Item::default()
        };
        let item = menu::item(look, Say::new(&key, person.name.trim()), of).min_h(50.);
        panel = panel.child(page::on(item, revision, Act::Pick(person.id.clone())));
    }
    // Centre each command's glyph under the portraits so its words line up too.
    let command = |key: &str, name: &str, glyph: Glyph, act| {
        let face = || {
            row()
                .size(PHOTO, 20.)
                .center()
                .child(glyph.el(20., look.ink2))
        };
        let of = Item {
            face: Some(&face),
            ..Item::default()
        };
        page::on(menu::item(look, Say::new(key, name), of), revision, act)
    };
    if people.list.is_empty() {
        panel = panel.child(if people.loading {
            crate::ui::motion::waiting(
                menu::sub(look, &s.tr("Loading accounts…"))
                    .role("status")
                    .key("account-loading"),
            )
        } else {
            command(
                "account-menu-refresh",
                &s.tr("Refresh accounts"),
                Glyph::Refresh,
                Act::Refresh,
            )
        });
    }
    panel = panel
        .child(menu::line(look))
        .child(command(
            "account-menu-switch",
            &s.tr("Switch Google account"),
            Glyph::SwitchAccount,
            Act::Switch,
        ))
        .child(command(
            "account-menu-out",
            &s.tr("Sign out"),
            Glyph::SignOut,
            Act::AskOut,
        ));
    let panel = crate::frosted::Surface::Menu.apply(s, menu::scrolling(panel));
    motion::pop(panel, s.wheel.reduced.get())
}

pub(crate) fn question(s: &State, window: f32) -> El {
    let people = people(s);
    let name = who(&people);
    let on = people.list.iter().find(|p| p.active);
    let photo = on.and_then(|p| p.photo.as_deref());
    let revision = revision(s);
    let title = s.tr("Sign out?");
    let (stay, out) = (s.tr(/* tr */ "Stay signed in"), s.tr("Sign out"));
    let line = s.tr("This removes the saved sign-in for all featherplay profiles on this PC. It clears the library cache and local podcast progress for this login.");
    let stays = s.tr("Last.fm and ListenBrainz stay connected if you use them.");
    let on = |answer: El, act: Act| {
        answer.on_entry(move |s, tx| super::act(s, tx, revision, act.clone()))
    };
    let answers = dialog::answers(
        dialog::wide(window) - 2. * dialog::PAD,
        [
            (
                &stay,
                on(
                    dialog::answer(s, "account-cancel-out", &stay, false).autofocus(),
                    Act::Stay,
                ),
            ),
            (
                &out,
                on(
                    dialog::answer(s, "account-confirm-out", &out, true),
                    Act::Out,
                ),
            ),
        ],
    );
    let face = page::face(s, name.unwrap_or("?"), photo, 56.);
    let says = [
        dialog::head(s, face, &title, name),
        col()
            .w_full()
            .gap(8.)
            .children([&line, &stays].map(|l| words(l, Type::Text, s.look.ink2))),
        clearing(s, revision),
    ];
    dialog::question(s, "account-out-panel", &title, window, says, answers)
}

/// What a sign-out may take along, off until chosen.
fn clearing(s: &State, revision: u64) -> El {
    const KEY: &str = "account-clear";
    let name = s.tr("Also stop playback and clear the queue, pins, playlist folders, listening stats, unfinished imports and old logs for every account used here");
    let on = s.account.clear;
    let switch = choice::switch(&s.look, Say::new(KEY, &name), Turn::of(s, KEY, on));
    let label = words(&name, Type::Text, s.look.ink).grow(1.).min_w(0.);
    row()
        .w_full()
        .gap(16.)
        .center_y()
        .child(label)
        .child(page::on(switch, revision, Act::Clear(!on)))
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn account_names_and_commands_share_one_column() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-home-returning", true).unwrap();
    s.account.shown = Some("menu".into());
    let mut rt = crate::browse::tests::still(s, (1100., 600.));
    rt.update(|_, tx| tx.focus("account", true));
    rt.frame(0.);
    crate::probe::press(&mut rt, rune::Key::Enter);
    rt.settle_all();
    let [x, _, w, _] = rt.presented("account-menu").unwrap().0;
    assert_eq!(w, 296.);
    let all = rt.elements();
    for label in [
        "Maren Holt",
        "@marenholt",
        "Harbour Kitchen",
        "Maren, tapes",
        "Switch Google account",
        "Sign out",
    ] {
        let line = all
            .iter()
            .find(|e| e.path.contains("account-menu") && e.text.as_deref() == Some(label))
            .unwrap();
        assert_eq!(line.rect[0], x + 62., "{label}");
        assert!(!line.text_cut, "{label}");
    }
    assert_eq!(rt.presented_focus_key(), Some("account-menu-maren-holt"));
    crate::probe::press(&mut rt, rune::Key::Text("s".into()));
    assert_eq!(rt.presented_focus_key(), Some("account-menu-switch"));
    crate::probe::menu_wraps(&mut rt, "account-menu-maren-holt", "account-menu-out");
    crate::probe::press(&mut rt, rune::Key::Down);
    assert_eq!(
        rt.presented_focus_key(),
        Some("account-menu-harbour-kitchen")
    );
    rt.update(|s, _| s.account.shown = Some("account".into()));
    rt.frame(0.);
    rt.settle_all();
    assert!(rt.presented("account-menu-harbour-kitchen").is_none());
    assert_eq!(rt.presented_focus_key(), Some("account-menu"));
    crate::probe::press(&mut rt, rune::Key::Enter);
    assert!(rt.state.account.menu);
    crate::probe::press(&mut rt, rune::Key::Down);
    assert_eq!(rt.presented_focus_key(), Some("account-menu-maren-holt"));
    crate::probe::press(&mut rt, rune::Key::Escape);
    rt.settle_all();
    assert!(rt.presented("account-menu").is_none());
    assert_eq!(rt.presented_focus_key(), Some("account"));
}
