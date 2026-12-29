use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use featherplay_core::sync::LockExt;
use featherplay_store::StripPlace;
use rune::{
    AppHandle, Availability, ContentSizing, Cx, El, LayoutHandler, OverlayHandle, OverlayInput,
    OverlayOptions, OverlaySpec, ScreenEdge, WindowPointerKind, el,
};

use super::{Command, Frame, Moves, Target, apply, scale, supported, sync_hint, take_tone};
use crate::appearance::zoom;
use crate::ui::small::{Clock, Toned};
use crate::{Post, State, art};

mod place;
pub(crate) use place::flush_place;

/// The window fades out in this time, as at `speed::CLOSE`.
const LEAVES: Duration = Duration::from_millis(157);
/// Its clock may be this far off, in milliseconds.
const DRIFT: f64 = 40.;

#[derive(Default)]
pub(crate) struct Host {
    app: Option<AppHandle<State>>,
    overlay: Option<OverlayHandle<Strip>>,
    shown: Option<Displayed>,
    opening: u64,
    drag: Arc<Mutex<place::Drag>>,
    anchor: Option<place::Anchor>,
    /// How high the window is, as it has told, and where it was put.
    high: Option<f32>,
    put: Option<rune::OverlayPlacement>,
    pub(super) hint: bool,
    pub(super) sleeve: art::Overlay,
    pub(super) tone: Option<Toned>,
    /// It was open when it had to let go of the graphics device.
    returns: bool,
    /// It couldn't be shown, twice. It stays closed until it is turned on again
    /// or the next start.
    failed: bool,
}

impl Host {
    pub fn hide(&mut self) {
        self.hint = false;
        if self.shown.take().is_some()
            && let Some(handle) = &self.overlay
        {
            self.anchor = None;
            (self.high, self.put) = (None, None);
            // What is in it goes with it, and turns round if the window is
            // asked back before it is gone.
            handle.update_if(|strip, tx| {
                strip.leaves = true;
                tx.request_poll();
                place::cancel(strip, tx)
            });
            handle.fade_out(LEAVES);
            let opening = self.opening;
            handle.after_hidden(move |strip, _| {
                if strip.leaves {
                    strip.frame = None;
                    strip.moves = Moves::default();
                    strip.post.send(move |s: &mut State| {
                        if !crate::lyrics::desktop_visible(s)
                            && s.lyrics.strip.opening == opening
                            && let Some(overlay) = s.lyrics.strip.overlay.take()
                        {
                            overlay.close();
                        }
                    });
                }
            });
        }
    }
}

impl Host {
    fn refused(&self) -> bool {
        let handle = self.overlay.as_ref().filter(|_| self.shown.is_some());
        handle.is_some_and(|handle| handle.availability() == Availability::Unavailable)
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        if let Some(overlay) = self.overlay.take() {
            overlay.close();
        }
    }
}

#[derive(Clone)]
struct Displayed {
    frame: Arc<Frame>,
    place: Option<StripPlace>,
    tooltips: bool,
    language: &'static str,
    zoom: f32,
    /// When the frame's position was read.
    at: Instant,
}

impl Displayed {
    fn clock(&self) -> Clock {
        self.frame.clock(0.)
    }

    /// Whether the window shows all of this already, and at the right time.
    fn shows(&self, other: &Self) -> bool {
        let (old, new) = (&*self.frame, &*other.frame);
        let ms = self.clock().at(self.at.elapsed().as_secs_f64());
        (ms - new.ms).abs() < DRIFT
            && old.told == new.told
            && (old.running, old.speed, old.reduced) == (new.running, new.speed, new.reduced)
            && (old.size, old.width) == (new.size, new.width)
            && (old.locked, old.hint) == (new.locked, new.hint)
            && old.tone == new.tone
            && old.look.ink == new.look.ink
            && old.look.edge == new.look.edge
            && (self.language, self.zoom) == (other.language, other.zoom)
            && (self.place, self.tooltips) == (other.place, other.tooltips)
    }
}

struct Strip {
    app: AppHandle<State>,
    frame: Option<Arc<Frame>>,
    moves: Moves,
    post: Post,
    drag: Arc<Mutex<place::Drag>>,
    settle: Option<f64>,
    zoom: f32,
    /// How high it was when it last told.
    high: Option<f32>,
    /// It goes away, and may be asked back on the way.
    leaves: bool,
}

