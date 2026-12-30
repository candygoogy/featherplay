//! Home for who has no account here: what plays without one, and one offer to
//! bring a library.

use rune::{El, Tx, col, row};

use super::quiet;
use crate::State;
use crate::account::{Kind, sleeve};
use crate::ui::motion;
use crate::ui::parts::{Say, felt, say, target, words};
use crate::ui::tokens::{Type, height, radius, space};
use featherplay_controller::catalog::Source;

pub(super) const SIDE: f32 = 200.;
pub(super) const GAP: f32 = 40.;
/// Its place under the title and the line, beside the first shelf.
pub(super) const TOP: f32 = height::PAGE_TITLE + space::PAGE_GAP + 24. + 32.;

/// Nobody is signed in, and that is known.
pub(super) fn shown(s: &State) -> bool {
    !s.signed_in && (cfg!(feature = "probe") || matches!(&*s.source(), Source::SignedOut(_)))
}

fn offered(s: &State) -> bool {
    shown(s) && !s.home.later
}

/// What the offer leaves of the page's width, where it stands beside it.
pub(super) fn beside(s: &State, width: f32) -> Option<f32> {
    (offered(s) && width >= 640.).then_some(width - SIDE - GAP)
}

pub(super) fn head(s: &State, narrow: bool) -> El {
    let look = &s.look;
    let title = s.tr(/* tr */ "Start with a song");
    let line = s.tr(/* tr */ "Everything here plays without an account.");
    let name = words(&title, Type::PageTitle, look.ink)
        .role("heading")
        .label(&title);
    let base = col()
        .w_full()
        .child(name)
        .child(words(&line, Type::Text, look.ink2).pt(space::PAGE_GAP));
    if !narrow {
        return base;
    }
    let still = s.wheel.reduced.get();
    let offer = offered(s).then(|| motion::pane(compact(s), still));
    let place = col().key("home-prompt").w_full().children(offer);
    base.child(motion::opens(place, offered(s), still))
}

fn compact(s: &State) -> El {
    let look = &s.look;
    let lines = col()
        .grow(1.)
        .min_w(0.)
        .child(words(
            &s.tr("Bring your library"),
            Type::PanelHead,
            look.ink,
        ))
        .child(words(
            &s.tr(/* tr */ "Likes, playlists and albums"),
            Type::SecondLine,
            look.ink2,
        ));
    row()
        .key("home-offer")
        .mt(16.)
        .w_full()
        .px(14.)
        .py(14.)
        .gap(14.)
        .center_y()
        .radius(radius::SURFACE)
        .fill(look.raised)
        .child(lines)
        .child(actions(s).shrink_by(0.))
}

/// The offer beside the shelves.
pub(super) fn offer(s: &State) -> El {
    let look = &s.look;
    let title = s.tr("Bring your library");
    let side = (SIDE - 8.) * 0.5;
    let two = |a, b| {
        row()
            .gap(8.)
            .child(sleeve(s, a, side))
            .child(sleeve(s, b, side))
    };
    let shape = col()
        .gap(8.)
        .a11y_hidden()
        .inert()
        .child(two(Kind::Liked, Kind::Playlists))
        .child(two(Kind::Albums, Kind::Artists));
    let line = s.tr(
        /* tr */ "Your likes, playlists and albums, from your music account.",
    );
    col()
        .key("home-offer")
        .w(SIDE)
        .role("region")
        .label(&title)
        .child(
            say(&title, Type::Section, look.ink)
                .role("heading")
                .label(&title),
        )
        .child(shape.mt(12.))
        .child(words(&line, Type::Text, look.ink2).pt(16.))
        .child(actions(s).pt(16.))
}

fn actions(s: &State) -> El {
    let look = &s.look;
    let later = s.tr(/* tr */ "Not now");
    let not_now = felt(
        target(look, Say::new("home-offer-later", &later), false),
        0.97,
    )
    .h(crate::ui::tokens::height::TAB)
    .px(14.)
    .radius(16.)
    .hover_fill(look.hover)
    .child(say(&later, Type::Button, look.ink2).group_color(look.ink));
    row()
        .flex_wrap()
        .gap(4.)
        .child(quiet::sign_in(s, "home-offer-sign-in"))
        .child(not_now.on_press(|s: &mut State, tx: &mut Tx| {
            s.home.later = true;
            s.tell(s.tr(/* tr */ "You can sign in from the sidebar any time"));
            let back = if s.class() == crate::ui::size::Class::Narrow {
                "sidebar"
            } else {
                "account"
            };
            tx.focus(back, tx.focus_visible());
        }))
}

#[cfg(all(test, feature = "probe"))]
mod tests {
    use rune::{Runtime, tooling::HeadlessScopeGuard};

    use super::super::quiet::tests::{click, says, window};
    use crate::State;

    fn wide(rt: &Runtime<State>) -> f32 {
        rt.presented("shelf-0").unwrap().0[2]
    }

    #[test]
    fn putting_off_the_offer_with_the_sidebar_closed_leaves_a_visible_way_back() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = window("still-home", |s| s.signed_in = false);
        rt.set_viewport(crate::ui::size::LEAST, 1.);
        rt.frame(0.25);
        click(&mut rt, "home-offer-later");
        rt.frame(0.25);
        assert!(rt.presented("home-offer-sign-in").is_none());
        assert_eq!(rt.presented_focus_key(), Some("sidebar"));
    }

    /// The shelves are there without an account, with one offer beside them.
    /// Put off, it goes, the shelves take its place, and the way in stays.
    #[test]
    fn home_without_an_account_plays_and_makes_one_offer_that_can_be_put_off() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = window("still-home", |s| s.signed_in = false);
        assert_eq!(says(&rt, "Start with a song"), 1);
        assert_eq!(says(&rt, "Bring your library"), 1);
        assert!(rt.presented("home-offer-sign-in").is_some());
        rt.frame(0.02);
        let narrow = wide(&rt);
        click(&mut rt, "home-offer-later");
        // It fades out.
        rt.frame(0.3);
        rt.frame(0.02);
        assert_eq!(says(&rt, "Bring your library"), 0);
        assert_eq!(says(&rt, "Start with a song"), 1);
        assert!(wide(&rt) > narrow, "the shelves stay narrow");
        let focus = rt.elements().into_iter().find(|e| e.focused);
        assert_eq!(focus.and_then(|e| e.key).as_deref(), Some("account"));
        click(&mut rt, "account");
        assert_eq!(rt.state.page, crate::Page::Account);
    }
}
