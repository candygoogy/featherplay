//! Frosted glass. The player bar has it, and gives it to what stays open or
//! covers the page: Up next, a dialog, the drawer, the search's list. `one`
//! picks which. Two that lie close together are both blurred again in every
//! frame, so only a menu, which is soon gone, has a blur besides: a bar that
//! changed with every menu would be noticed. Whatever gives the glass away
//! becomes solid over it, in the same colour, and only then stops blurring.
//! `table` has what each of them looks like.
//! Floating windows need a material supplied by the desktop instead,
//! confirmed separately for each window.
use std::cell::{Cell, RefCell};

use featherplay_store::Renderer;
#[cfg(not(feature = "probe"))]
use rune::WindowBackdrop;
use rune::el::ElFlags;
use rune::{Color, Cx, El, Live, RenderTier, Tx};

use crate::ui::motion::{self, Glides, Swell, Tick, speed};
use crate::ui::parts::dropdown;
use crate::{State, ui::Theme};

mod soft;
pub(crate) use soft::plain;
mod table;
pub(crate) use table::{Surface, window};

/// The one that has it when nobody asks for it.
const BAR: &str = "player-bar";
/// The search's list, and the part of the window it is built in. That is kept
/// apart, so it is built after `one`, which has to be told of it.
const LIST: &str = "search-panel";
const ROOM: &str = "search-room";
/// How much of the song's light lies over the bar's glass. On the solid bar it
/// is all there is to see.
const LIGHT: f32 = 0.75;
/// Up next has one live fill instead of the bar's picture.
const PANEL: f32 = 0.85;

/// Which surface has the glass, from one view to the next, and how far each
/// one is on its way from it or to it.
#[derive(Default)]
pub(crate) struct Front {
    pub(crate) dropdown: dropdown::Active,
    pub(crate) spent: Cell<Option<dropdown::Spent>>,
    keys: RefCell<Vec<String>>,
    /// What this view opened for a moment.
    brief: RefCell<Vec<String>>,
    hands: RefCell<Vec<Hand>>,
    /// While the light changes, stand in for the blurred page with its
    /// resting ground. Updating the picture invalidates Rune's blur cache.
    paper: Cell<Swell>,
    /// What comes and goes over the page, solid or glass.
    softs: RefCell<Vec<soft::Soft>>,
    light: RefCell<Option<Live<f32>>>,
}

impl Front {
    /// When a resize restores the saved panel, give both surfaces their
    /// final fill in `hold`. Only a user toggle should fade between them.
    pub(crate) fn restore_queue(&self) {
        self.hands
            .borrow_mut()
            .retain(|hand| hand.key != BAR && !follows(&hand.key));
    }
}

/// One surface that can be glass.
struct Hand {
    key: String,
    /// Its solid colour.
    solid: Color,
    /// The blurred page's ground, before the live tint.
    paper: Color,
    /// How far that lies over the glass: 1 is solid.
    cover: Swell,
    fill: Live<Color>,
    /// Whether the last view gave it a blur, and had it at all.
    blurs: Cell<bool>,
    there: Cell<bool>,
}

impl Hand {
    fn paused(&self, paper: Swell) -> bool {
        paper.value() == 1. && (self.key == BAR || follows(&self.key))
    }

    fn draw(&self, paper: Swell) {
        let under = if self.blurs.get() { paper.value() } else { 1. };
        let fill = if self.key == BAR {
            // The light itself is a picture laid over this.
            self.paper.alpha(under)
        } else if follows(&self.key) && self.cover.value() < 1. {
            // Fold both layers into the one live fill. Only what lies
            // behind the tint changes as the blur goes away and returns.
            let tint = PANEL + (1. - PANEL) * self.cover.value();
            if under == 0. {
                self.solid.alpha(tint)
            } else {
                let alpha = tint + (1. - tint) * under;
                crate::ui::look::laid(self.paper, self.solid.alpha(tint / alpha)).alpha(alpha)
            }
        } else if self.key == LIST && self.blurs.get() {
            // The editor sits over the transparent title bar, the rows over
            // the page. Tint both like one window over the desktop material.
            let tint = window(false, self.solid.luminance() < 0.18);
            self.solid.alpha(tint + (1. - tint) * self.cover.value())
        } else if self.blurs.get() {
            self.solid.alpha(self.cover.value())
        } else {
            self.solid
        };
        self.fill.set(fill);
    }
}

fn available<S: 'static>(cx: &Cx<S>, t: &Theme) -> bool {
    !t.high_contrast
        && cx.render_tier() == Some(RenderTier::HardwareGpu)
        && !cx.system_reduced_transparency()
        && cx.system_contrast().is_none()
}

/// Resolve once per view, before building any of the sheets.
pub(crate) fn begin(s: &State, cx: &Cx<State>) {
    dropdown::begin(s);
    s.front.brief.borrow_mut().clear();
    s.frosted.set(
        s.settings.frosted_glass
            && s.settings.renderer == Renderer::Gpu
            && available(cx, &s.theme)
            && cx.blur_allowed(),
    );
}

impl Surface {
    /// Glass, if it is to be had, for a surface that is finished and solid.
    /// `one` decides later whether it keeps it.
    pub(crate) fn apply(self, s: &State, panel: El) -> El {
        debug_assert!(panel.key_ref().is_some());
        if !s.frosted.get() || s.look.edge.is_some() {
            return panel;
        }
        let key = panel.key_ref().unwrap_or_default();
        if self.brief(key) {
            s.front.brief.borrow_mut().push(key.to_owned());
        }
        // The matrix belongs to the view, but a song can change without
        // another view. Leave its tint to the live fill or light above it.
        let (base, tint) = match self {
            Self::Bar { lit: true } => (s.look.bar, LIGHT),
            Self::Panel if follows(key) => (s.look.panel(s.look.bar), PANEL),
            _ => (panel.vis.fill, 0.),
        };
        let glass = self.glass(&s.look, s.theme.dark, base, tint);
        let panel = if tint > 0. {
            panel.fill(glass.over(s.look.ground))
        } else {
            panel
        };
        // The shadow must not lie under what can be seen through.
        panel.backdrop_blur(glass.blur()).shadow_outside()
    }

