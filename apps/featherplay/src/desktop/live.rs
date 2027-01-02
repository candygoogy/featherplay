use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, mpsc};

use featherplay_controller::{
    controller::{
        AccountAction, Action, Change, PlayerState, SleepState, TogetherPhase, UiEvent, now_playing,
    },
    log,
    place::Place,
    task,
};
use featherplay_core::{i18n, model::LikeStatus, queue::EntryId, tr};
use featherplay_integrations::{NowPlaying, Sender, UiCommand};
use featherplay_platform::{
    Feature, instance,
    session_end::{self, Ask},
    supports,
    tray::{DesktopLyricsMenu, MenuState, RoomMenu, SleepMenu, TrayChoice, TrayEvent},
};

use crate::{State, Wake};

mod native;
mod shortcuts;
mod tray;
#[cfg(any(windows, test))]
mod tray_hide;
use native::Native;
pub(crate) use shortcuts::{apply_shortcut, heard, hush};

#[derive(Default)]
pub(crate) struct Desktop {
    pub(crate) window: Option<rune::WindowHandle>,
    #[cfg(windows)]
    window_controls: Option<native::Bindings>,
    #[cfg(windows)]
    tray_hide: tray_hide::Pending,
    pub(crate) hidden: bool,
    pub(crate) focused: bool,
    #[cfg(target_os = "linux")]
    waiting_for_tray: Option<rune::AppHandle<State>>,
    pending: Option<(Arc<Mailbox>, mpsc::Receiver<Request>)>,
    initial: Option<Ask>,
    account_ready: bool,
    pending_quick: bool,
    invite: Option<u32>,
    // Controller events can precede on_ready. Keep them for the first native update.
    now: Option<NowPlaying>,
    entry: Option<EntryId>,
    menu: MenuState,
    timer: Option<SleepState>,
    list: Option<bool>,
    episode: bool,
    controls: Option<Box<Controls>>,
}

struct Controls {
    inbox: mpsc::Receiver<Request>,
    dispatch: Arc<Dispatch>,
    native: Native,
    keys: shortcuts::Shortcuts,
    opened_for: Option<u64>,
    desktop_lyrics: bool,
}

enum Request {
    Open(Ask),
    Tray(TrayEvent, u64),
    #[cfg(target_os = "linux")]
    TrayReady(bool),
    Quit,
}

// Platform callbacks may outlive the window (in particular the process-wide
// menu handler and session listener). Never retain Rune or the controller there.
struct Dispatch {
    mailbox: Arc<Mailbox>,
    commands: Sender<UiCommand>,
    target: AtomicU64,
}

impl Dispatch {
    fn send(&self, request: Request) -> bool {
        self.mailbox.send(request)
    }
}

// Forwarded launches can arrive while a saved account is still connecting.
// Queue them immediately and drain them when the first window is ready.
struct Mailbox {
    sender: mpsc::Sender<Request>,
    wake: Wake,
}

impl Mailbox {
    fn send(&self, request: Request) -> bool {
        if self.sender.send(request).is_err() {
            return false;
        }
        (self.wake)();
        true
    }

    fn listen(self: &Arc<Self>) {
        let key = instance::key(std::env::var_os("FEATHERPLAY_HOME").as_deref());
        let show = available(instance::show_message(&key)).map(|message| {
            let ui = Arc::downgrade(self);
            session_end::Show {
                message,
                on_show: Box::new(move |ask| {
                    // One that is closing has no window left to show: the new launch
                    // waits for its end and starts.
                    !rune::quitting() && ui.upgrade().is_some_and(|ui| ui.send(Request::Open(ask)))
                }),
            }
        });
        let ui = Arc::downgrade(self);
        available(session_end::listen(
            move || {
                #[cfg(windows)]
                log!("Windows asked featherplay to close");
                #[cfg(not(windows))]
                log!("the system asked featherplay to close (SIGTERM or SIGHUP)");
                if let Some(ui) = ui.upgrade() {
                    ui.send(Request::Quit);
                }
            },
            show,
        ));
    }
}

fn available<T>(result: Result<T, String>) -> Option<T> {
    result
        .inspect_err(|error| log!("desktop integration: {error}"))
        .ok()
}

pub(crate) fn listen(wake: Wake) -> Desktop {
    let (sender, inbox) = mpsc::channel();
    let mailbox = Arc::new(Mailbox { sender, wake });
    mailbox.listen();
    Desktop {
        pending: Some((mailbox, inbox)),
        ..Default::default()
    }
}

