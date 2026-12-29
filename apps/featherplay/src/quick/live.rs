use std::borrow::Cow;
use std::sync::Arc;
use std::time::Duration;

use featherplay_core::i18n;
use featherplay_platform::window;
use featherplay_ytm::HomeItem;
use rune::{
    AppHandle, Availability, Color, Cx, DisplayTarget, El, KeyPolicy, OverlayHandle, OverlayInput,
    OverlayOptions, OverlaySpec, Pixels, ScreenEdge,
};

use super::{
    Command, Input, RESULTS, Rows, Target, WIDTH, apply, begin, chooses, colours, current, playing,
    reset, show_main, view,
};
use crate::appearance::zoom;
use crate::ui::parts::cover;
use crate::ui::small::Tone;
use crate::{Post, State, account, art, menus, ui::Theme};

/// The box fades out in this time, as at `speed::CLOSE`.
const LEAVES: Duration = Duration::from_millis(157);

#[derive(Default)]
pub(super) struct Overlay {
    app: Option<AppHandle<State>>,
    /// The window, until it has gone. Asked back on the way, it turns round.
    handle: Option<OverlayHandle<Panel>>,
    screen: Screen,
    previous: Option<window::Handle>,
    /// Of the answers, and of the song in the foot.
    images: [art::Overlay; RESULTS],
    sleeve: art::Overlay,
    shown: Option<Arc<Frame>>,
}

impl Drop for Overlay {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            handle.close();
        }
    }
}

struct Frame {
    rows: Arc<Rows>,
    playing: Option<view::Playing>,
    guest: Option<String>,
    still: bool,
    zoom: f32,
    /// How high the box may be.
    room: f32,
    theme: Theme,
    tone: Tone,
    foot: Color,
    backdrop: rune::WindowBackdrop,
    language: &'static str,
    covers: [Option<Pixels>; RESULTS],
    sleeve: Option<Pixels>,
}

struct Panel {
    opening: u64,
    post: Post,
    frame: Arc<Frame>,
    input: Input,
    focused: bool,
    /// It goes away, and may be asked back on the way.
    leaves: bool,
}

impl Target for Panel {
    fn input(&mut self) -> &mut Input {
        &mut self.input
    }
    fn issue(&mut self, command: Command) {
        let opening = self.opening;
        self.post.send(move |s| apply(s, opening, command));
    }
}

fn render(panel: &Panel, cx: &mut Cx<Panel>) -> El {
    let frame = &panel.frame;
    cx.zoom(frame.zoom);
    cx.reduced_motion(frame.still);
    let shown = view::Shown {
        theme: &frame.theme,
        tone: &frame.tone,
        foot: frame.foot,
        playing: frame.playing.as_ref(),
        guest: frame.guest.as_deref(),
        width: cx.window_size().0,
        room: frame.room,
        glass: crate::frosted::active(cx, &frame.theme),
        still: frame.still,
    };
    let view = view::render::<Panel>(
        &panel.input,
        &shown,
        |look, i, item, side| match (&frame.covers[i], item) {
            (None, HomeItem::Artist(a)) => view::initials(look, &a.name, side),
            (picture, HomeItem::Artist(_)) => cover::portrait(look, side, picture.as_ref()),
            (picture, _) => cover::cover(look, side, picture.as_ref()),
        },
        frame
            .playing
            .as_ref()
            .map(|_| cover::cover(&frame.tone.look(&frame.theme), 34., frame.sleeve.as_ref())),
    );
    crate::ui::motion::still(view)
}

pub(crate) fn attach(s: &mut State, handle: AppHandle<State>) {
    s.quick.live.app = Some(handle);
}

/// Where the box opens, in the screen's own points.
struct Screen {
    display: DisplayTarget,
    work: (f32, f32),
    /// What is left free over it, where there is room.
    over: f32,
}

impl Default for Screen {
    fn default() -> Self {
        Self {
            display: DisplayTarget::UnderPointer,
            work: (f32::INFINITY, f32::INFINITY),
            over: 96.,
        }
    }
}