    /// Whether it is small and soon gone. What is under one of these keeps its
    /// own glass for that time, or a menu would change the whole bar.
    fn brief(self, key: &str) -> bool {
        match self {
            Self::Menu => !matches!(key, LIST | "playlist-selection"),
            Self::Panel => key == "bar-popup-ground",
            _ => false,
        }
    }
}

/// The solid colour of Up next and the row lifted out of it.
pub(crate) fn lifted(s: &State) -> Color {
    s.look.panel(crate::controls::tone(s))
}

/// Up next follows the bar. The menu above it keeps its own surface,
/// including while the glass changes hands.
fn follows(key: &str) -> bool {
    key == "queue-ground"
}

/// Keep Up next in step with the bar between views.
pub(crate) fn follow(s: &State) {
    let mut hands = s.front.hands.borrow_mut();
    for hand in hands.iter_mut().filter(|hand| follows(&hand.key)) {
        hand.solid = lifted(s);
        hand.draw(s.front.paper.get());
    }
}

/// How much of the song's light there is on the bar.
pub(crate) fn light(s: &State) -> Live<f32> {
    let mut light = s.front.light.borrow_mut();
    light.get_or_insert_with(|| Live::new(1.)).clone()
}

/// The bar gives up its glass when it becomes part of the song page.
fn settled(s: &State, key: &str) -> bool {
    if key == BAR {
        !s.scene.song_there()
    } else {
        !follows(key) || !s.scene.bar_turns()
    }
}

/// Leave the glass to Up next while it is there, else to what was opened last,
/// else to the bar, and besides to the menu on top. The others are solid, or
/// on their way there, whatever they are and wherever they were built.
pub(crate) fn one(s: &State, mut root: El) -> El {
    if !s.frosted.get() {
        s.front.paper.set(Swell::default());
        s.front.keys.take();
        s.front.hands.borrow_mut().clear();
        light(s).set(1.);
        // What has its colour from the bar follows it all the same.
        each(&mut root, Place::default(), &mut |el, _| {
            if el.key_ref().is_some_and(follows) {
                hold(s, el, false);
            }
        });
        soft::keep(&mut s.front.softs.borrow_mut(), &mut root);
        return dropdown::keep(s, root);
    }
    // Where each is drawn, which for a portal is where its layer lies.
    let mut shown: Vec<(usize, usize, String)> = Vec::new();
    let (mut away, mut layers) = (Vec::new(), Vec::new());
    let mut n = 0;
    each(&mut root, Place::default(), &mut |el, place| {
        n += 1;
        let cold = el.cold.get().and_then(|c| c.portal.as_deref());
        if let Some(layer) = cold.and_then(|p| p.overlay_target.as_ref()) {
            layers.push((layer.name().to_owned(), n));
        }
        // One that is closing has given it back already.
        if blurs(el) && !place.leaves && el.vis.opacity > 0. {
            let key = el.key_ref().unwrap_or_default().to_owned();
            if let Some(layer) = place.layer {
                away.push((shown.len(), layer.to_owned()));
            }
            shown.push((n, n, key));
        } else if el.key_ref() == Some(ROOM) && crate::search::visible(s) {
            shown.push((n, n, LIST.to_owned()));
        }
    });
    for (i, layer) in away {
        shown[i].0 = layers
            .iter()
            .rfind(|(name, _)| *name == layer)
            .map_or(usize::MAX, |(_, at)| *at);
    }
    let rank = |key: &str| match key {
        BAR => 0,
        "queue-ground" => 2,
        _ => 1,
    };
    let brief = s.front.brief.borrow();
    let soon_gone = |key: &String| brief.contains(key);
    let first = |soon: bool| {
        let of = shown.iter().filter(|(_, _, key)| soon_gone(key) == soon);
        let first = of.max_by_key(|(at, n, key)| (rank(key), *at, *n));
        first.map(|(_, _, key)| key.clone())
    };
    let front: Vec<_> = [false, true].into_iter().filter_map(first).collect();
    drop(brief);
    let list = shown.iter().any(|(.., key)| key == LIST);
    for hand in s.front.hands.borrow().iter() {
        hand.there.set(list && hand.key == LIST);
    }
    each(&mut root, Place::default(), &mut |el, _| {
        if blurs(el) {
            let has = front.iter().any(|key| el.key_ref() == Some(key));
            hold(s, el, has);
        }
    });
    s.front.keys.replace(front);
    s.front.hands.borrow_mut().retain(|hand| hand.there.get());
    soft::keep(&mut s.front.softs.borrow_mut(), &mut root);
    dropdown::keep(s, root)
}

/// What `one` does with a surface, for the one that is built after it.
pub(crate) fn late(s: &State, mut el: El) -> El {
    if s.frosted.get() && blurs(&el) {
        let keys = s.front.keys.borrow();
        let has = keys.iter().any(|key| el.key_ref() == Some(key));
        hold(s, &mut el, has);
    }
    el
}

/// Draw one as far as it is on its way, `has` says where to.
fn hold(s: &State, el: &mut El, has: bool) {
    let key = el.key_ref().unwrap_or_default().to_owned();
    let solid = if follows(&key) {
        lifted(s)
    } else {
        el.vis.fill.alpha(1.)
    };
    let mut hands = s.front.hands.borrow_mut();
    let at = hands.iter().position(|hand| hand.key == key);
    let at = at.unwrap_or_else(|| {
        // While the scrim darkens, uncover the glass under a solid dialog.
        let has = has && settled(s, &key) && motion::glides(el) != Some(Glides::Dialog);
        hands.push(Hand {
            key: key.clone(),
            solid,
            paper: el.vis.fill,
            cover: if has {
                Swell::default()
            } else {
                Swell::there()
            },
            fill: Live::new(solid),
            blurs: Cell::new(false),
            there: Cell::new(true),
        });
        hands.len() - 1
    });
    let hand = &mut hands[at];
    hand.solid = solid;
    hand.paper = el.vis.fill;
    hand.there.set(true);
    let paper = s.front.paper.get();
    let blurs =
        blurs(el) && !hand.paused(paper) && (hand.cover.value() < 1. || has && settled(s, &key));
    hand.blurs.set(blurs);
    hand.draw(paper);
    if key == BAR {
        light(s).set(LIGHT + (1. - LIGHT) * hand.cover.value());
    }
    let ground = std::mem::replace(el, rune::el());
    let ground = if blurs {
        ground
    } else {
        ground.backdrop_blur(0.)
    };
    *el = motion::filled(ground, &hand.fill);
}