impl Target for Strip {
    fn issue(&mut self, command: Command) {
        self.post.send(move |s: &mut State| apply(s, command));
    }

    fn moves(&mut self) -> &mut Moves {
        &mut self.moves
    }
}

fn spawn_overlay(s: &State, handle: AppHandle<State>) -> OverlayHandle<Strip> {
    let post = s.post();
    let renderer = s.overlay_renderer();
    let width = scale(s.settings.desktop_lyrics.size).bare;
    let drag = s.lyrics.strip.drag.clone();
    let app = handle.clone();
    handle.overlay(move || {
        let hint = post.clone();
        let press = drag.clone();
        let spec = OverlaySpec::new("featherplay desktop lyrics", (width, 0.), overlay)
            .renderer(renderer)
            .sizing(ContentSizing::Fit)
            .edge(ScreenEdge::Bottom)
            .margin(place::ABOVE)
            .poll(|strip, now, tx| {
                place::poll(strip, now, tx);
                let Some(frame) = strip.frame.clone() else {
                    return false;
                };
                strip.moves.poll(&frame, !strip.leaves, tx)
            })
            .on_window_pointer(move |event| {
                if event.kind() == WindowPointerKind::Down && event.role() != "button" {
                    press.lock_or_recover().armed = true;
                    hint.send(|s| {
                        if std::mem::take(&mut s.lyrics.strip.hint) {
                            super::tick(s);
                        }
                    });
                }
            })
            .options(OverlayOptions {
                input: OverlayInput::All,
                ..Default::default()
            })
            .release_gpu_when_hidden()
            .on_availability(|strip, status, _| {
                if status == Availability::Unavailable {
                    let app = strip.app.clone();
                    strip.post.send(move |s: &mut State| {
                        if s.lyrics.strip.refused() {
                            crate::renderer::refused(s, &app);
                        }
                    });
                }
            });
        (
            spec,
            Strip {
                app,
                frame: None,
                moves: Moves::default(),
                post,
                drag,
                settle: None,
                zoom: 1.,
                high: None,
                leaves: false,
            },
        )
    })
}

pub(crate) fn attach(s: &mut State, handle: AppHandle<State>) {
    if !supported() {
        return;
    }
    // A renderer change needs a fresh surface with the current lines and
    // input policy. Leave the lyric request and playback clock untouched.
    let replacing = s.lyrics.strip.overlay.is_some();
    if replacing {
        flush_place(s);
        let hint = s.lyrics.strip.hint;
        let anchor = s.lyrics.strip.anchor.take();
        let opening = s.lyrics.strip.opening.wrapping_add(1);
        s.lyrics.strip = Host::default();
        s.lyrics.strip.hint = hint;
        s.lyrics.strip.anchor = anchor;
        s.lyrics.strip.opening = opening;
    }
    s.lyrics.strip.app = Some(handle);
    if replacing || s.lyrics.strip.returns {
        super::tick(s);
    } else if crate::lyrics::desktop_visible(s) {
        crate::lyrics::sync(s);
    }
}

/// At start, unless a lost device or another renderer did it before.
pub(crate) fn attach_first(s: &mut State, handle: AppHandle<State>) {
    if s.lyrics.strip.app.is_none() {
        attach(s, handle);
    }
}

/// Close it at once if it couldn't be shown, or in any case with `all`. Where
/// it stands and what it says stay known.
pub(crate) fn release(s: &mut State, all: bool) {
    if !all && !s.lyrics.strip.refused() {
        return;
    }
    flush_place(s);
    let host = &mut s.lyrics.strip;
    if let Some(overlay) = host.overlay.take() {
        overlay.close();
        host.returns = host.shown.take().is_some();
        host.opening = host.opening.wrapping_add(1);
    }
}

pub(crate) fn restore(s: &mut State, handle: &AppHandle<State>, show: bool) {
    let host = &mut s.lyrics.strip;
    if host.overlay.is_some() {
        return;
    }
    if !show && std::mem::take(&mut host.returns) {
        host.failed = true;
        s.notice(s.tr("Desktop lyrics are unavailable on this desktop."));
    }
    attach(s, handle.clone());
}