impl Screen {
    /// Its width, how far it stands under the top, and its room.
    fn fit(&self, zoom: f32) -> (f32, f32, f32) {
        let (width, height) = self.work;
        let (over, room) = view::stands(height, self.over, zoom);
        ((WIDTH * zoom).min(width), over, room)
    }
}

/// Windows reports the foreground window's center. On other desktops the
/// pointer, or Rune's last known output on Wayland, chooses the display. Which
/// one that is stays open, so the box has to fit the lowest.
fn screen() -> Screen {
    let displays = rune::displays();
    let work = |d: &rune::Display| {
        let (_, (width, height)) = d.work_area();
        let scale = d.scale as f32;
        (width as f32 / scale, height as f32 / scale)
    };
    if let Some((x, y)) = window::active_point()
        && let Some(display) = displays.iter().find(|d| {
            (x.wrapping_sub(d.position.0) as u32) < d.size.0
                && (y.wrapping_sub(d.position.1) as u32) < d.size.1
        })
    {
        let work = work(display);
        return Screen {
            display: (display.id.clone()).map_or(DisplayTarget::UnderPointer, DisplayTarget::Id),
            work,
            over: work.1 / 5.,
        };
    }
    let least = displays.iter().map(work);
    let any = Screen::default();
    Screen {
        work: least.fold(any.work, |a, b| (a.0.min(b.0), a.1.min(b.1))),
        ..any
    }
}

pub(crate) fn pressed(s: &mut State, main_focused: bool) {
    if s.quick.session.is_some() {
        super::close(s, true);
        return;
    }
    if account::pending(s) || !menus::current(s, &s.source()) {
        reset(s);
        show_main(s);
        s.focus_search = true;
        return;
    }
    if main_focused {
        s.focus_search = true;
        return;
    }
    let Some(app) = s.quick.live.app.clone() else {
        show_main(s);
        s.focus_search = true;
        return;
    };
    s.quick.live.previous = window::foreground().map(|f| f.window);
    begin(s);
    let failed = |h: &OverlayHandle<_>| h.availability() == Availability::Unavailable;
    if let Some(handle) = s.quick.live.handle.take_if(|h| failed(h)) {
        handle.close();
    }
    if let Some(handle) = s.quick.live.handle.clone() {
        again(s, &handle);
        return;
    }
    s.quick.live.screen = screen();
    // A renderer change can finish while Rune is dispatching queued input.
    // Keep this window and its native composition intact until dismissal.
    // Each opening independently chooses the latest requested renderer.
    let opening = s.quick.opening;
    let post = s.post();
    let Some(frame) = frame(s) else { return };
    s.quick.live.shown = Some(frame.clone());
    let renderer = s.quick_renderer();
    let display = s.quick.live.screen.display.clone();
    let (width, margin, _) = s.quick.live.screen.fit(frame.zoom);
    let backdrop = frame.backdrop;
    let handle = app.overlay(move || {
        let spec = OverlaySpec::new("featherplay quick search", (width, 0.), render)
            .renderer(renderer)
            .edge(ScreenEdge::Top)
            .margin(margin)
            .fit_content_height()
            .poll(|panel, _, tx| panel.step(tx))
            .options(OverlayOptions {
                display,
                keys: KeyPolicy::OnDemand,
                input: OverlayInput::All,
                ..Default::default()
            })
            .on_focus(|panel, focused, tx| {
                if focused {
                    tx.focus("quick-input", false);
                } else if panel.focused {
                    let opening = panel.opening;
                    panel.post.send(move |s| {
                        if s.quick.opening == opening {
                            super::close(s, false);
                        }
                    });
                }
                panel.focused = focused;
            })
            .on_key(|panel, event, _| {
                if !crate::shell::leaves(event) || panel.input.edit.is_composing() {
                    return false;
                }
                panel.issue(Command::Dismiss);
                true
            })
            .on_availability(|panel, status, _| {
                if status == Availability::Unavailable {
                    let opening = panel.opening;
                    panel.post.send(move |s| {
                        if s.quick.opening == opening
                            && let Some(app) = s.quick.live.app.clone()
                        {
                            crate::renderer::refused(s, &app);
                        }
                    });
                }
            });
        let mut input = Input::default();
        input.replace(frame.rows.clone());
        (
            crate::frosted::corners(spec),
            Panel {
                opening,
                post,
                frame,
                input,
                focused: false,
                leaves: false,
            },
        )
    });
    handle.show();
    if backdrop.is_active() {
        crate::ui::small::material(&handle, backdrop);
    }
    handle.request_keys();
    s.quick.live.handle = Some(handle);
}