/// Whether something that was closed is still to be seen.
pub(crate) fn leaves(s: &State) -> bool {
    dropdown::leaves(s) || s.front.softs.borrow().iter().any(soft::Soft::leaves)
}

/// Hand the glass over. True when a blur has to come or go, which takes a view.
pub(crate) fn poll(s: &State, tx: &mut Tx) -> bool {
    let (tick, reduced) = (Tick::from(&*tx), s.wheel.reduced.get());
    let keys = s.front.keys.borrow();
    let mut softs = s.front.softs.borrow_mut();
    let [mut dirty, mut moves] = soft::step(&mut softs, tick, !s.art.unseen, tx.focus_visible());
    dirty |= dropdown::poll(s, tx);
    let mut paper = s.front.paper.get();
    if s.frosted.get() {
        paper.step(s.controls.colours_move(), speed::MARK, tick, !reduced);
        moves |= paper.moving();
        s.front.paper.set(paper);
    }
    for hand in s.front.hands.borrow_mut().iter_mut() {
        if !s.frosted.get() {
            break;
        }
        let has = keys.contains(&hand.key) && settled(s, &hand.key);
        let paused = hand.paused(paper);
        if has && !paused && !hand.blurs.get() {
            // The blur comes under the solid colour first.
            dirty = true;
            continue;
        }
        hand.cover.step(!has, speed::MARK, tick, !reduced);
        moves |= hand.cover.moving();
        // Under a cover that hides it the blur can stay until the scene rests,
        // which takes a view of its own.
        let hidden = !has && !hand.cover.moving();
        let waits = hidden && !paused && s.scene.moving();
        moves |= hand.blurs.get() && waits;
        dirty |= hand.blurs.get() && (paused || hidden) && !waits;
        hand.draw(paper);
        if hand.key == BAR {
            light(s).set(LIGHT + (1. - LIGHT) * hand.cover.value());
        }
    }
    if moves {
        tx.wake_after(std::time::Duration::ZERO);
    }
    dirty
}

/// Where an element is written: in a layer that is drawn elsewhere, and in
/// something that takes no more input because it is on its way out.
#[derive(Clone, Copy, Default)]
struct Place<'a> {
    layer: Option<&'a str>,
    leaves: bool,
}

pub(crate) fn blurs(el: &El) -> bool {
    let extra = el.vis.cold.rare_extra_get();
    extra.is_some_and(|e| e.backdrop_blur > 0.)
}

/// Every element in the order it is written.
fn each(el: &mut El, place: Place, visit: &mut impl FnMut(&mut El, Place)) {
    let place = Place {
        leaves: place.leaves || el.flags.has(ElFlags::INERT),
        ..place
    };
    visit(el, place);
    for child in &mut el.children {
        each(child, place, visit);
    }
    let cold = el.cold.get().and_then(|c| c.portal.as_deref());
    if cold.is_some_and(|p| !p.portals.is_empty()) {
        for portal in &mut el.cold_mut().portal_mut().portals {
            let layer = portal.target.name().to_owned();
            let layer = Some(layer.as_str());
            each(&mut portal.content, Place { layer, ..place }, visit);
        }
    }
}

#[cfg(not(feature = "probe"))]
pub(crate) fn overlay(s: &State) -> WindowBackdrop {
    if !cfg!(windows) || !s.appearance.allows_glass() || s.theme.high_contrast {
        return WindowBackdrop::None;
    }
    popup_material(&s.settings)
}

#[cfg(not(feature = "probe"))]
fn popup_material(settings: &featherplay_store::Settings) -> WindowBackdrop {
    use featherplay_store::{Backdrop, ColourTheme};

    if settings.colour_theme != ColourTheme::Default || settings.renderer != Renderer::Gpu {
        return WindowBackdrop::None;
    }
    match settings.backdrop {
        Backdrop::Mica => WindowBackdrop::Mica,
        Backdrop::MicaAlt => WindowBackdrop::MicaAlt,
        Backdrop::Solid if settings.frosted_glass => WindowBackdrop::Acrylic,
        Backdrop::Solid => WindowBackdrop::None,
    }
}

/// Follow the confirmed material, both on a freshly created window and
/// when it appears or goes away while the window stays open.
#[cfg(not(feature = "probe"))]
pub(crate) fn corners<T: 'static>(spec: rune::OverlaySpec<T>) -> rune::OverlaySpec<T> {
    #[cfg(windows)]
    let spec = {
        use featherplay_platform::window::overlay_corners;

        let name = spec.name;
        let mut last = spec.window_backdrop;
        spec.on_created(move |_| overlay_corners(name))
            .on_frame_drawn(move |rt| {
                let material = rt.core().window_backdrop();
                if last != material {
                    last = material;
                    overlay_corners(name);
                }
            })
    };
    spec
}

/// Whether the desktop's material lies behind a window of its own.
#[cfg(not(feature = "probe"))]
pub(crate) fn active<S: 'static>(cx: &Cx<S>, t: &Theme) -> bool {
    cx.window_backdrop().is_active() && available(cx, t) && !t.themed
}