pub(crate) fn setup(s: &mut State) {
    if s.desktop.controls.is_some() {
        return;
    }
    let Some(window) = s.desktop.window.as_ref() else {
        return;
    };
    let Some((mailbox, inbox)) = s.desktop.pending.take() else {
        return;
    };
    let dispatch = Arc::new(Dispatch {
        mailbox,
        commands: s.transport.commands.clone(),
        target: AtomicU64::new(0),
    });
    let native = Native::new(
        window,
        Arc::downgrade(&dispatch),
        #[cfg(windows)]
        s.desktop.window_controls.take().unwrap_or_default(),
    );
    let keys = shortcuts::Shortcuts::new(&s.settings, &dispatch);
    s.desktop.controls = Some(Box::new(Controls {
        inbox,
        dispatch,
        native,
        keys,
        opened_for: None,
        desktop_lyrics: supports(Feature::DesktopLyrics),
    }));
    s.desktop.menu.desktop_lyrics = strip_menu(s);
    s.desktop.refresh_menu(s.settings.sleep_timer);
    s.desktop.publish(s.desktop.now.is_some());
}

// Rune can replace the HWND under the same WindowHandle. Detach while the
// old handle is valid, before any player updates can reach the new window.
#[cfg(windows)]
pub(crate) fn release_window(s: &mut State) -> impl Fn(&rune::WindowHandle) + 'static {
    let controls = std::rc::Rc::downgrade(s.desktop.window_controls.get_or_insert_default());
    move |_| {
        if let Some(controls) = controls.upgrade() {
            controls.take();
        }
    }
}

#[cfg(windows)]
pub(crate) fn window_replaced(s: &mut State) {
    s.appearance.window_replaced();
    let d = &mut s.desktop;
    d.tray_hide.cancel();
    if let (Some(window), Some(c)) = (&d.window, &d.controls) {
        c.native.attach(window, Arc::downgrade(&c.dispatch));
        // The media card starts extrapolating again from this position.
        // The last controller event can predate the current UI clock.
        if let Some(now) = &mut d.now {
            now.position = std::time::Duration::from_millis(s.position_ms);
        }
        d.publish(true);
    }
}

fn strip_menu(s: &State) -> DesktopLyricsMenu {
    let strip = &s.settings.desktop_lyrics;
    DesktopLyricsMenu {
        offered: s.settings.lyrics
            && s.desktop
                .controls
                .as_ref()
                .is_some_and(|c| c.desktop_lyrics),
        on: strip.on,
        locked: strip.locked,
    }
}

pub(crate) fn can_hide(s: &State) -> bool {
    s.desktop.window.is_some()
        && s.desktop
            .controls
            .as_ref()
            .is_some_and(|c| c.native.has_tray())
}

/// A tray that never registered cannot be the only way back to the window.
pub(crate) fn start_in_tray(s: &mut State, app: rune::AppHandle<State>) {
    #[cfg(target_os = "linux")]
    if s.desktop
        .controls
        .as_ref()
        .is_some_and(|c| c.native.tray_registered.is_none())
    {
        s.desktop.waiting_for_tray = Some(app);
        return;
    }
    if !hide(s) {
        // A sign-in launch must not steal focus. Rune orders these requests
        // on the same handle, even for an initially hidden window.
        log!("no tray to start in: starting minimised");
        app.show();
        app.minimize();
    }
}

#[cfg(not(windows))]
pub(crate) use to_the_tray as to_tray;

#[cfg(windows)]
pub(crate) fn to_tray(s: &mut State) -> bool {
    if !can_hide(s) {
        return false;
    }
    // Let the close handler finish before minimising. A launch or Quit
    // already in the mailbox gets the last word in poll.
    s.desktop.tray_hide = tray_hide::Pending::Requested;
    (s.wake())();
    true
}

/// Closed to the tray. The first time it says where the player went.
pub(crate) fn to_the_tray(s: &mut State) -> bool {
    if !hide(s) {
        return false;
    }
    let playing = s.player.as_ref().is_some_and(|p| p.playing);
    if let Some(title) = tray_notice(s, playing) {
        let text = tr!("Right-click the tray icon to show the window or quit.");
        task::blocking_detached(&s.transport.runtime, move || {
            featherplay_platform::notify::notify(title, text);
        });
    }
    true
}