/// It is still going away. It comes back from where it is, with an empty field.
fn again(s: &mut State, handle: &OverlayHandle<Panel>) {
    let opening = s.quick.opening;
    let Some(frame) = frame(s) else { return };
    show(s, handle, frame, move |panel| {
        panel.opening = opening;
        panel.leaves = false;
        panel.input.reopen();
    });
    handle.show();
    handle.request_keys();
}

/// Tell the window of another state.
fn show(
    s: &mut State,
    handle: &OverlayHandle<Panel>,
    frame: Arc<Frame>,
    first: impl FnOnce(&mut Panel) + Send + 'static,
) {
    let host = &mut s.quick.live;
    let old = host.shown.replace(frame.clone());
    if old
        .as_ref()
        .is_none_or(|old| old.backdrop != frame.backdrop)
    {
        crate::ui::small::material(handle, frame.backdrop);
    }
    if old.is_none_or(|old| old.zoom != frame.zoom) {
        let (width, margin, _) = host.screen.fit(frame.zoom);
        handle.resize((width, 0.));
        handle.place(ScreenEdge::Top, margin);
    }
    handle.update(move |panel, tx| {
        first(panel);
        let rows = frame.rows.clone();
        panel.frame = frame;
        panel.receive(rows);
        tx.request_poll();
    });
}

/// Close the box at once if it couldn't be shown, or in any case with `all`.
/// It doesn't come back, as its text lives in the window that goes.
pub(crate) fn release(s: &mut State, all: bool) {
    let refused = |h: &OverlayHandle<_>| h.availability() == Availability::Unavailable;
    let Some(handle) = s.quick.live.handle.take_if(|h| all || refused(h)) else {
        return;
    };
    handle.close();
    let open = s.quick.session.is_some();
    super::close(s, false);
    if open && !all {
        show_main(s);
        s.focus_search = true;
    }
}

pub(super) fn close(s: &mut State, restore_focus: bool) {
    let opening = s.quick.opening;
    let host = &mut s.quick.live;
    if let Some(previous) = host.previous.take()
        && restore_focus
    {
        window::bring_forward(previous);
    }
    if let Some(handle) = &host.handle {
        handle.update_if(|panel, tx| {
            panel.leaves = true;
            tx.request_poll();
            false
        });
        handle.fade_out(LEAVES);
        handle.after_hidden(move |panel, _| {
            if !panel.leaves || panel.opening != opening {
                return;
            }
            panel.post.send(move |s| {
                if s.quick.opening == opening
                    && s.quick.session.is_none()
                    && let Some(handle) = s.quick.live.handle.take()
                {
                    handle.close();
                }
            });
        });
    }
    host.shown = None;
    let sleeve = std::mem::take(&mut host.sleeve);
    let images = std::mem::take(&mut host.images);
    for mut image in images.into_iter().chain([sleeve]) {
        image.pixels(s, None, 120);
    }
}

pub(super) fn tag(s: &State, rows: Arc<Rows>, index: usize, tag: &'static str) {
    if let Some(handle) = &s.quick.live.handle {
        handle.update(move |panel, tx| {
            if Arc::ptr_eq(&panel.input.rows, &rows) {
                panel.input.tag(index, tag);
                tx.request_poll();
            }
        });
    }
}