#[cfg(all(test, not(feature = "probe")))]
#[test]
fn popup_waits_for_confirmed_material_and_falls_back_on_software() {
    use featherplay_store::{Backdrop, Settings};

    let mut settings = Settings::default();
    let theme = Theme::new(&settings, true);
    let mut rt = rune::Runtime::new(
        theme,
        |t, cx| {
            let ground = if active(cx, t) {
                Color::TRANSPARENT
            } else {
                t.panel
            };
            rune::el().size(80., 32.).fill(ground)
        },
        (80., 32.),
        rune::Env::default(),
    );
    rt.set_transparent(true);
    // Inspect the resolved colours without sampling an in-flight transition.
    let fill = |rt: &mut rune::Runtime<Theme>| {
        rt.frame(0.);
        rt.settle_all();
        rt.frame(0.);
        rt.elements()[0].fill
    };
    rt.set_render_tier(Some(RenderTier::HardwareGpu));
    assert_eq!(fill(&mut rt), theme.panel);
    assert_eq!(popup_material(&settings), WindowBackdrop::Acrylic);
    rt.set_window_backdrop(popup_material(&settings));
    assert_eq!(fill(&mut rt).a, 0.);
    rt.set_render_tier(Some(RenderTier::SoftwareCpu));
    assert_eq!(fill(&mut rt), theme.panel);
    settings.frosted_glass = false;
    assert_eq!(popup_material(&settings), WindowBackdrop::None);
    settings.backdrop = Backdrop::MicaAlt;
    assert_eq!(popup_material(&settings), WindowBackdrop::MicaAlt);
    settings.renderer = Renderer::Software;
    assert_eq!(popup_material(&settings), WindowBackdrop::None);
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn live_glass_tracks_render_tier_and_user_preferences_with_a_dialog_open() {
    use rune::{Env, RendererKind, tooling::HeadlessScopeGuard};

    let _scope = HeadlessScopeGuard::enter();
    let mut state = crate::probe::start("still-home", true).unwrap();
    state.menus.shortcuts = true;
    // Prime the destination before mounting the shelves. Once mounted,
    // pending image posts can hold all four decoder permits until poll.
    let next = state.player.as_ref().unwrap().upcoming[0].clone();
    crate::art::prime_field(&mut state, &next);
    state.settings.frosted_glass = true;
    let mut rt = crate::shell::app(state).headless_runtime((1100., 720.), Env::new(true, 1.));
    rt.set_system_reduced_motion(true);
    rt.set_renderer_kind(RendererKind::Gpu);
    let check = |rt: &mut rune::Runtime<State>, on: bool| {
        rt.frame(0.);
        let elements = rt.elements();
        let get = |key| {
            elements
                .iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap()
        };
        let dialog = get("actions-panel");
        assert_eq!(dialog.backdrop_blur, if on { table::SIGMA } else { 0. });
        assert_eq!(dialog.fill.a < 1., on);
        // The bar has given its glass away, over a page that ends under it.
        let bar = get("player-bar");
        assert_eq!((bar.backdrop_blur, bar.fill.a), (0., 1.));
        let page = get("page-content").rect;
        let (end, [_, top, _, height]) = (page[1] + page[3], bar.rect);
        assert!(end > top && end < top + height);
    };
    rt.set_render_tier(Some(RenderTier::SoftwareGpu));
    check(&mut rt, false);
    rt.set_render_tier(Some(RenderTier::HardwareGpu));
    check(&mut rt, true);
    rt.update(|s, _| s.settings.frosted_glass = false);
    check(&mut rt, false);
    rt.update(|s, _| s.settings.frosted_glass = true);
    check(&mut rt, true);
    rt.set_system_reduced_transparency(true);
    check(&mut rt, false);
    rt.set_system_reduced_transparency(false);
    check(&mut rt, true);
    rt.set_system_contrast(Some(rune::SystemContrast {
        window: Color::BLACK,
        text: Color::WHITE,
        highlight: Color::WHITE,
        highlight_text: Color::BLACK,
        disabled: Color::WHITE,
        button: Color::BLACK,
        button_text: Color::WHITE,
        link: Color::WHITE,
    }));
    check(&mut rt, false);
    rt.update(|s, _| {
        let mut p = s.player.clone().unwrap();
        p.current = Some(next.clone());
        p.crossfade = Some(std::time::Duration::ZERO);
        s.event(featherplay_controller::controller::UiEvent::Player(p));
    });
    check(&mut rt, false);
    assert_eq!(rt.state.current().unwrap().id, next.id);
    assert!(
        rt.state.theme.high_contrast,
        "the crossing lost system contrast"
    );
    assert_eq!(rt.state.theme.panel, Color::BLACK);
    assert_eq!(rt.state.theme.playback, Color::WHITE);
    assert!(crate::art::current_field(&rt.state).is_none());
    assert!(!rt.elements().iter().any(|e| e.path.contains("/bar-light/")));
    rt.set_system_contrast(None);
    rt.frame(0.);
    check(&mut rt, true);
    rt.set_render_tier(Some(RenderTier::SoftwareCpu));
    check(&mut rt, false);
}

#[cfg(all(test, feature = "probe"))]
mod tests {
    use rune::{Env, Key, RendererKind, Runtime, tooling::HeadlessScopeGuard};

    use super::*;

    const DT: f64 = 1. / 60.;

    fn window(page: &str, size: (f32, f32)) -> Runtime<State> {
        let mut state = crate::probe::start(page, true).unwrap();
        state.settings.frosted_glass = true;
        let mut rt = crate::shell::app(state).headless_runtime(size, Env::new(true, 1.));
        rt.set_renderer_kind(RendererKind::Gpu);
        rt.set_render_tier(Some(RenderTier::HardwareGpu));
        rt.frame(0.);
        rt.frame(1.);
        // The bar waits for the first song's colour, and Up next with it.
        crate::probe::ceilings::settle(&mut rt);
        rt
    }

    /// What is drawn with a blur, copies on their way out included.
    fn blurred(rt: &Runtime<State>) -> Vec<String> {
        rt.elements()
            .iter()
            .filter(|e| e.backdrop_blur > 0. && e.opacity * e.layer_opacity > 0.)
            .map(|e| e.key.as_deref().unwrap_or(&e.path).to_owned())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    /// Four tenths of a second, one frame at a time, to where it comes to rest.
    /// While the glass is handed over, both have it, and a menu may be there.
    fn play(rt: &mut Runtime<State>, what: &str) -> Vec<String> {
        for frame in 0..24 {
            rt.frame(DT);
            let found = blurred(rt);
            assert!(found.len() < 4, "{what}, frame {frame}: {found:?}");
        }
        blurred(rt)
    }

    fn press(rt: &mut Runtime<State>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no {key}"));
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
    }

    fn escape(rt: &mut Runtime<State>) {
        rt.key(Key::Escape.into());
        rt.key_up(Key::Escape.into());
    }

    #[test]
    fn a_song_changes_the_tint_without_changing_its_strength() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = window("still-queue", (1280., 800.));
        for key in ["queue-ground", BAR] {
            if key == BAR {
                rt.update(|s, _| s.settings.queue_open = false);
                crate::probe::ceilings::settle(&mut rt);
            }
            let tint = |s: &State| {
                let hands = s.front.hands.borrow();
                let hand = hands.iter().find(|h| h.key == key).unwrap();
                if key == BAR {
                    return light(s).get();
                }
                let shown = crate::ui::look::laid(hand.paper, hand.fill.get());
                let want = crate::ui::look::laid(hand.paper, lifted(s).alpha(PANEL));
                let bytes = |c: Color| c.premul_srgb(1.).map(|v| (v * 255.).round() as u8);
                assert!(
                    bytes(shown)
                        .into_iter()
                        .zip(bytes(want))
                        .all(|(a, b)| a.abs_diff(b) <= 1)
                );
                hand.cover.value()
            };
            let before = crate::controls::tone(&rt.state);
            let mut player = rt.state.player.clone().unwrap();
            player.current = player.upcoming.get(usize::from(key == BAR)).cloned();
            rt.update(|s, _| s.event(featherplay_controller::controller::UiEvent::Player(player)));
            for frame in 0..60 {
                rt.frame(DT);
                assert_eq!(
                    tint(&rt.state),
                    if key == BAR { LIGHT } else { 0. },
                    "{key} frame {frame}"
                );
            }
            assert_ne!(before, crate::controls::tone(&rt.state));
        }
    }

    #[test]
    fn a_menu_leaves_up_next_its_glass_and_a_note_has_none() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = window("still-now-playing", (1280., 800.));
        rt.update(|s, _| {
            s.settings.nowplaying_side_open = false;
        });
        play(&mut rt, "no Up next");
        rt.update(|s, _| s.notice("Saved"));
        assert!(play(&mut rt, "note").is_empty());
        crate::lyrics::open_song_menu(&mut rt);
        assert_eq!(play(&mut rt, "menu over note"), ["actions-ground"]);
        escape(&mut rt);
        assert!(play(&mut rt, "menu gone").is_empty());
        rt.update(|s, _| s.toggle_queue());
        assert_eq!(play(&mut rt, "Up next"), ["queue-ground"]);
        crate::lyrics::open_song_menu(&mut rt);
        let both = ["actions-ground", "queue-ground"];
        assert_eq!(play(&mut rt, "menu over Up next"), both);
        escape(&mut rt);
        rt.update(|s, _| {
            s.toggle_queue();
            s.dismiss_notice();
        });
        play(&mut rt, "nothing");

        // The note is on its way out for a frame before something else opens.
        rt.update(|s, _| s.notice("Saved"));
        play(&mut rt, "another note");
        rt.update(|s, _| s.dismiss_notice());
        rt.frame(DT);
        rt.update(|s, _| s.toggle_queue());
        assert_eq!(play(&mut rt, "Up next after a note"), ["queue-ground"]);
    }

    #[test]
    fn a_dialog_takes_it_from_the_picked_songs() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = window("playlist", (1280., 800.));
        assert_eq!(play(&mut rt, "page"), ["player-bar"]);
        press(&mut rt, "playlist-pick-0");
        assert_eq!(play(&mut rt, "picked"), ["playlist-selection"]);
        rt.update(|s, _| s.confirm_close = true);
        assert_eq!(play(&mut rt, "dialog over picked"), ["confirm-quit"]);
        escape(&mut rt);
        assert_eq!(play(&mut rt, "dialog gone"), ["playlist-selection"]);
    }

    /// They share a layer, and each comes and goes there by itself.
    #[test]
    fn a_question_over_another_dialog_stays_and_gives_it_back() {
        fn shown(rt: &Runtime<State>) -> [f32; 2] {
            let all = rt.elements();
            ["actions-panel", "confirm-quit"].map(|key| {
                let one = all.iter().find(|e| e.key.as_deref() == Some(key));
                one.map_or(0., |e| e.opacity * e.layer_opacity)
            })
        }
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = window("album", (1100., 760.));
        press(&mut rt, "album-tools");
        play(&mut rt, "menu");
        press(&mut rt, "album-like");
        play(&mut rt, "dialog");
        assert_eq!(shown(&rt), [1., 0.]);
        rt.update(|s, _| s.confirm_close = true);
        play(&mut rt, "question over it");
        assert_eq!(shown(&rt), [0., 1.]);
        escape(&mut rt);
        play(&mut rt, "back to it");
        assert_eq!(shown(&rt), [1., 0.]);

        // The first is still on its way out as the second goes too.
        rt.update(|s, _| s.confirm_close = true);
        (0..3).for_each(|_| _ = rt.frame(DT));
        rt.update(|s, _| {
            s.confirm_close = false;
            crate::menus::close(s);
        });
        rt.frame(DT);
        let left = |rt: &Runtime<State>| {
            let all = rt.elements();
            let layers = all.iter().filter_map(|e| e.key.clone());
            layers
                .filter(|key| key.starts_with("dialog-layer-") && key.ends_with("-leaves"))
                .count()
        };
        assert_eq!(left(&rt), 2);
        play(&mut rt, "both gone");
        assert_eq!((left(&rt), shown(&rt)), (0, [0.; 2]));
    }

    /// Where it hangs on moves with the window, and it goes back into that.
    #[test]
    fn a_menu_goes_from_where_it_is_after_the_window_changed() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = window("library", (1280., 900.));
        press(&mut rt, "library-size");
        play(&mut rt, "menu");
        let was = rt.presented("library-size-menu").unwrap().0;
        rt.set_viewport((900., 700.), 1.);
        play(&mut rt, "smaller window");
        let now = rt.presented("library-size-menu").unwrap().0;
        assert!(now[0] < was[0], "{was:?} {now:?}");
        escape(&mut rt);
        rt.frame(DT);
        let left = rt.presented("library-size-menu-leaves").unwrap().0;
        assert_eq!(left, now);
    }

    #[test]
    fn up_next_restored_by_a_resize_has_the_glass_on_the_first_frame() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = window("still-queue", (985., 629.));
        // Close only the sheet. The wider window remembers its open panel.
        rt.update(|s, _| s.toggle_queue());
        rt.frame(DT);
        assert!(rt.state.scene.moving());
        assert_eq!(play(&mut rt, "sheet closed"), [BAR]);
        assert!(rt.state.settings.queue_open && !rt.state.queue_visible());

        rt.set_viewport((2560., 1392.), 1.);
        rt.frame(DT);
        assert_eq!(blurred(&rt), ["queue-ground"]);
        assert_eq!(play(&mut rt, "panel restored"), ["queue-ground"]);
    }

    #[test]
    fn a_sheet_a_drawer_and_a_tip_share_one_blur() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = window("still-home", (900., 700.));
        rt.update(|s, _| s.toggle_queue());
        assert_eq!(play(&mut rt, "sheet"), ["queue-ground"]);
        let (x, y) = rt.find("seek").unwrap();
        rt.pointer_move(x, y);
        assert_eq!(play(&mut rt, "tip over sheet"), ["queue-ground"]);
        rt.pointer_move(x, 4.);
        assert_eq!(play(&mut rt, "tip gone"), ["queue-ground"]);

        let mut rt = window("still-home", (700., 700.));
        rt.update(|s, _| s.notice("Saved"));
        press(&mut rt, "sidebar");
        assert_eq!(play(&mut rt, "drawer under note").len(), 1);
        rt.update(|s, _| s.dismiss_notice());
        assert_eq!(play(&mut rt, "note gone").len(), 1);
    }

    /// How strong the blur of one shows in each frame that it asks for, to rest,
    /// and over how much of its size.
    fn asked(rt: &mut Runtime<State>, key: &str) -> Vec<f32> {
        let mut found = Vec::new();
        for _ in 0..60 {
            let moves = rt.frame(DT);
            let of = |e: &rune::ElementInfo| {
                e.key.as_deref().is_some_and(|k| k.starts_with(key)) && e.backdrop_blur > 0.
            };
            let all = rt.elements();
            let shown: Vec<_> = all.iter().filter(|e| of(e)).collect();
            assert!(shown.len() < 2, "{key} is there twice");
            let seen = |e: &&rune::ElementInfo| {
                let [.., w, h] = e.rect;
                e.backdrop_blur * e.opacity * e.layer_opacity * (w * h).sqrt()
            };
            found.push(shown.first().map_or(0., seen));
            let soon = std::time::Duration::from_secs_f64(DT);
            if !moves && rt.next_wake().is_none_or(|wake| wake > soon) {
                break;
            }
        }
        let most = found.iter().copied().fold(1., f32::max);
        let share = |seen: f32| (seen / most) * table::SIGMA;
        found.into_iter().map(share).collect()
    }

    /// How much of each part of a surface shows, by its place in it. A picture of
    /// it counts as the surface itself. What only cuts the paint of a dropdown shows nothing.
    fn parts(rt: &Runtime<State>, key: &str) -> std::collections::BTreeMap<String, f32> {
        let all = rt.elements().into_iter();
        let all = all.filter(|e| !e.path.contains("/dropdown-cut"));
        all.filter_map(|e| {
            let path = e.path.replace("-leaves", "");
            let at = path.find(key)?;
            Some((path[at..].to_owned(), e.opacity * e.layer_opacity))
        })
        .collect()
    }

    /// Pane, edge, shadow and words of a dialog leave as one thing. The rows of a menu go as
    /// its ground does, which only gets smaller. The returning value and arrow do the
    /// opposite. Neither direction should turn back. With glass and without.
    #[test]
    fn nothing_on_a_surface_stays_behind_or_comes_back_while_it_leaves() {
        let _scope = HeadlessScopeGuard::enter();
        type Opens = fn(&mut Runtime<State>);
        let list: Opens = |rt| press(rt, "pref-Skip silence");
        let dialog: Opens = |rt| {
            rt.state.settings.close_action = featherplay_store::CloseAction::Ask;
            assert!(matches!(rt.request_close(), rune::CloseResponse::Defer));
        };
        let menu: Opens = |rt| {
            let (x, y) = rt.find("liked-songs").unwrap();
            rt.pointer_move(x, y);
            rt.secondary_down(x, y);
            rt.secondary_up(x, y);
        };
        let all = [
            ("settings/playback", "preferences-options", list),
            ("home", "confirm-quit", dialog),
            ("home", "sidebar-menu", menu),
        ];
        for (page, key, open) in all {
            for glass in [true, false] {
                let what = format!("{key}, glass {glass}");
                let mut rt = window(page, (1280., 900.));
                rt.update(move |s, _| s.settings.frosted_glass = glass);
                play(&mut rt, "page");
                open(&mut rt);
                rt.frame(0.);
                let first = rt.presented(key).unwrap().0;
                if key == "confirm-quit" {
                    let panel = rt
                        .elements()
                        .into_iter()
                        .find(|e| e.key.as_deref() == Some(key))
                        .unwrap();
                    assert_eq!(
                        panel.opacity * panel.layer_opacity * panel.fill.a,
                        1.,
                        "{what}"
                    );
                    let was = rt.state.remember_close;
                    press(&mut rt, "remember-close");
                    rt.frame(DT * 0.5);
                    assert_ne!(rt.state.remember_close, was, "{what}");
                }
                play(&mut rt, "open");
                if key == "confirm-quit" {
                    let travel = first[1] - rt.presented(key).unwrap().0[1];
                    assert!((travel - 4.).abs() < 0.1, "{what} moved {travel}");
                }
                let full = parts(&rt, key);
                assert!(full.len() > 4, "{what}: {full:?}");
                let high = |rt: &Runtime<State>| {
                    let all = rt.elements().into_iter();
                    let own = |k: &str| k.starts_with(key);
                    let mut all = all.filter(|e| e.key.as_deref().is_some_and(own));
                    let mut last = all.next();
                    let ground = |e: &rune::ElementInfo| e.path.contains("-ground");
                    last = all.find(ground).or(last);
                    last.map_or(0., |e| e.rect[3])
                };
                let (mut last, whole) = (full.clone(), high(&rt));
                let mut tall = whole;
                escape(&mut rt);
                for frame in 0..14 {
                    rt.frame(DT);
                    let now = parts(&rt, key);
                    let left = now.iter().filter_map(|(part, seen)| {
                        let full = full.get(part).filter(|full| **full > 0.5)?;
                        Some((seen / full, part))
                    });
                    let left: Vec<_> = left.collect();
                    let most = left.iter().map(|one| one.0).fold(0., f32::max);
                    let least = left.iter().map(|one| one.0).fold(1., f32::min);
                    for (part, seen) in &now {
                        let was = last.get(part).copied().unwrap_or(1.);
                        let returning = part.starts_with("preferences-options/dropdown-caption")
                            || part.starts_with("preferences-options/dropdown-chevron");
                        if returning {
                            assert!(
                                *seen + 0.001 >= was,
                                "{what}, {frame}: {part} {was} to {seen}"
                            );
                        } else {
                            assert!(
                                *seen <= was + 0.001,
                                "{what}, {frame}: {part} {was} to {seen}"
                            );
                        }
                    }
                    assert!(
                        left.is_empty() || most - least < 0.02 || key != "confirm-quit",
                        "{what}, {frame}: {left:?}"
                    );
                    let to = high(&rt);
                    assert!(to <= tall, "{what}, {frame}: {tall} to {to} high");
                    let shrinks = key == "confirm-quit" || frame < 3 || to < whole;
                    assert!(shrinks, "{what}, {frame}: {whole} to {to} high");
                    (last, tall) = (now, to);
                }
                assert!(last.values().all(|seen| *seen < 0.01), "{what}: {last:?}");
            }
        }
    }

    /// What has no room under its button opens upwards from the first frame on.
    #[test]
    fn a_menu_grows_only_where_it_will_be() {
        let _scope = HeadlessScopeGuard::enter();
        // Keep the entire button above the bar, with too little room for
        // the menu below it. A press through the bar must do nothing.
        let below = |rt: &Runtime<State>| {
            let [_, top, _, height] = rt.presented("pref-Skip silence").unwrap().0;
            top + height - rt.presented("bar-around").unwrap().0[1]
        };
        let mut rt = window("settings/playback", (900., 932.));
        // Each system's font gives the rows above it another height.
        let over = below(&rt);
        if over > 0. {
            rt = window("settings/playback", (900., 932. + over.ceil()));
        }
        assert!(below(&rt) <= 0.);
        let shown = |rt: &Runtime<State>| {
            let mut all = rt.elements().into_iter();
            // Until it is there its ground grows under it.
            let ground = all
                .clone()
                .find(|e| e.key.as_deref() == Some("preferences-options-ground"));
            let there = all.find(|e| e.key.as_deref() == Some("preferences-options"));
            ground
                .or(there.filter(|e| e.opacity > 0.01))
                .map(|e| e.rect)
        };
        press(&mut rt, "pref-Skip silence");
        let way: Vec<_> = (0..24)
            .filter_map(|_| {
                rt.frame(DT);
                shown(&rt)
            })
            .collect();
        let [x, y, w, h] = *way.last().expect("Skip silence did not open");
        let [_, top, _, high] = rt.presented("pref-Skip silence").unwrap().0;
        assert!(y < top, "it opens downwards: {y} {h} {top}");
        assert!((y + h - top - high).abs() < 1., "the bottom edge moved");
        for [left, top, wide, high] in &way {
            assert!(
                *left > x - 1.
                    && left + wide < x + w + 1.
                    && *top > y - 1.
                    && top + high < y + h + 1.,
                "{way:?}"
            );
        }
        assert!(way[0][3] < h * 0.5, "it is there at once: {way:?}");
    }

    /// The pointer, the keyboard and a screen reader reach an entry from the
    /// first frame on, where it will be.
    #[test]
    fn a_menu_takes_whoever_is_faster_than_it() {
        const ENTRY: &str = "library-view-List";
        let _scope = HeadlessScopeGuard::enter();
        let open = || {
            let mut rt = window("library", (1280., 900.));
            assert!(!rt.state.settings.library_list_view);
            press(&mut rt, "library-size");
            rt.frame(DT);
            rt
        };
        let picked = |rt: &mut Runtime<State>, how: &str| {
            play(rt, how);
            assert!(rt.state.settings.library_list_view, "{how}");
        };
        let mut rt = open();
        play(&mut rt, "open");
        let (x, y) = rt.find(ENTRY).unwrap();
        for frame in [0, 2, 5] {
            let mut rt = open();
            (0..frame).for_each(|_| _ = rt.frame(DT));
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            // It may well be there before the button is let go.
            (0..frame).for_each(|_| _ = rt.frame(DT));
            rt.pointer_up(x, y);
            picked(&mut rt, &format!("pressed after {frame} frames"));
        }
        let mut rt = open();
        assert!(rt.accessibility_action(ENTRY, rune::a11y::Action::Click, None));
        picked(&mut rt, "by a screen reader");
        let mut rt = open();
        rt.update(|_, tx| tx.focus(ENTRY, true));
        rt.frame(DT);
        rt.key(Key::Enter.into());
        rt.key_up(Key::Enter.into());
        picked(&mut rt, "by a key");
    }

    /// The button moves with the window, and what opens out of it does so too.
    #[test]
    fn a_menu_stays_at_its_button_when_the_window_changes_as_it_opens() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = window("library", (1440., 900.));
        press(&mut rt, "library-size");
        (0..2).for_each(|_| _ = rt.frame(DT));
        rt.set_viewport((900., 700.), 1.);
        // The first of these lays it out again.
        rt.frame(DT);
        let way: Vec<_> = (0..24)
            .map(|_| {
                rt.frame(DT);
                let all = rt.elements().into_iter();
                let shown = |e: &rune::ElementInfo| {
                    let key = e.key.as_deref().unwrap_or_default();
                    key.starts_with("library-size-menu") && e.opacity > 0.01
                };
                all.filter(shown).map(|e| e.rect).collect::<Vec<_>>()
            })
            .collect();
        let [x, y, w, h] = way.last().unwrap()[0];
        for [left, top, wide, high] in way.iter().flatten() {
            assert!(
                *left > x - 1.
                    && left + wide < x + w + 1.
                    && *top > y - 1.
                    && top + high < y + h + 1.,
                "{way:?}"
            );
        }
    }

    /// Only setting off and coming to rest take a view.
    #[test]
    fn it_moves_without_a_view() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = window("home", (1280., 800.));
        rt.update(|s, _| s.player.as_mut().unwrap().playing = false);
        play(&mut rt, "page");
        for open in [true, false] {
            rt.update(move |s, _| s.confirm_close = open);
            let views: Vec<_> = (0..40)
                .map(|_| {
                    let before = rt.stats.rebuilds;
                    rt.frame(DT / 2.);
                    rt.stats.rebuilds > before
                })
                .collect();
            // The bar hands its glass over in between.
            let taken = views.iter().filter(|view| **view).count();
            assert!(taken < 7, "open {open}: {views:?}");
        }
    }

    /// A menu grows its glass, a question has it at once. Both fade away
    /// and can turn round without waiting for the clock of the song.
    #[test]
    fn glass_comes_and_goes_softly_in_the_frames_it_asks_for() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = window("home", (1280., 800.));
        rt.update(|s, _| s.player.as_mut().unwrap().playing = false);
        play(&mut rt, "page");
        let menu = |rt: &mut Runtime<State>| {
            let (x, y) = rt.find("liked-songs").unwrap();
            rt.pointer_move(x, y);
            rt.secondary_down(x, y);
            rt.secondary_up(x, y);
        };
        let dialog = |rt: &mut Runtime<State>| rt.update(|s, _| s.confirm_close = true);
        type Opens<'a> = (&'a str, &'a dyn Fn(&mut Runtime<State>));
        let opens: [Opens; 2] = [("sidebar-menu", &menu), ("confirm-quit", &dialog)];
        for (key, open) in opens {
            open(&mut rt);
            let there = asked(&mut rt, key);
            assert!(there.is_sorted(), "{key} comes: {there:?}");
            assert_eq!(there.last(), Some(&table::SIGMA), "{key}: {there:?}");
            let steps = |way: &[f32]| way.iter().filter(|v| **v > 0. && **v < 21.9).count();
            if key == "confirm-quit" {
                assert!(
                    there.iter().all(|v| *v == table::SIGMA),
                    "{key} comes: {there:?}"
                );
            } else {
                assert!(steps(&there) > 2, "{key} comes: {there:?}");
            }

            escape(&mut rt);
            let gone = asked(&mut rt, key);
            assert!(gone.is_sorted_by(|a, b| a >= b), "{key} goes: {gone:?}");
            assert_eq!(gone.last(), Some(&0.), "{key} goes: {gone:?}");
            assert!(steps(&gone) > 3, "{key} goes: {gone:?}");
            assert!(rt.find(key).is_none());

            open(&mut rt);
            asked(&mut rt, key);
            escape(&mut rt);
            for _ in 0..3 {
                rt.frame(DT);
            }
            open(&mut rt);
            let back = asked(&mut rt, key);
            assert!(back[0] > 2., "{key} starts again: {back:?}");
            assert_eq!(back.last(), Some(&table::SIGMA), "{key}: {back:?}");
            escape(&mut rt);
            asked(&mut rt, key);
        }
    }

    /// A menu that is mounted elsewhere than where it is written.
    #[test]
    fn a_menu_in_the_popup_layer_counts_as_well() {
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = window("home", (1280., 800.));
        let (x, y) = rt.find("liked-songs").unwrap();
        rt.pointer_move(x, y);
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        let both = ["player-bar", "sidebar-menu-ground"];
        assert_eq!(play(&mut rt, "sidebar menu"), both);
        escape(&mut rt);
        assert_eq!(play(&mut rt, "sidebar menu gone"), ["player-bar"]);
    }

    /// At 240 Hz, a frosted menu starts growing on the first frame after open and fades out
    /// smoothly to the end instead of popping from ~26 % opacity, and a closing dialog stays
    /// in step with its scrim.
    #[test]
    fn frosted_menu_and_dialog_close_without_pop_or_open_stall_at_240hz() {
        const FRAME: f64 = 1. / 240.;
        let _scope = HeadlessScopeGuard::enter();
        let mut rt = window("still-home", (1280., 800.));
        rt.state.settings.reduce_motion = featherplay_store::ReduceMotion::Off;
        rt.frame(0.);

        // Open sidebar menu via secondary click: frame 1 must already grow.
        let (x, y) = rt.find("liked-songs").unwrap();
        rt.pointer_move(x, y);
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        rt.frame(0.);
        rt.frame(FRAME);
        let first_frame = rt.presented("sidebar-menu-ground").unwrap();
        assert!(
            first_frame.0[2] > 1. && first_frame.0[3] > 1.,
            "menu stalled on frame 1: {first_frame:?}"
        );
        for _ in 0..80 {
            rt.frame(FRAME);
        }

        // Close sidebar menu: the last visible opacity must be well below the old 0.26 pop.
        escape(&mut rt);
        rt.frame(0.);
        let mut last_seen = 1.0_f32;
        let mut gone = false;
        for _ in 0..60 {
            rt.frame(FRAME);
            if let Some((_, ink)) = rt.presented("sidebar-menu-ground-leaves") {
                last_seen = ink;
            } else {
                gone = true;
                break;
            }
        }
        assert!(gone, "sidebar menu never finished leaving");
        assert!(
            last_seen < 0.05,
            "sidebar menu popped out from opacity {last_seen}"
        );

        // Close dialog: the dialog leaves alongside its scrim rather than vanishing early.
        rt.update(|s, tx| {
            s.ask_close();
            tx.animated();
        });
        for _ in 0..80 {
            rt.frame(FRAME);
        }
        escape(&mut rt);
        rt.frame(0.);
        let mut dialog_frames = 0usize;
        let mut scrim_frames = 0usize;
        for _ in 0..60 {
            rt.frame(FRAME);
            if rt.presented("confirm-quit-leaves").is_some() {
                dialog_frames += 1;
            }
            if rt.presented("dialog-layer-scrim").is_some() {
                scrim_frames += 1;
            }
        }
        assert!(
            dialog_frames >= scrim_frames,
            "dialog vanished early: {dialog_frames} frames vs scrim {scrim_frames} frames"
        );
    }
}