/// What the first close says, which is only once, also after a restart.
fn tray_notice(s: &mut State, playing: bool) -> Option<&'static str> {
    let shown = Change::TrayNoticeShown;
    if s.settings.tray_notice_shown || !s.send(Action::Account(AccountAction::Set(shown.clone()))) {
        return None;
    }
    shown.apply(&mut s.settings);
    Some(if playing {
        tr!("featherplay is still playing in the tray")
    } else {
        tr!("featherplay is still running in the tray")
    })
}

pub(crate) fn hide(s: &mut State) -> bool {
    if can_hide(s)
        && let Some(window) = &s.desktop.window
    {
        window.hide();
        s.desktop.hidden = true;
        return true;
    }
    false
}

#[cfg(windows)]
pub(crate) fn show_for_close(s: &mut State) {
    if s.desktop.hidden
        || s.desktop
            .window
            .as_ref()
            .is_some_and(|w| w.is_minimized() == Some(true))
    {
        show(s);
    } else {
        // Ask can be requested again before a one-time tray choice runs.
        s.desktop.tray_hide.cancel();
    }
}

pub(crate) fn show(s: &mut State) {
    s.leaving = None;
    crate::mini::close_unpinned(s);
    #[cfg(windows)]
    s.desktop.tray_hide.cancel();
    #[cfg(target_os = "linux")]
    {
        s.desktop.waiting_for_tray = None;
    }
    if let Some(window) = &s.desktop.window {
        #[cfg(windows)]
        if s.desktop.hidden && !s.wheel.reduced.get() {
            let _ = window.with_raw_handle(|raw| {
                featherplay_platform::window::Handle::from_raw(raw.as_raw())
                    .map(featherplay_platform::window::animate_return)
            });
        }
        window.open();
        if std::mem::take(&mut s.desktop.hidden) {
            crate::prepare::wake(s);
        }
        crate::art::wake(s);
    }
}

impl Desktop {
    fn take_quick(&mut self) -> bool {
        self.account_ready && std::mem::take(&mut self.pending_quick)
    }

    fn take_invite(&mut self) -> Option<u32> {
        if self.account_ready {
            self.invite.take()
        } else {
            None
        }
    }