fn frame(s: &mut State) -> Option<Arc<Frame>> {
    let rows = s.quick.session.as_ref()?.rows.clone();
    let mut images = std::mem::take(&mut s.quick.live.images);
    let covers = std::array::from_fn(|i| {
        let url = rows.music.results.get(i).and_then(|r| match &r.item {
            HomeItem::Track(t) => art::track_url(t),
            HomeItem::Album(a) => a.thumbnail.as_deref().map(Cow::Borrowed),
            HomeItem::Artist(a) => a.thumbnail.as_deref().map(Cow::Borrowed),
            HomeItem::Playlist(p) => p.thumbnail.as_deref().map(Cow::Borrowed),
        });
        images[i].pixels(s, url.as_deref(), 120)
    });
    s.quick.live.images = images;
    let mut sleeve = std::mem::take(&mut s.quick.live.sleeve);
    let url = s.current().and_then(art::track_url).map(Cow::into_owned);
    let picture = sleeve.pixels(s, url.as_deref(), 120);
    s.quick.live.sleeve = sleeve;
    let playing = playing(s);
    let guest = chooses(s);
    let zoom = zoom(s);
    let (_, _, room) = s.quick.live.screen.fit(zoom);
    let still = !s.settings.reduce_motion.motion(!s.wheel.reduced.get());
    let (tone, foot) = colours(s);
    let language = i18n::selected();
    let backdrop = crate::frosted::overlay(s);
    if let Some(old) = &s.quick.live.shown
        && Arc::ptr_eq(&rows, &old.rows)
        && playing == old.playing
        && language == old.language
        && backdrop == old.backdrop
        && guest == old.guest
        && (still, zoom) == (old.still, old.zoom)
        && (tone, foot) == (old.tone, old.foot)
        && s.theme.high_contrast == old.theme.high_contrast
        && (old.covers.iter().chain([&old.sleeve]))
            .zip(covers.iter().chain([&picture]))
            .all(|(a, b)| a.as_ref().map(Pixels::signature) == b.as_ref().map(Pixels::signature))
    {
        return None;
    }
    Some(Arc::new(Frame {
        rows,
        playing,
        guest,
        still,
        zoom,
        room,
        theme: s.theme.for_overlay(),
        tone,
        foot,
        backdrop,
        language,
        covers,
        sleeve: picture,
    }))
}

pub(crate) fn tick(s: &mut State) {
    s.quick
        .plays
        .retain(|play| play.wanted(&s.transport.catalog));
    if s.quick.session.is_none() {
        return;
    }
    if !current(s, s.quick.opening) {
        reset(s);
        return;
    }
    if let Some(frame) = frame(s)
        && let Some(handle) = s.quick.live.handle.clone()
    {
        show(s, &handle, frame, |_| {});
    }
}

impl Panel {
    fn step(&mut self, tx: &mut rune::Tx) -> bool {
        if !self.leaves {
            self.input.tell(tx);
        }
        let at = self.input.pick_at();
        self.input
            .moves
            .poll(&at, self.frame.foot, !self.leaves, self.frame.still, tx)
    }
}

#[cfg(all(test, windows))]
#[test]
fn dismissing_during_entry_does_not_uncover_the_material() {
    let mut s = State::new(
        crate::transport::Transport::stalled(),
        crate::state::bridge().1,
    );
    begin(&mut s);
    let panel = Panel {
        opening: s.quick.opening,
        post: s.post(),
        frame: frame(&mut s).unwrap(),
        input: Input::default(),
        focused: false,
        leaves: false,
    };
    let size = (WIDTH, 180.);
    let mut spec = rune::AppSpec::without_init("quick", size, render);
    spec.poll = Some(|panel, _, tx| panel.step(tx));
    let mut rt = rune::App::new(spec)
        .with_state(panel)
        .headless_runtime(size, rune::Env::new(true, 1.));
    rt.set_transparent(true);
    rt.set_render_tier(Some(rune::RenderTier::HardwareGpu));
    rt.frame(1. / 60.);
    assert_eq!(rt.presented("quick-search").unwrap().1, 1.);
    rt.set_window_backdrop(rune::WindowBackdrop::Acrylic);
    for _ in 0..4 {
        rt.frame(1. / 60.);
    }
    let field = rt.presented("quick-input").unwrap().1;
    assert!(field > 0. && field < 1.);
    rt.update(|panel, tx| {
        panel.leaves = true;
        tx.request_poll();
    });
    for _ in 0..9 {
        rt.frame(1. / 60.);
        assert_eq!(rt.presented("quick-search").unwrap().1, 1.);
        assert!(rt.presented("quick-input").unwrap().1 >= field);
    }
}