/// Another renderer may show what the last one couldn't.
#[cfg(windows)]
pub(crate) fn retry(s: &mut State) {
    s.lyrics.strip.failed = false;
}

pub(crate) fn tick(s: &mut State) {
    if !crate::lyrics::desktop_visible(s) {
        if s.lyrics.strip.shown.is_some() {
            flush_place(s);
        }
        s.lyrics.strip.hide();
        (s.lyrics.strip.returns, s.lyrics.strip.failed) = (false, false);
        let mut sleeve = std::mem::take(&mut s.lyrics.strip.sleeve);
        sleeve.pixels(s, None, 120);
        return;
    }
    if s.lyrics.strip.failed {
        return;
    }
    if s.lyrics.strip.overlay.is_none() {
        let Some(app) = s.lyrics.strip.app.clone() else {
            return;
        };
        s.lyrics.strip.overlay = Some(spawn_overlay(s, app));
    }
    sync_hint(s);
    if s.lyrics.strip.shown.as_ref().is_some_and(|shown| {
        let prefs = &s.settings.desktop_lyrics;
        shown.frame.size != prefs.size || (!shown.frame.locked && prefs.locked)
    }) {
        flush_place(s);
    }
    take_tone(s);
    place::aim(s);
    let old = s.lyrics.strip.shown.as_ref();
    let (zoom, room) = super::fits(place::wide(s), zoom(s));
    let shown = Displayed {
        frame: Frame::new(s, old.map(|old| &*old.frame), room).into(),
        place: s.settings.desktop_lyrics.place,
        tooltips: s.settings.tooltips,
        language: featherplay_core::i18n::selected(),
        zoom,
        at: Instant::now(),
    };
    if old.is_some_and(|old| old.shows(&shown)) {
        return;
    }
    place::put(s, &shown);
    let opening = s.lyrics.strip.shown.is_none();
    if opening {
        s.lyrics.strip.opening = s.lyrics.strip.opening.wrapping_add(1);
    }
    let host = &s.lyrics.strip;
    let Some(overlay) = &host.overlay else { return };
    let locked = shown.frame.locked;
    let old = host
        .shown
        .as_ref()
        .map(|old| (old.frame.locked, old.frame.size));
    if old.is_none_or(|(was, _)| was != locked) {
        overlay.set_input(if locked {
            OverlayInput::None
        } else {
            OverlayInput::All
        });
    }
    let settles = old != Some((locked, shown.frame.size));
    let sent = shown.clone();
    let returns = host.returns;
    overlay.update(move |strip, tx| {
        if returns {
            strip.moves.stand(tx);
        }
        if settles {
            place::cancel(strip, tx);
        }
        strip.leaves = false;
        strip.zoom = sent.zoom;
        if opening {
            strip.high = None;
        }
        strip.moves.clock = sent
            .frame
            .clock(tx.clock() - sent.at.elapsed().as_secs_f64());
        strip.frame = Some(sent.frame);
        tx.request_poll();
    });
    if opening {
        overlay.show();
    }
    s.lyrics.strip.returns = false;
    s.lyrics.strip.shown = Some(shown);
}

fn overlay(strip: &Strip, cx: &mut Cx<Strip>) -> El {
    let Some(frame) = &strip.frame else {
        return el();
    };
    cx.zoom(strip.zoom);
    cx.reduced_motion(frame.reduced);
    let panel = frame
        .render::<Strip>(&strip.moves)
        .on_screen_layout_handler(LayoutHandler::new(place::moved));
    crate::ui::motion::still(panel)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn another_renderer_brings_back_lyrics_that_could_not_be_shown() {
        let mut s = State::new(
            crate::transport::Transport::stalled(),
            crate::state::bridge().1,
        );
        s.settings.lyrics = true;
        s.settings.desktop_lyrics.on = true;
        s.lyrics.strip.failed = true;
        let spec = rune::AppSpec::without_init("test", (300., 200.), |_: &State, _: &mut _| el());
        let handle = rune::App::new(spec).handle();
        attach(&mut s, handle.clone());
        assert!(
            s.lyrics.strip.shown.is_none(),
            "a refused window is asked again"
        );
        crate::appearance::renderer_changed(&mut s, handle);
        assert!(s.lyrics.strip.shown.is_some());
    }
}