    fn invalidate_target(&self) {
        if let Some(c) = &self.controls {
            c.dispatch.target.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn player(&mut self, p: &PlayerState, liked: bool) -> bool {
        let now = p.current.as_ref().map(|t| NowPlaying {
            speed: p.speed,
            ..now_playing(t, p.playing, p.position)
        });
        // Not for me also skips an entry, even if the song plays twice.
        if self.menu.liked != liked
            || self.entry != p.queue.current
            || self.now.as_ref().map(|n| &n.track_id) != now.as_ref().map(|n| &n.track_id)
        {
            self.invalidate_target();
        }
        self.entry = p.queue.current;
        self.menu.has_track = now.is_some();
        self.menu.playing = p.playing;
        self.menu.live = p.live();
        self.menu.has_previous = p.queue.has_previous;
        self.menu.has_upcoming = !p.upcoming.is_empty();
        self.menu.liked = liked;
        if let Some(np) = &now {
            self.menu.title.clone_from(&np.title);
            self.menu.artist.clone_from(&np.artist);
        } else {
            self.menu.title.clear();
            self.menu.artist.clear();
        }
        self.episode = crate::controls::order::is_episode(p.current.as_ref());
        self.list = (now.is_some() && !p.radio)
            .then_some(matches!(p.queue.playing_from.page, Some(Place::Album(_))));
        let changed = self.now != now;
        self.now = now;
        changed
    }

    fn refresh_menu(&mut self, enabled: bool) {
        self.menu.language = i18n::selected();
        self.menu.sleep = (enabled || self.timer.is_some()).then(|| SleepMenu {
            can_extend: self.timer.is_some_and(SleepState::can_extend),
            left: self.timer.map(|t| {
                if t.fading {
                    tr!("Fading out").into()
                } else if t.left.is_none() {
                    tr!("No time estimate yet").into()
                } else if self.episode {
                    crate::ui::times::episode_minutes(t.minutes.into(), false)
                } else {
                    tr!("{} min left", t.minutes)
                }
            }),
            list: self.list,
            episode: self.episode,
        });
    }

    fn publish(&mut self, player_changed: bool) {
        if let Some(c) = &mut self.controls {
            c.native
                .update(&self.menu, self.now.as_ref(), player_changed);
        }
    }
}

/// The menu has the like that the window shows, and a click there is for that.
fn sync_like(s: &mut State) {
    let liked = s.current().is_some_and(|t| t.like == LikeStatus::Like);
    let d = &mut s.desktop;
    if d.menu.liked != liked {
        d.menu.liked = liked;
        d.invalidate_target();
        d.publish(false);
    }
}

/// The same for Shuffle and Repeat, and for who may change them.
fn sync_order(s: &mut State) -> bool {
    let menu = &s.desktop.menu;
    let player = s.player.as_deref().filter(|p| p.current.is_some());
    let modes = player.map_or_else(Default::default, |p| (p.shuffle, p.repeat));
    let fixed = crate::rooms::following(s) || crate::imports::bar(s).is_some();
    if (menu.shuffle, menu.repeat, menu.fixed) == (modes.0, modes.1, fixed) {
        return false;
    }
    let menu = &mut s.desktop.menu;
    (menu.shuffle, menu.repeat) = modes;
    menu.fixed = fixed;
    true
}

pub(crate) fn event(s: &mut State, event: &UiEvent) {
    let liked = |p: &PlayerState| {
        let current = p.current.as_ref();
        current.is_some_and(|t| crate::menus::rating(s, t) == LikeStatus::Like)
    };
    let liked = matches!(event, UiEvent::Player(p) if liked(p));
    let d = &mut s.desktop;
    let player_changed = match event {
        UiEvent::Player(p) => d.player(p, liked),
        UiEvent::Sleep(timer) => {
            d.timer = *timer;
            false
        }
        UiEvent::Together(room) => {
            d.menu.room = room
                .as_ref()
                .filter(|r| r.phase != TogetherPhase::Lost)
                .map(|r| RoomMenu { host: r.host });
            false
        }
        UiEvent::Account { .. } => {
            d.account_ready = true;
            d.invalidate_target();
            return;
        }
        UiEvent::Identity(_) => return d.invalidate_target(),
        UiEvent::ShowWindow => {
            if d.window.is_some() {
                show(s);
            } else {
                d.initial.get_or_insert(Ask::Show);
            }
            return;
        }
        _ => return,
    };
    d.refresh_menu(s.settings.sleep_timer);
    d.publish(player_changed);
}

/// Forwarded launches and the first launch share the same dispatch path.
pub(crate) fn request(s: &mut State, ask: Ask) {
    s.desktop.initial = Some(ask);
    (s.wake())();
}

fn open(s: &mut State, ask: Ask) {
    match ask {
        Ask::Show => show(s),
        // The first Account event closes any detached search and clears
        // the search field. Remember the request until that reset is over.
        Ask::QuickSearch if !s.desktop.account_ready || s.desktop.pending_quick => {
            s.desktop.pending_quick = true;
        }
        Ask::QuickSearch => {
            crate::quick::pressed(s, s.desktop.focused && !s.desktop.hidden && !s.hidden);
        }
        Ask::Join(code) => {
            show(s);
            s.desktop.invite = Some(code);
        }
    }
}

pub(crate) fn poll(s: &mut State, tx: &mut rune::Tx) -> bool {
    if s.desktop.controls.is_none() {
        return false;
    }
    sync_like(s);
    if sync_order(s) {
        s.desktop.publish(false);
    }
    let mut changed = false;
    if let Some(ask) = s.desktop.initial.take() {
        open(s, ask);
        changed = true;
    }
    while let Some(request) = s
        .desktop
        .controls
        .as_ref()
        .and_then(|c| c.inbox.try_recv().ok())
    {
        match request {
            Request::Quit | Request::Tray(TrayEvent::Chose(TrayChoice::Quit), _) => {
                #[cfg(windows)]
                tray_hide::stop(s, tx);
                crate::placement::flush(s);
                tx.quit();
                return true;
            }
            Request::Open(ask) => {
                open(s, ask);
                changed = true;
            }
            Request::Tray(event, revision) => changed |= tray::handle(s, event, revision),
            #[cfg(target_os = "linux")]
            Request::TrayReady(registered) => {
                if let Some(c) = &mut s.desktop.controls {
                    c.native.tray_registered = Some(registered);
                    crate::search::tray_changed(s);
                }
                changed = true;
            }
        }
    }
    // A forwarded launch in the same batch cancels the startup hide.
    #[cfg(target_os = "linux")]
    if let Some(app) = s.desktop.waiting_for_tray.take() {
        start_in_tray(s, app);
    }
    if !crate::account::pending(s) && s.desktop.take_quick() {
        open(s, Ask::QuickSearch);
        changed = true;
    }
    // A cold-start invitation may arrive before the first account reset.
    if !crate::account::pending(s)
        && let Some(code) = s.desktop.take_invite()
    {
        crate::rooms::invite(s, u64::from(code));
        changed = true;
    }
    #[cfg(windows)]
    {
        changed |= tray_hide::poll(s, tx);
    }
    let strip = strip_menu(s);
    let d = &mut s.desktop;
    if d.menu.desktop_lyrics != strip
        || d.menu.language != i18n::selected()
        || d.menu.sleep.is_some() != (s.settings.sleep_timer || d.timer.is_some())
    {
        d.menu.desktop_lyrics = strip;
        d.refresh_menu(s.settings.sleep_timer);
        d.publish(false);
    }
    changed
}

pub(crate) fn stop(s: &mut State) {
    // Drop the native guards on the window thread, before controller shutdown.
    s.desktop = Desktop::default();
}

#[cfg(test)]
pub(crate) use tests::menu_player;

#[cfg(test)]
mod tests {
    use super::Desktop;

    #[test]
    fn startup_quick_search_survives_polls_before_the_first_account_reset() {
        let mut desktop = Desktop {
            pending_quick: true,
            ..Default::default()
        };
        assert!(!desktop.take_quick());
        desktop.account_ready = true;
        assert!(desktop.take_quick());
        assert!(!desktop.take_quick());
    }

    #[test]
    fn startup_invite_waits_for_the_first_account_reset_and_is_consumed_once() {
        let mut desktop = Desktop {
            invite: Some(1),
            ..Default::default()
        };
        assert_eq!(desktop.take_invite(), None);
        desktop.invite = Some(2);
        desktop.account_ready = true;
        assert_eq!(desktop.take_invite(), Some(2));
        assert_eq!(desktop.take_invite(), None);
    }

    /// Once for everybody, also for those the player before this one told.
    #[test]
    fn the_first_close_to_the_tray_says_where_the_player_is_and_only_that_one() {
        use super::{to_the_tray, tray_notice};
        use crate::{State, state, transport::Transport};
        use featherplay_controller::controller::{AccountAction, Action, Change};

        for (playing, title) in [
            (true, "featherplay is still playing in the tray"),
            (false, "featherplay is still running in the tray"),
        ] {
            let mut s = State::new(Transport::stalled(), state::bridge().1).started();
            let mut sent = s.transport.capture_actions();
            // Without an icon there is nowhere to go, and nothing to tell.
            assert!(!to_the_tray(&mut s));
            assert!(!s.settings.tray_notice_shown && sent.try_recv().is_err());
            assert_eq!(tray_notice(&mut s, playing), Some(title));
            assert!(matches!(
                sent.try_recv(),
                Ok(Action::Account(AccountAction::Set(Change::TrayNoticeShown)))
            ));
            assert!(s.settings.tray_notice_shown);
            assert_eq!(tray_notice(&mut s, playing), None);
            assert!(sent.try_recv().is_err());
        }
    }

    pub(crate) fn menu_player() -> Box<super::PlayerState> {
        use super::PlayerState;
        use featherplay_core::model::{LikeStatus, RepeatMode, Track, TrackId, VideoType};

        let song = Track {
            id: TrackId("song".into()),
            title: "Song".into(),
            artists: Vec::new(),
            album: None,
            duration: None,
            video_type: VideoType::Song,
            thumbnail: None,
            like: LikeStatus::Indifferent,
            like_known: false,
            episode: None,
            counterpart: None,
            library: None,
            explicit: false,
        };
        Box::new(PlayerState {
            format: None,
            current: Some(song),
            upcoming: Vec::new().into(),
            playing: false,
            audible: false,
            loading: false,
            position: std::time::Duration::ZERO,
            shuffle: false,
            repeat: RepeatMode::Off,
            radio: false,
            volume: 1.,
            volume_asked: 0,
            queue: Default::default(),
            speed: 1.,
            crossfade: None,
        })
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn not_for_me_cannot_skip_the_next_copy_of_the_same_song() {
        use super::{Controls, Dispatch, Mailbox, TrayChoice, TrayEvent, tray};
        use crate::{State, state, transport::Transport};
        use featherplay_controller::{
            catalog::Source,
            controller::{Action, UiEvent},
            fixtures::{FixtureSet, Fixtures},
        };
        use featherplay_core::queue::EntryId;
        use std::sync::{Arc, atomic::Ordering, mpsc};

        let mut s = State::new(Transport::stalled(), state::bridge().1).started();
        let fixtures = Fixtures::load_set(FixtureSet::Demo).unwrap();
        s.transport
            .catalog
            .set(Source::Fixtures(Arc::new(fixtures)));
        s.event(UiEvent::Account { signed_in: true });
        let mut actions = s.transport.capture_actions();
        let mut skipped =
            || std::iter::from_fn(|| actions.try_recv().ok()).any(|a| matches!(a, Action::Next));
        // Keep the real event path without registering any native callbacks.
        let (sender, inbox) = mpsc::channel();
        let dispatch = Arc::new(Dispatch {
            mailbox: Arc::new(Mailbox {
                sender,
                wake: Arc::new(|| {}),
            }),
            commands: s.transport.commands.clone(),
            target: Default::default(),
        });
        s.desktop.controls = Some(Box::new(Controls {
            inbox,
            dispatch: dispatch.clone(),
            native: Default::default(),
            keys: Default::default(),
            opened_for: None,
            desktop_lyrics: false,
        }));
        let target = || dispatch.target.load(Ordering::Relaxed);
        let mut player = menu_player();
        player.queue.current = Some(EntryId(1));
        s.event(UiEvent::Player(player.clone()));
        let opened = target();
        assert!(tray::handle(&mut s, TrayEvent::Menu, opened));
        player.position = std::time::Duration::from_secs(1);
        s.event(UiEvent::Player(player.clone()));
        assert_eq!(target(), opened, "playback alone must not cancel the menu");
        player.queue.current = Some(EntryId(2));
        s.event(UiEvent::Player(player));
        let press =
            |s: &mut State| tray::handle(s, TrayEvent::Chose(TrayChoice::NotForMe), target());
        let stale = press(&mut s);
        assert!(!skipped(), "the old menu skipped the second copy");
        assert!(!stale);
        assert!(tray::handle(&mut s, TrayEvent::Menu, target()));
        assert!(press(&mut s) && skipped(), "a fresh menu should skip it");
    }

    /// Shuffle and Repeat are changed by the keyboard and by a room as well.
    #[test]
    fn the_tray_menu_follows_shuffle_and_repeat_and_a_guest_changes_neither() {
        use super::{sync_order, tray::order};
        use crate::{State, rooms, state, transport::Transport};
        use featherplay_controller::controller::{Action, TogetherPhase, UiEvent};
        use featherplay_core::model::RepeatMode;

        let mut s = State::new(Transport::stalled(), state::bridge().1).started();
        let mut actions = s.transport.capture_actions();
        let menu = |s: &State| {
            let menu = &s.desktop.menu;
            (menu.shuffle, menu.repeat, menu.fixed)
        };
        s.player = Some(menu_player());
        assert!(!sync_order(&mut s), "nothing to tell of yet");

        let player = s.player.as_mut().unwrap();
        (player.shuffle, player.repeat) = (true, RepeatMode::One);
        assert!(sync_order(&mut s));
        assert_eq!(menu(&s), (true, RepeatMode::One, false));
        assert!(!sync_order(&mut s), "it is told once");
        assert!(order(&mut s, Action::SetShuffle(false)));
        assert!(matches!(actions.try_recv(), Ok(Action::SetShuffle(false))));

        // In a room that somebody else leads.
        let room = rooms::tests::room(false, TogetherPhase::Open);
        s.event(UiEvent::Together(Some(room)));
        sync_order(&mut s);
        let was = menu(&s);
        assert!(was.2);
        while actions.try_recv().is_ok() {}
        for action in [
            Action::SetShuffle(!was.0),
            Action::SetRepeat(RepeatMode::All),
        ] {
            assert!(!order(&mut s, action));
            assert!(actions.try_recv().is_err());
            assert_eq!(menu(&s), was);
        }
    }
}
