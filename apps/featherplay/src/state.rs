//! Application state belongs to the window thread. Workers only send owned results.
use std::cell::Cell;
use std::collections::HashSet;
use std::sync::{Arc, OnceLock, mpsc};
use std::time::{Duration, Instant};

use crate::{
    account, art, browse, controls, desktop, folders, home, i18n, lyrics, menus, mini, playlists,
    preferences, queue, rooms, search, stats,
    transport::{Transport, WindowStart},
    ui,
};
use featherplay_controller::catalog::Source;
use featherplay_controller::controller::{
    Action, Asked, PlayerState, PlayingFrom, QueueAction, UiEvent,
};
use featherplay_core::filters::ListenFilters;
use featherplay_core::model::{LikeStatus, PlaylistId, Track, TrackId, VideoType};
use featherplay_store::{Settings, ThemeMode};

pub(crate) type Wake = Arc<dyn Fn() + Send + Sync>;
type Update = Box<dyn FnOnce(&mut State) + Send>;

/// The controller may post before the native event loop starts. The initial poll
/// drains those messages, then the installed waker handles subsequent ones.
pub(crate) fn bridge() -> (Wake, Arc<OnceLock<Wake>>) {
    let slot = Arc::new(OnceLock::<Wake>::new());
    let target = slot.clone();
    (
        Arc::new(move || {
            if let Some(wake) = target.get() {
                wake();
            }
        }),
        slot,
    )
}

#[derive(Clone)]
pub(crate) struct Post {
    output: mpsc::Sender<Update>,
    wake: Wake,
}
impl Post {
    pub fn send(&self, update: impl FnOnce(&mut State) + Send + 'static) {
        if self.output.send(Box::new(update)).is_ok() {
            (self.wake)();
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Page {
    Home,
    Explore,
    Library,
    Search,
    List,
    Lyrics,
    Settings,
    Account,
    Room,
    NowPlaying,
    History,
    Stats,
    /// Playlists out of a file.
    Import,
}

impl Page {
    pub(crate) fn is_stage(self) -> bool {
        matches!(self, Self::NowPlaying | Self::Lyrics)
    }
}

struct Crossing {
    next: Box<PlayerState>,
    /// On the frame clock, with the colour that turns around it.
    at: f64,
    /// When the player reported `next`. Its position runs on real time.
    sampled: Instant,
}

impl Crossing {
    fn position(&self, now: Instant) -> Duration {
        if self.next.audible {
            Duration::from_millis(clock(
                &self.next,
                now.saturating_duration_since(self.sampled),
            ))
        } else {
            self.next.position
        }
    }
}

pub(crate) struct State {
    pub player: Option<Box<PlayerState>>,
    pub position_ms: u64,
    pub settings: Settings,
    pub frosted: Cell<bool>,
    pub front: crate::frosted::Front,
    pub(crate) renderer: crate::renderer::RendererSwitch,
    pub transport: Transport,
    pub signed_in: bool,
    /// What is in front: the song's view, or the library's page. Only `show`
    /// sets it, together with the scene.
    pub page: Page,
    pub theme: ui::Theme,
    /// The same choice of colours for the screens of the new design.
    pub(crate) look: ui::look::Look,
    palette: ui::motion::Palette,
    pub browse: Box<browse::Browse>,
    pub home: Box<home::Home>,
    pub page_retry: Option<Box<browse::recovery::Recovery>>,
    pub search: search::Search,
    pub queue: queue::Queue,
    pub playing: crate::playing::Playing,
    pub wheel: crate::wheel::Wheel,
    pub(crate) scene: crate::scene::Scene,
    pub sidebar: crate::shell::Sidebar,
    pub(crate) press: crate::carry::Press,
    pub rise: crate::shell::Rise,
    // Narrow windows show Up next in place of the page. That temporary
    // choice belongs to the current view, separate from both saved panels.
    compact_queue: Cell<Option<bool>>,
    /// It was open there when the window became wide, and stays so on the song's page or
    /// on the others, whatever is saved for that.
    kept_queue: Cell<Option<bool>>,
    /// How often something arrived from outside the window.
    #[cfg(all(test, feature = "probe"))]
    pub(crate) heard: usize,
    /// Whether a view has been laid out, so that a window made narrow is told from one
    /// that starts so.
    laid_out: Cell<bool>,
    pub lyrics: Box<lyrics::Lyrics>,
    pub song: Box<crate::song::Song>,
    pub rooms: Box<rooms::Rooms>,
    pub account: account::Account,
    pub preferences: Box<preferences::Preferences>,
    pub recovery: preferences::recovery::Recovery,
    pub menus: menus::Menus,
    pub presses: crate::ui::parts::pop::Presses,
    pub held: crate::ui::parts::menu::Held,
    /// The button that a press gave the focus, if it is one that only shows with the pointer.
    pub held_tool: Option<String>,
    /// The title whose explanation is open.
    pub(crate) info: Option<&'static str>,
    /// The switch that is pressed now, or whose row is.
    pub held_switch: Option<String>,
    /// The answers whose knob is in somebody's hand, and where its middle is.
    pub dragged_answer: Option<(String, f32)>,
    /// Those that can change without a press on them, as they were in the last frame.
    switched: [Option<bool>; 6],
    /// The number of the last change of the volume by this window.
    volume_asked: u64,
    pub art: art::Artwork,
    pub desktop: desktop::Desktop,
    #[cfg(not(feature = "probe"))]
    pub placement: crate::placement::Placement,
    #[cfg(not(feature = "probe"))]
    pub appearance: crate::appearance::Appearance,
    #[cfg(windows)]
    pub chrome: crate::chrome::Chrome,
    pub controls: Box<controls::Controls>,
    pub keep_awake: crate::keep_awake::KeepAwake,
    pub(crate) prepare: crate::prepare::Prepare,
    pub playlists: Box<playlists::Playlists>,
    pub folders: Box<folders::Folders>,
    pub imports: Box<crate::imports::Imports>,
    pub stats: Box<stats::Stats>,
    pub mini: Box<mini::Mini>,
    pub quick: Box<crate::quick::Host>,
    pub filters: ListenFilters,
    pub refused: HashSet<TrackId>,
    pub focus_search: bool,
    pub quit: bool,
    pub confirm_close: bool,
    pub close_song: Option<Box<Track>>,
    pub remember_close: bool,
    /// To the tray, once the question has gone.
    pub(crate) leaving: Option<Box<crate::shell::Leaving>>,
    /// With the number of the message that offers it.
    pub undo: Option<(u64, Arc<crate::undo::Undo>)>,
    pub messages: Box<crate::messages::Messages>,
    /// The frame clock at the latest poll.
    pub clock: f64,
    pub waker: Arc<OnceLock<Wake>>,
    pub system_dark: bool,
    pub system_contrast: Option<rune::SystemContrast>,
    pub hidden: bool,
    #[cfg(not(feature = "probe"))]
    pub(crate) unseen: Option<Box<crate::unseen::Unseen>>,
    #[cfg(feature = "probe")]
    pub preview: Option<crate::probe::Preview>,
    /// The small windows lie on a picture, as on a desktop.
    #[cfg(feature = "probe")]
    pub desk: bool,
    /// The zoom that the probe's last view was drawn at.
    #[cfg(feature = "probe")]
    pub drawn: std::cell::Cell<Option<f32>>,
    #[cfg(feature = "probe")]
    pub gallery: Option<Box<crate::probe::gallery::Gallery>>,
    origin: Arc<Source>,
    /// Whose pages these are (`Catalog::login`).
    login: u64,
    language: i18n::Language,
    history: Vec<browse::Visit>,
    forward: Vec<browse::Visit>,
    post: Post,
    inbox: mpsc::Receiver<Update>,
    sampled: Instant,
    initialized: bool,
    /// Let go of what the last page drew with, once the next one is in the state.
    cold_trim: bool,
    crossing: Option<Crossing>,
}

// A start keeps several copies of the state on the main thread's stack (in a
// debug build one in every frame it passes), and every runtime holds one. The
// large parts are boxed; this keeps it that way.
const _: () = assert!(std::mem::size_of::<State>() <= 12 * 1024);

impl State {
    pub fn new(window: WindowStart, waker: Arc<OnceLock<Wake>>) -> Self {
        let WindowStart {
            transport,
            settings,
            language,
        } = window;
        #[cfg(not(feature = "probe"))]
        if let Some(themes) = ui::read_themes(&featherplay_store::Paths::resolve().themes(), false)
        {
            ui::use_themes(themes);
        }
        let theme = ui::Theme::new(&settings, settings.theme != ThemeMode::Light);
        let origin = Arc::new(Source::Unreachable);
        let (output, inbox) = mpsc::channel();
        let slot = waker.clone();
        let post = Post {
            output,
            wake: Arc::new(move || {
                if let Some(wake) = slot.get() {
                    wake();
                }
            }),
        };
        Self {
            player: None,
            position_ms: 0,
            settings,
            transport,
            signed_in: false,
            page: Page::Home,
            look: ui::look::Look::new(&theme),
            theme,
            palette: Default::default(),
            origin,
            language,
            waker,
            post,
            inbox,
            sampled: Instant::now(),
            login: 0,
            history: Vec::new(),
            forward: Vec::new(),
            initialized: false,
            cold_trim: false,
            crossing: None,
            focus_search: false,
            quit: false,
            compact_queue: Cell::new(None),
            kept_queue: Cell::new(None),
            #[cfg(all(test, feature = "probe"))]
            heard: 0,
            laid_out: Cell::new(false),
            frosted: Cell::new(false),
            front: Default::default(),
            renderer: Default::default(),
            confirm_close: false,
            close_song: None,
            remember_close: true,
            leaving: None,
            messages: Default::default(),
            clock: 0.,
            undo: None,
            system_dark: true,
            system_contrast: None,
            hidden: false,
            #[cfg(not(feature = "probe"))]
            unseen: None,
            #[cfg(feature = "probe")]
            preview: None,
            #[cfg(feature = "probe")]
            desk: false,
            #[cfg(feature = "probe")]
            drawn: Default::default(),
            #[cfg(feature = "probe")]
            gallery: None,
            browse: Default::default(),
            home: Default::default(),
            page_retry: None,
            search: Default::default(),
            queue: Default::default(),
            playing: Default::default(),
            wheel: Default::default(),
            press: Default::default(),
            scene: Default::default(),
            sidebar: Default::default(),
            rise: Default::default(),
            lyrics: Default::default(),
            song: Default::default(),
            rooms: Default::default(),
            account: Default::default(),
            preferences: Default::default(),
            recovery: Default::default(),
            menus: Default::default(),
            presses: Default::default(),
            held: Default::default(),
            held_tool: None,
            info: None,
            held_switch: None,
            dragged_answer: None,
            switched: [None; 6],
            volume_asked: 0,
            art: Default::default(),
            desktop: Default::default(),
            #[cfg(not(feature = "probe"))]
            placement: Default::default(),
            #[cfg(not(feature = "probe"))]
            appearance: Default::default(),
            #[cfg(windows)]
            chrome: Default::default(),
            controls: Default::default(),
            keep_awake: Default::default(),
            prepare: Default::default(),
            playlists: Default::default(),
            folders: Default::default(),
            imports: Default::default(),
            stats: Default::default(),
            mini: Default::default(),
            quick: Default::default(),
            filters: Default::default(),
            refused: HashSet::new(),
        }
    }

    pub fn post(&self) -> Post {
        self.post.clone()
    }

    /// The song is here now, however long the test took to get to it.
    #[cfg(all(test, feature = "probe"))]
    pub(crate) fn song_is_at(&mut self, ms: u64) {
        if let Some(p) = self.player.as_mut() {
            p.position = Duration::from_millis(ms);
            self.sampled = Instant::now();
        }
    }

    /// Hold a fixture request's reply across a change of account, without
    /// depending on how quickly the worker answers or draining other posts.
    #[cfg(all(test, feature = "probe"))]
    pub(crate) fn hold_reply(&mut self, ask: impl FnOnce(&mut State)) -> Update {
        self.capture_replies(ask)
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
    }

    /// Capture every posted update triggered by `ask` in arrival order.
    #[cfg(all(test, feature = "probe"))]
    pub(crate) fn capture_replies(
        &mut self,
        ask: impl FnOnce(&mut State),
    ) -> mpsc::Receiver<Update> {
        let (output, replies) = mpsc::channel();
        let previous = std::mem::replace(&mut self.post.output, output);
        ask(self);
        self.post.output = previous;
        replies
    }

    pub fn wake(&self) -> Wake {
        self.post.wake.clone()
    }
    pub fn tr(&self, msg: &'static str) -> String {
        self.language.tr(msg)
    }
    pub fn current(&self) -> Option<&Track> {
        self.menus
            .rated_track
            .as_deref()
            .or_else(|| self.player.as_ref()?.current.as_ref())
    }
    pub fn source(&self) -> Arc<Source> {
        self.origin.clone()
    }
    /// Whether this button stays though the pointer has left (`ui::parts::keeps`).
    pub(crate) fn holds(&self, tool: &str) -> bool {
        self.held_tool.as_deref() == Some(tool)
    }

    pub fn following(&self) -> bool {
        rooms::following(self)
    }

    pub fn ready(&self) -> bool {
        self.initialized
    }

    /// As if its controller had started.
    #[cfg(all(test, not(feature = "probe")))]
    pub(crate) fn started(mut self) -> Self {
        self.initialized = true;
        self
    }

    fn allowed(&self, page: Page) -> bool {
        match page {
            Page::Stats => self.settings.keep_listening_stats,
            Page::Lyrics => self.settings.lyrics,
            _ => true,
        }
    }

    /// The page of the library, also while the song covers it.
    pub(crate) fn library(&self) -> Page {
        self.scene.library()
    }

    /// Put a page on screen without starting any of its work.
    pub(crate) fn show(&mut self, page: Page) {
        use crate::scene::{Place, View};
        match page {
            Page::NowPlaying => self.scene.open(Place::Whole, View::Cover),
            Page::Lyrics => self.scene.open(Place::Whole, View::Lyrics),
            _ => {
                if self.library() != page || !self.scene.loaded() {
                    self.scene.enter(page);
                }
                if self.scene.place() == Place::Whole {
                    self.scene.close();
                }
            }
        }
        self.page = page;
    }

    pub fn navigate(&mut self, page: Page) {
        // Settings, the sidebar and signed-out pages go straight to sign-in.
        if page == Page::Account && !self.signed_in && !account::pending(self) {
            account::sign_in(self);
        } else {
            self.navigate_with(page, |_| {});
        }
    }

    pub fn navigate_with(&mut self, page: Page, prepare: impl FnOnce(&mut browse::Browse)) {
        if (account::pending(self) && page != Page::Account) || !self.allowed(page) {
            return;
        }
        // The cover and lyrics are two views of one history entry.
        if (self.page != page && !(self.page.is_stage() && page.is_stage()))
            || matches!(page, Page::List | Page::Search)
        {
            self.remember_page();
        }
        if !page.is_stage() {
            home::page_left(&mut self.home);
        }
        prepare(&mut self.browse);
        self.enter(page);
    }

    pub(crate) fn remember_page(&mut self) {
        self.forward.clear();
        if self.history.len() == 64 {
            self.history.remove(0);
        }
        self.history.push(browse::Visit::capture(self));
    }

    pub(crate) fn clear_forward(&mut self) {
        self.forward.clear();
    }

    pub fn can_back(&self) -> bool {
        self.page != Page::Home || self.history.iter().any(|v| self.allowed(v.page))
    }

    pub fn can_forward(&self) -> bool {
        self.forward.iter().any(|v| self.allowed(v.page))
    }

    pub(crate) fn playlist_deleted(&mut self, id: &PlaylistId) {
        self.browse.forget_playlist(id);
        self.browse.drop_card(&id.0);
        self.history.retain(|v| !v.is_playlist(id));
        self.forward.retain(|v| !v.is_playlist(id));
        // The reply may arrive after navigation, even during a new load of
        // the same playlist. Match the route independently of the rows.
        if browse::Visit::capture(self).is_playlist(id) {
            self.return_to_previous(false);
        } else if self.library() == Page::Library {
            browse::refresh(self);
        }
    }

    pub fn back(&mut self) {
        if self.sidebar.open {
            crate::shell::close_sidebar(self);
            return;
        }
        if account::pending(self) {
            return;
        }
        if menus::close(self) || search::dismiss(self) || lyrics::back_from_full_screen(self) {
            return;
        }
        if self.queue_sheet_open() {
            self.toggle_queue();
            return;
        }
        self.return_to_previous(true);
    }

    /// Search needs the field now, even while the host still reports full
    /// screen. Back would spend this press on the window change alone.
    pub(crate) fn uncover_for_search(&mut self) {
        if self.page.is_stage() {
            lyrics::exit_immersive(self);
            self.scene.forget_opener();
            self.return_to_previous(true);
        }
    }

    fn return_to_previous(&mut self, remember_current: bool) {
        while let Some(previous) = self.history.pop() {
            if self.allowed(previous.page) {
                if remember_current {
                    self.forward.push(browse::Visit::capture(self));
                }
                self.revisit(previous);
                return;
            }
        }
        self.enter(Page::Home);
    }

    /// Go to a page of the history. Under the song it is still there as it
    /// was. Otherwise it is entered again and scrolled to where it was left.
    fn revisit(&mut self, visit: browse::Visit) {
        if self.page.is_stage() && visit.is_under(self) {
            return self.uncover();
        }
        if !visit.page.is_stage() {
            home::page_left(&mut self.home);
        }
        let spot = visit.spot();
        let stats = visit.stats;
        let (page, explore) = visit.restore(&mut self.browse, self.wheel.bar_top.get());
        self.enter_tab(page, explore, stats);
        if !page.is_stage() {
            self.scene.restore(&spot);
            if page == Page::Settings {
                preferences::find_again(self, spot.find());
            }
        }
    }

    fn uncover(&mut self) {
        self.dismiss_overlays();
        self.wheel.stop();
        self.scene.close_sheet(true);
        let page = self.library();
        lyrics::entering(self, page);
        self.show(page);
        // Playing and rating songs changes these. They stay as they are until
        // the answer comes.
        match page {
            Page::Home | Page::Explore | Page::History => home::uncovered(self),
            Page::Library => browse::refresh(self),
            Page::Stats => stats::uncovered(self),
            Page::Account => account::enter(self),
            _ => {}
        }
        self.sync_panels();
        crate::imports::page_changed(self);
        crate::prepare::page_changed(self);
        self.cold_trim = true;
    }

    /// Escape takes the song back one step before it leaves the page.
    pub fn escape(&mut self) {
        let beside = self.scene.place() == crate::scene::Place::Beside;
        if beside && !self.sidebar.open && !self.queue_sheet_open() {
            self.scene.close();
        } else {
            self.back();
        }
    }

    pub fn forward(&mut self) {
        if account::pending(self) {
            return;
        }
        while let Some(next) = self.forward.pop() {
            if self.allowed(next.page) {
                self.history.push(browse::Visit::capture(self));
                self.revisit(next);
                break;
            }
        }
    }

    pub(crate) fn queue_sheet_open(&self) -> bool {
        self.compact_queue.get() == Some(true)
    }

    pub fn hide_compact_queue(&mut self) {
        if let Some(open) = self.compact_queue.get_mut() {
            *open = false;
        }
    }

    fn enter(&mut self, page: Page) {
        self.enter_tab(page, None, None);
    }

    /// A question stands over the window until it is answered.
    pub(crate) fn asking(&self) -> bool {
        self.confirm_close
            || account::asks_out(self)
            || rooms::asks(self)
            || preferences::package::asks(self)
    }

    pub(crate) fn dismiss_overlays(&mut self) {
        crate::shell::leave_sidebar(self);
        self.hide_compact_queue();
        // These are drawn over every layer, so they would stay over the song.
        browse::close_sort(self);
        home::close_menus(self);
        crate::imports::close_menu(self);
        self.info = None;
        preferences::close_dropdown(self);
        account::close_menu(self);
        menus::close(self);
    }

    fn enter_tab(
        &mut self,
        page: Page,
        explore: Option<home::Tab>,
        stats: Option<stats::Position>,
    ) {
        self.dismiss_overlays();
        self.wheel.stop();
        if self.page != page {
            self.scene
                .close_sheet(self.page.is_stage() || page.is_stage());
        }
        lyrics::entering(self, page);
        art::forget_failed(self);
        if page.is_stage() {
            // The library stays as it is under the song.
            search::dismiss(self);
            if !self.scene.loaded() {
                home::enter(self, page, None);
            }
            self.show(page);
        } else {
            let left = self.library();
            if left == Page::Settings && page != Page::Settings {
                preferences::leave(self);
            }
            if left == Page::Room && page != Page::Room {
                rooms::dismiss(self);
            }
            if self.initialized {
                if self.scene.loaded() {
                    self.cold_trim = true;
                }
                let liked = browse::liked_is_open(self);
                self.rise.enter(self.page, page, liked);
                self.rise.visit(left, page);
            }
            // Even the same page starts again from the top.
            self.scene.enter(page);
            self.show(page);
            search::page_changed(self);
            home::enter(self, page, explore);
            browse::enter(self, page);
            if page == Page::Account {
                account::enter(self);
            }
            if page == Page::Stats {
                stats::open(self, stats);
            }
        }
        self.sync_panels();
        crate::imports::page_changed(self);
        crate::prepare::page_changed(self);
    }

    fn sync_panels(&mut self) {
        queue::sync(self);
        lyrics::sync(self);
    }

    /// The size class of the window, as the last view found it.
    pub fn class(&self) -> ui::size::Class {
        self.scene.class()
    }

    pub fn queue_layout(&self, compact: bool) {
        let starts = !self.laid_out.replace(true);
        if compact != self.compact_queue.get().is_some() {
            let open = self.queue_visible();
            // What is open takes the other shape. A window that starts narrow
            // starts without it.
            self.compact_queue.set(compact.then_some(open && !starts));
            self.kept_queue.set(None);
            if open && !compact && !self.queue_visible() {
                self.kept_queue.set(Some(self.page.is_stage()));
            }
            // Crossing the compact breakpoint can hide the lyrics pane
            // without any navigation, controller action or queue toggle.
            if open != self.queue_visible() {
                if !open {
                    self.front.restore_queue();
                }
                self.post().send(State::sync_panels);
            }
        }
    }

    pub fn queue_visible(&self) -> bool {
        self.queue_visible_on(self.page.is_stage())
    }

    pub(crate) fn queue_visible_on(&self, stage: bool) -> bool {
        let open = self.queue_open_on(stage);
        self.compact_queue.get().unwrap_or(open)
    }

    /// Whether a wide window has it open, on the song's page or on the others.
    pub(crate) fn queue_open_on(&self, stage: bool) -> bool {
        let saved = if stage {
            self.settings.nowplaying_side_open
        } else {
            self.settings.queue_open
        };
        saved || self.kept_queue.get() == Some(stage)
    }

    /// The keyboard has it at once.
    pub(crate) fn toggle_queue_by(&mut self, tx: &rune::Tx) {
        self.scene.by_key = tx.press_point().is_none();
        self.toggle_queue();
    }

    pub fn toggle_queue(&mut self) {
        if account::pending(self) {
            return;
        }
        if let Some(open) = self.compact_queue.get_mut() {
            *open = !*open;
            self.sync_panels();
            return;
        }
        let open = !self.queue_visible();
        let now = self.page.is_stage();
        let command = if now {
            QueueAction::SidePanelOpen(open)
        } else {
            QueueAction::PanelOpen(open)
        };
        if self.send(Action::Queue(command)) {
            self.kept_queue.set(None);
            if now {
                self.settings.nowplaying_side_open = open;
            } else {
                self.settings.queue_open = open;
            }
            self.sync_panels();
        }
    }

    pub fn open_track_menu(&mut self, track: Track, source: Arc<Source>) {
        menus::open(self, track, source);
    }
    // A standalone music pick starts immediately, then fills the radio.
    // Album, playlist and podcast selections keep their own boundaries.
    pub fn pick_song(&mut self, track: Track, source: Arc<Source>) -> bool {
        let radio = radio_seed(&track);
        self.edit_queue(
            QueueAction::PlayFrom {
                from: featherplay_controller::controller::playing_from(
                    std::slice::from_ref(&track),
                    0,
                    radio,
                ),
                tracks: vec![track],
                start: 0,
                radio,
            },
            source,
        )
    }

    pub fn play_tracks(&mut self, tracks: Vec<Track>, start: usize, source: Arc<Source>) -> bool {
        let Some(track) = tracks.get(start) else {
            return false;
        };
        let from = if tracks.len() == 1 && track.video_type == VideoType::Episode {
            PlayingFrom::episode(track)
        } else {
            PlayingFrom::named(track.title.clone())
        };
        self.edit_queue(
            QueueAction::PlayFrom {
                tracks,
                start,
                radio: false,
                from,
            },
            source,
        )
    }

    pub fn play_radio(&mut self, track: &Track, source: Arc<Source>) -> bool {
        if !radio_seed(track) || !self.transport.catalog.accepts_write(&source) {
            return false;
        }
        if self.following() {
            rooms::blocked_pick(self);
            return false;
        }
        self.send(Action::Radio {
            seed: track.id.clone(),
            origin: source,
            request: self.transport.catalog.request_play(),
        })
    }

    pub fn rate(&mut self, track: &Track, rating: LikeStatus, source: Arc<Source>) -> bool {
        menus::rate(self, &track.id, rating, source)
    }

    pub fn edit_queue(&mut self, edit: QueueAction, source: Arc<Source>) -> bool {
        self.edit_queue_with_entries(edit, source, Vec::new())
    }

    pub(crate) fn edit_queue_with_entries(
        &mut self,
        edit: QueueAction,
        source: Arc<Source>,
        playlist: Vec<Option<featherplay_ytm::EntryId>>,
    ) -> bool {
        if !self.transport.catalog.accepts_write(&source) {
            return false;
        }
        let shown = self
            .player
            .as_ref()
            .map(|p| p.upcoming.clone())
            .unwrap_or_default();
        self.queue.asked += 1;
        let number = self.queue.asked;
        self.send(Action::QueueFrom(
            edit,
            source,
            Asked {
                shown,
                number,
                playlist,
            },
        ))
    }

    // The engine has already switched songs while the UI holds the
    // outgoing title. Seek from the same clock we reveal on interruption.
    pub fn seek_by(&mut self, delta_ms: i64) {
        self.seek(self.landing_at().saturating_add_signed(delta_ms));
    }

    /// Seeks to the end of whichever song that turns out to be.
    pub const END: u64 = u64::MAX;

    /// Whether the next song plays already while this one is shown.
    pub fn crosses(&self) -> bool {
        self.crossing.is_some()
    }

    /// The song a seek lands in.
    pub fn lands(&self) -> Option<&Track> {
        self.crossing
            .as_ref()
            .map_or_else(|| self.current(), |held| held.next.current.as_ref())
    }

    /// A drag belongs to one queue entry, even if the song plays twice.
    pub(crate) fn landing_entry(&self) -> Option<featherplay_core::queue::EntryId> {
        self.crossing
            .as_ref()
            .map(|held| &held.next)
            .or(self.player.as_ref())?
            .queue
            .current
    }

    /// The length of the song a seek lands in.
    pub fn landing(&self) -> Option<u64> {
        self.lands().and_then(|t| t.duration).map(millis)
    }

    #[cfg(any(
        all(test, feature = "probe"),
        not(any(feature = "probe", target_os = "linux"))
    ))]
    pub(crate) fn tray_position(&self) -> Duration {
        let at = self.playing_clock().map_or(self.position_ms, |(_, ms)| ms);
        Duration::from_millis(at)
    }

    /// The bar may be asleep when the tray asks for the song's position.
    fn playing_clock(&self) -> Option<(&PlayerState, u64)> {
        let p = self.player.as_deref()?;
        (p.audible && p.playing && !p.loading && p.live().is_none())
            .then(|| (p, clock(p, self.sampled.elapsed())))
    }

    /// Where that one is now.
    pub fn landing_at(&self) -> u64 {
        self.crossing.as_ref().map_or_else(
            || self.position_ms,
            |held| millis(held.position(Instant::now())),
        )
    }

    pub fn seek(&mut self, ms: u64) {
        let end = self.landing();
        if end.is_none() && ms == Self::END {
            return;
        }
        let target = Duration::from_millis(end.map_or(ms, |end| ms.min(end)));
        self.send(Action::SeekTo(target));
    }

    /// Goes over to the next song of a crossfade before the middle of it.
    pub fn meet(&mut self) {
        if self.crossing.is_some() || art::next_turn(self).is_some() {
            self.finish_crossing(Instant::now());
            art::end_turn(self, None);
            self.update_theme();
        }
    }

    pub fn send(&mut self, action: Action) -> bool {
        if (matches!(action, Action::Next) && self.player.as_ref().is_some_and(|p| !p.can_next()))
            || (matches!(action, Action::Previous)
                && self.player.as_ref().is_some_and(|p| !p.can_previous()))
            || (matches!(action, Action::SeekTo(_)) && self.lands().is_some_and(Track::is_live))
            || (matches!(action, Action::Toggle) && self.live().is_some_and(|s| s.ended()))
        {
            return false;
        }
        if !self.ready() || !account::permit(self, &action) || !rooms::permit(self, &action) {
            return false;
        }
        let mut action = match action {
            Action::Playlist(command) => Action::PlaylistFrom(command, self.source()),
            Action::Rate(id, rating) => {
                let source = self.source();
                return menus::rate(self, &id, rating, source);
            }
            Action::SetVolume { value, save, .. } => {
                self.volume_asked += 1;
                let asked = self.volume_asked;
                Action::SetVolume { value, save, asked }
            }
            other => other,
        };
        if let Action::QueueFrom(edit, ..) | Action::Queue(edit) = &mut action
            && let QueueAction::PlayFrom { from, .. }
            | QueueAction::RadioFrom { from, .. }
            | QueueAction::Extend { from, .. } = edit
        {
            self.browse.saves.mend_source(from);
        }
        match &action {
            Action::QueueFrom(QueueAction::RadioFrom { from, .. }, ..)
            | Action::Queue(QueueAction::RadioFrom { from, .. })
            | Action::QueueFrom(QueueAction::PlayFrom { from, .. }, ..)
            | Action::Queue(QueueAction::PlayFrom { from, .. }) => {
                home::queue_started(&mut self.home, from.page.clone());
                self.transport.catalog.replace_queue();
            }
            Action::QueueFrom(QueueAction::Chapter(track, _), ..)
                if self.current().is_some_and(|t| t.id == track.id) => {}
            Action::QueueFrom(QueueAction::Chapter(..), ..) | Action::Play { .. } => {
                home::queue_started(&mut self.home, None);
                self.transport.catalog.replace_queue();
            }
            Action::Radio { .. } => home::queue_started(&mut self.home, None),
            Action::QueueFrom(QueueAction::Replay(_) | QueueAction::SkipTo(_), ..)
            | Action::Next
            | Action::Previous
            | Action::BackTo { .. } => {
                self.transport.catalog.request_play();
            }
            _ => {}
        }
        if matches!(&action, Action::SeekTo(_) | Action::Toggle) {
            self.meet();
        }
        if let Some(p) = self.player.as_mut() {
            match &action {
                Action::SeekTo(pos) => {
                    p.position = *pos;
                    self.position_ms = millis(*pos);
                    self.sampled = Instant::now();
                }
                Action::SetVolume { value, .. } => p.volume = *value,
                Action::SetShuffle(on) => p.shuffle = *on,
                Action::SetRepeat(mode) => p.repeat = *mode,
                _ => {}
            }
        }
        crate::playing::asks(self, &action);
        if self.transport.actions.send(action).is_ok() {
            true
        } else {
            crate::playing::forget(self);
            self.notice(self.tr("The player stopped working. Restart featherplay."));
            false
        }
    }

    pub fn quit(&mut self) {
        self.quit = true;
        (self.post.wake)();
    }

    /// Rune calls this when a quit starts, and never drops the state after it. Windows also
    /// starts one to ask whether it may shut down, and can call that off: only save here.
    /// `transport::last` stops the player.
    pub(crate) fn on_quit(&mut self) {
        self.save_last();
        #[cfg(all(windows, not(feature = "probe")))]
        self.account.cancel();
        #[cfg(all(target_os = "macos", not(feature = "probe")))]
        {
            desktop::stop(self);
            if let Err(e) = self.transport.stop() {
                featherplay_controller::log!("{e}");
            }
            featherplay_controller::diagnostics::flush();
        }
    }

    fn save_last(&mut self) {
        crate::imports::finish(self);
        controls::flush_volume(self);
        home::save_last(self);
        #[cfg(not(feature = "probe"))]
        {
            lyrics::flush_place(self);
            crate::placement::flush(self);
        }
    }

    fn reset_account(&mut self) {
        self.origin = Arc::new(if account::pending(self) {
            Source::Unreachable
        } else {
            self.transport.catalog.source()
        });
        self.crossing = None;
        self.history.clear();
        self.forward.clear();
        // What was said, and what a hand holds, is of the last account.
        self.messages.hush();
        self.press = Default::default();
        search::reset(self);
        crate::quick::reset(self);
        menus::close(self);
        browse::reset(self);
        home::reset(self);
        folders::reset(self);
        art::reset(self);
        stats::reset(self);
        lyrics::reset(self);
        let mut library = self.library();
        if matches!(
            library,
            Page::List | Page::Search | Page::History | Page::Stats
        ) {
            library = Page::Home;
        }
        self.scene.forget(library);
        if !self.page.is_stage() {
            self.page = library;
        }
        self.cold_trim = true;
    }

    /// Whether the window went out of sight, or came back, since this was last asked.
    fn notice_hidden(&mut self, tx: &mut rune::Tx) -> bool {
        let window = self.desktop.window.as_ref();
        let hidden = self.desktop.hidden || window.is_some_and(|w| w.is_minimized() == Some(true));
        if hidden == self.hidden {
            return false;
        }
        self.hidden = hidden;
        self.sync_panels();
        #[cfg(not(feature = "probe"))]
        if !hidden {
            preferences::shown(self);
            preferences::refresh_themes(self);
        }
        if !hidden {
            art::wake(self);
        } else {
            self.browse.clear_pages();
            self.song.trim();
            self.send(Action::TrimMemory);
            tx.request_cold_trim();
        }
        true
    }

    /// The window out of sight has given its graphics back.
    #[cfg_attr(
        any(feature = "probe", not(any(windows, target_os = "linux"))),
        allow(dead_code)
    )]
    pub(crate) fn graphics_went(&mut self, tx: &mut rune::Tx) {
        // No poll may have run since the window went out of sight.
        self.notice_hidden(tx);
        if self.hidden {
            browse::recovery::poll(self);
            // Before the covers go too, so that the later line shows the difference.
            #[cfg(not(feature = "probe"))]
            crate::unseen::say(self, "graphics given back");
            art::sleep(self);
            self.send(Action::TrimMemory);
            tx.request_cold_trim();
        }
    }

    pub(crate) fn secondary_visible(&self) -> bool {
        mini::is_open(self) || lyrics::desktop_visible(self)
    }

    // The engine switches its queue on the first sample. Keep the louder song
    // on screen until the equal-power crossing, including its running clock.
    fn project_player(&mut self, next: Box<PlayerState>, now: Instant) -> Option<Box<PlayerState>> {
        let frame = self.clock;
        let pending = self.crossing.take();
        // The field keeps moving after the held state has been delivered.
        // A cut must stop it on either side of the crossing.
        if pending.is_some() || art::next_turn(self).is_some() {
            let same = pending
                .as_ref()
                .and_then(|c| c.next.current.as_ref())
                .or_else(|| self.current())
                .zip(next.current.as_ref())
                .filter(|(a, b)| a.id == b.id);
            if same.is_none() || !next.playing || next.crossfade.is_none() {
                art::end_turn(self, Some(&next));
                return Some(next);
            }
            if same.is_some_and(|(a, b)| art::track_url(a) != art::track_url(b)) {
                art::end_turn(self, Some(&next));
            }
        }
        if (!self.hidden || self.secondary_visible())
            && next.playing
            && let Some(duration) = next.crossfade
            && let Some(incoming) = &next.current
            && self.current().is_some_and(|t| t.id != incoming.id)
        {
            let at = if let Some(held) = pending {
                held.at
            } else {
                let at = frame + duration.as_secs_f64() / 2.;
                art::begin_turn(self, incoming, at, duration);
                at
            };
            if at > frame
                && let Some(shown) = self.player.as_mut()
            {
                // Both voices change speed now. Finish the elapsed part at
                // the outgoing song's old speed before starting its new clock.
                if shown.speed != next.speed {
                    if shown.playing && shown.audible && !shown.loading {
                        let elapsed = now.saturating_duration_since(self.sampled);
                        shown.position = Duration::from_millis(clock(shown, elapsed));
                    }
                    self.sampled = now;
                    shown.speed = next.speed;
                }
                shown.volume = next.volume;
                shown.repeat = next.repeat;
                shown.shuffle = next.shuffle;
                shown.playing = true;
                shown.audible = next.audible;
                shown.loading = false;
                queue::say_done(self, &next.queue);
                self.crossing = Some(Crossing {
                    next,
                    at,
                    sampled: now,
                });
                return None;
            }
        }
        Some(next)
    }

    fn advance_crossing(&mut self, now: Instant) -> bool {
        let clock = self.clock;
        let changed = self
            .crossing
            .as_ref()
            .is_some_and(|c| clock >= c.at || (self.hidden && !self.secondary_visible()));
        if changed {
            self.finish_crossing(now);
        }
        art::advance_turn(self, clock) || changed
    }

    fn finish_crossing(&mut self, now: Instant) {
        if let Some(held) = self.crossing.take() {
            let at = held.position(now);
            let mut next = held.next;
            next.position = at;
            // The shared controls stay live while the next title is held.
            // A pending wheel save must see the latest displayed volume.
            if let Some(shown) = &self.player {
                next.volume = shown.volume;
                next.repeat = shown.repeat;
                next.shuffle = shown.shuffle;
            }
            next.crossfade = None;
            self.deliver(UiEvent::Player(next));
        }
    }

    pub(crate) fn event(&mut self, event: UiEvent) {
        if account::hold(self, &event) {
            return;
        }
        // Re-entering the library dismisses its sheets. Keep an open discussion
        // through a lost connection and the account's reply to Try again.
        let keep_comments = self.queue_sheet_open()
            && queue::comments::visible(self)
            && (matches!(event, UiEvent::Unreachable)
                || matches!(event, UiEvent::Account { signed_in: true })
                    && matches!(&*self.origin, Source::Unreachable));
        let account_changed = matches!(
            event,
            UiEvent::Account { .. }
                | UiEvent::Unreachable
                | UiEvent::Identity(_)
                | UiEvent::AskIdentity
        ) && !browse::recovery::still_lost(self, &event);
        let enters = account_changed && !matches!(event, UiEvent::AskIdentity);
        if let UiEvent::Account { signed_in } = &event {
            self.signed_in = *signed_in;
        }
        let mut kept = None;
        if account_changed {
            let before = std::mem::replace(&mut self.login, self.transport.catalog.login());
            if browse::recovery::same_login(self, &event, before) {
                let way = [&mut self.history, &mut self.forward].map(std::mem::take);
                kept = Some((way, browse::Visit::capture(self)));
            }
            self.reset_account();
            match (&event, self.origin.as_ref()) {
                (UiEvent::Identity(identity), _) => {
                    self.settings.identity = (!identity.is_default()).then(|| identity.key())
                }
                (UiEvent::Account { signed_in: false }, _) => self.settings.identity = None,
                (UiEvent::Account { .. }, Source::Live(api)) => {
                    let identity = api.identity();
                    self.settings.identity = (!identity.is_default()).then(|| identity.key());
                }
                _ => {}
            }
        }
        let event = match event {
            UiEvent::Player(mut next) => {
                // It may have been sent before the player heard of the last change here.
                if next.volume_asked < self.volume_asked
                    && let Some(shown) = &self.player
                {
                    next.volume = shown.volume;
                }
                let Some(next) = self.project_player(next, Instant::now()) else {
                    return;
                };
                UiEvent::Player(next)
            }
            other => other,
        };
        self.deliver(event);
        if enters {
            if let Some(([history, forward], open)) = kept {
                (self.history, self.forward) = (history, forward);
                self.page = open.page;
                self.revisit(open);
            } else {
                self.enter(self.page);
            }
            stats::warm(self);
        }
        if keep_comments && !self.queue_visible() {
            self.toggle_queue();
        }
    }

    fn deliver(&mut self, mut event: UiEvent) {
        if let UiEvent::Player(player) = &mut event {
            self.browse
                .saves
                .mend_source(&mut player.queue.playing_from);
        }
        queue::event(self, &event);
        rooms::event(self, &event);
        crate::undo::invalidate(self);
        controls::event(self, &event);
        playlists::event(self, &event);
        crate::imports::event(self, &event);
        account::event(self, &event);
        preferences::event(self, &event);
        preferences::recovery::event(self, &event);
        stats::event(self, &event);
        desktop::event(self, &event);
        match event {
            UiEvent::EpisodeProgress(progress, source)
                if !progress.available
                    || (!account::pending(self) && menus::current(self, &source)) =>
            {
                self.browse.episodes = *progress;
                home::listening(self);
                self.browse.refresh_played();
            }
            UiEvent::EpisodeMarked(played, edit, source) if menus::current(self, &source) => {
                let text = self.tr(if played {
                    "Marked as played"
                } else {
                    "Marked as unplayed"
                });
                self.tell(
                    crate::messages::Message::new(text).undo(self.tr("Undo"), move |s| {
                        if menus::current(s, &source) {
                            s.send(Action::UndoEpisode(edit, source.clone()));
                        }
                    }),
                );
            }
            UiEvent::Player(mut player) => {
                let changed = self.player.as_ref().is_none_or(|old| {
                    old.queue.current != player.queue.current
                        || old.current.as_ref().map(|t| (&t.id, t.video_type))
                            != player.current.as_ref().map(|t| (&t.id, t.video_type))
                });
                if changed {
                    self.browse.episode_related = false;
                    self.lyrics.failure_notified = false;
                }
                self.browse.episode_changed(player.current.as_ref());
                let from = &mut player.queue.playing_from;
                if let Some(featherplay_controller::place::Place::Playlist(id)) = &from.page {
                    from.label = crate::browse::list_name(id, &from.label).into_owned();
                }
                self.sampled = Instant::now();
                self.position_ms = millis(player.position);
                self.player = Some(player);
                if changed && !self.browse.episodes.recent.is_empty() {
                    home::listening(self);
                }
                browse::podcasts::next_page(self);
                crate::playing::follow(self);
                self.sync_panels();
            }
            UiEvent::AskIdentity => self.navigate(Page::Account),
            UiEvent::Played {
                place,
                label,
                track,
            } => home::played(self, place, label, &track),
            UiEvent::Filters(filters) => self.filters = filters,
            UiEvent::Refused(ids) => self.refused = ids.into_iter().collect(),
            UiEvent::Toast(text) => self.tell(self.tr(text)),
            UiEvent::ToastError(text) => self.notice(self.tr(text)),
            _ => {}
        }
    }

    /// Take in what the small windows have posted.
    #[cfg(all(test, not(feature = "probe")))]
    pub fn take_posts(&mut self) {
        while let Ok(run) = self.inbox.try_recv() {
            run(self);
        }
    }

    /// Bound a burst so background work cannot starve window input.
    pub fn drain(&mut self) -> bool {
        let starting = !self.initialized;
        if starting {
            match self.transport.startup() {
                None => return false,
                Some(Err(_)) => {
                    self.quit = true;
                    return true;
                }
                Some(Ok(())) => {
                    self.transport.sync_proxy(&mut self.settings);
                    self.initialized = true;
                    crate::imports::load(self);
                }
            }
        }
        let mut changed = starting;
        for i in 0..64 {
            match self.transport.events.try_recv() {
                Ok(UiEvent::Quit) => {
                    self.quit = true;
                    break;
                }
                Ok(event) => {
                    ui::parts::pop::before_news(self);
                    changed |= !preferences::quiet_sound_update(self, &event);
                    self.event(event);
                    if i == 63 {
                        (self.post.wake)();
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.quit = true;
                    break;
                }
                Err(mpsc::TryRecvError::Empty) => break,
            }
        }
        self.art.settle();
        for i in 0..64 {
            let Ok(run) = self.inbox.try_recv() else {
                break;
            };
            ui::parts::pop::before_news(self);
            run(self);
            // An update that stays in place needs no new view.
            let in_place = self.art.landed_in_place()
                | self.search.stayed_in_place()
                | std::mem::take(&mut self.home.portrait_only)
                | std::mem::take(&mut self.lyrics.quiet_reply)
                | std::mem::take(&mut self.song.in_place)
                | queue::comment_picture_in_place(self);
            changed |= !in_place;
            if i == 63 {
                (self.post.wake)();
            }
        }
        ui::parts::pop::after_news(self);
        #[cfg(not(feature = "probe"))]
        if starting {
            preferences::startup(self);
        }
        #[cfg(all(test, feature = "probe"))]
        {
            self.heard += usize::from(changed);
        }
        changed
    }

    pub fn update_theme(&mut self) {
        let dark = match self.settings.theme {
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
            ThemeMode::System => self.system_dark,
        };
        preferences::match_contrast(&mut self.settings, dark);
        let saved = self.settings.custom_accent;
        self.settings.custom_accent = self.preferences.tried().unwrap_or(saved);
        self.theme = ui::Theme::new(&self.settings, dark);
        self.settings.custom_accent = saved;
        self.theme.hover_held = self.wheel.held();
        // A crossing can rebuild the theme a second time in one poll.
        // Apply the OS palette to every rebuild, including direct updates.
        if let Some(colors) = self.system_contrast {
            crate::appearance::force_colors(&mut self.theme, colors);
        } else if let Some(colour) = art::current_colour(self) {
            self.theme = self.theme.with_cover(&self.settings, colour);
        }
        self.look = ui::look::Look::new(&self.theme);
    }

    /// The switches that the player, the room or another window can turn.
    fn switches(&self) -> [Option<bool>; 6] {
        let room = self.rooms.view.as_ref().filter(|_| self.page == Page::Room);
        let menu = self.player.as_ref().filter(|_| controls::opened(self));
        let set = &self.settings;
        [
            menu.map(|p| p.shuffle),
            room.map(|v| v.settings.skip_unplayable),
            room.map(|v| v.settings.locked),
            Some(set.autoplay),
            Some(set.desktop_lyrics.on),
            Some(set.desktop_lyrics.locked),
        ]
    }

    pub fn poll(&mut self, tx: &mut rune::Tx) -> bool {
        self.clock = tx.clock();
        self.art.unseen = self.hidden || !tx.window_visible();
        self.art.begin_poll();
        self.presses.poll(tx);
        let news = self.drain() | art::after_drop(self, tx);
        let mut dirty = news;
        if news {
            playlists::restored_focus(self, tx);
        }
        if dirty && self.page == Page::Room {
            rooms::restore_focus(self, tx);
        }
        crate::shell::poll_leaving(self, tx);
        dirty |= desktop::poll(self, tx);
        crate::keep_awake::sync(self);
        if self.quit {
            #[cfg(not(feature = "probe"))]
            crate::placement::flush(self);
            tx.quit();
            return false;
        }
        if !self.initialized {
            return dirty;
        }
        // Rune applies at once what changes without input. News moves what it
        // changes as a press would: what may move has a name in `ui::motion`,
        // and everything else stands still either way. Colours land, as what is new
        // would else begin in those of whatever stood in its place. Nobody sees it in a
        // window that is hidden or covered.
        let song = self.song.refresh(tx);
        if (news || song) && !self.art.unseen {
            // What a key has just opened is there at once, also with news.
            if !self.scene.by_key {
                tx.animated();
            }
            if self.wheel.reduced.get() {
                // Land layout changes, but let a waiting line keep its delay.
                // An unprompted commit would skip even enter_in_instant.
                tx.instant();
            }
            tx.color_motion(rune::Spring::NONE);
        }
        // A switch turns whoever turned it.
        let now = self.switches();
        let before = std::mem::replace(&mut self.switched, now);
        if before
            .iter()
            .zip(now)
            .any(|(was, now)| was.is_some() && now.is_some() && *was != now)
        {
            tx.animated();
        }
        #[cfg(not(feature = "probe"))]
        {
            dirty |= crate::placement::poll(self, tx);
        }
        if !account::pending(self) && std::mem::take(&mut self.focus_search) {
            search::focus(self, tx);
            dirty = true;
        }
        if self.page == Page::Lyrics && !self.settings.lyrics {
            self.enter(Page::NowPlaying);
            dirty = true;
        } else if !self.allowed(self.page) {
            self.back();
            dirty = true;
        }
        // Poll may run for every pointer or visualizer frame. Keep just one
        // deadline for each clock, even while the frame rate varies.
        const CROSSING: rune::WakeKey = rune::WakeKey::new(u64::from_be_bytes(*b"crossing"));
        dirty |= preferences::announcement::poll(self, tx);
        dirty |= crate::messages::poll(self, tx);
        if self.held_tool.is_some() && self.held_tool.as_deref() != tx.focused() {
            self.held_tool = None;
            dirty = true;
        }
        dirty |= crate::frosted::poll(self, tx);
        // Resolve the cover deadline before choosing the field and the
        // accent, including on a wake with no new controller event.
        dirty |= controls::poll_cover(self, tx);
        if dirty {
            self.update_theme();
        }
        #[cfg(not(feature = "probe"))]
        {
            dirty |= crate::appearance::poll(self, tx);
        }
        dirty |= self.notice_hidden(tx);
        dirty |= browse::recovery::poll(self);
        let hidden = self.hidden;
        #[cfg(not(feature = "probe"))]
        crate::unseen::poll(self, tx);
        if hidden {
            self.wheel.stop();
        } else {
            dirty |= crate::wheel::poll(self, tx);
        }
        dirty |= art::tidy(self, tx);
        dirty |= lyrics::poll_immersive(self, tx);
        let secondary = self.secondary_visible();
        if (self.crossing.is_some() || art::next_turn(self).is_some())
            && self.advance_crossing(Instant::now())
        {
            controls::poll_cover(self, tx);
            self.update_theme();
            dirty = true;
        }
        if let Some(at) = art::next_turn(self).or_else(|| self.crossing.as_ref().map(|c| c.at)) {
            tx.wake_at_key(CROSSING, at);
        } else {
            tx.cancel_wake(CROSSING);
        }
        let mut clock_due = None;
        if (!hidden || secondary)
            && let Some((p, next)) = self.playing_clock()
        {
            // The seek line and active syllable animate independently.
            // Wake for an actual lyric boundary or the bar's next second. The
            // mini player and the desktop lyrics run on by their own clocks.
            // The song's page moves its own words. Only the side panel
            // needs a new view at a line boundary, or at each word when
            // motion is reduced.
            let side = lyrics::on_side(self);
            let chapters = browse::listening::showing(self) || queue::side_notes(self);
            let next_cue = |ms| {
                if chapters {
                    browse::listening::next_change(self, ms)
                } else {
                    side.then(|| self.lyrics.next_change(ms, self.wheel.reduced.get()))
                        .flatten()
                }
            };
            let mut cue = next_cue(self.position_ms);
            let crossed = cue.is_some_and(|at| next >= at) || next < self.position_ms;
            if crossed {
                cue = next_cue(next);
            }
            // Just past the second, together with the line's step.
            let tick = 1_002 - next % 1_000;
            let remaining = cue.map_or(tick, |at| tick.min(at.saturating_sub(next))) as f64;
            if p.current
                .as_ref()
                .and_then(|t| t.duration)
                .is_some_and(|end| next >= millis(end))
            {
                // Metadata can end before the audible stream. The next
                // authoritative event restarts the clock.
                // The live seek timer stops here, even between whole seconds.
                dirty |= self.position_ms != next;
            } else {
                clock_due =
                    Some(tx.clock() + remaining / (1_000. * f64::from(p.speed.clamp(0.1, 4.0))));
            }
            // The bar's clock runs on without a view. One is built for a
            // line of lyrics, or each second while the seek line has the
            // focus or a screen reader reads the window, as the line's value
            // tells the time.
            let second = self.position_ms / 1_000 != next / 1_000;
            let told = tx.focused() == Some("seek") || tx.assistive_technology();
            dirty |= (second && told)
                || (crossed && (side || chapters || (cfg!(feature = "probe") && secondary)));
            self.position_ms = next;
        }
        if self.settings.discord_options.live_lyrics || self.lyrics.published.is_some() {
            lyrics::discord::publish(self);
        }
        // Only a state change can start or carry a colour transition.
        // Leave native surface and transparency changes instantaneous.
        if hidden || account::pending(self) || art::next_turn(self).is_some() {
            self.palette = Default::default();
        } else if dirty {
            // Now playing switches the field and the picture together.
            let sleeve = if self.page.is_stage() {
                None
            } else {
                art::sleeve(self)
            };
            self.palette
                .sync(tx, &self.theme, self.wheel.reduced.get(), sleeve);
        }
        // A reply in this frame can start a palette fade. The window's
        // material changes at once, so its replacement must land at once too.
        if crate::shell::ground_turns(self) {
            tx.color_motion(rune::Spring::NONE);
        }
        dirty |= art::poll(self, tx);
        if dirty || secondary {
            lyrics::tick(self);
            #[cfg(not(feature = "probe"))]
            mini::resize(self, tx);
            mini::tick(self);
        }
        #[cfg(not(feature = "probe"))]
        if dirty {
            crate::quick::tick(self);
        }
        #[cfg(all(test, feature = "probe"))]
        if dirty {
            art::tests::quick(self);
        }
        crate::shell::poll_rise(self, tx);
        self.browse.poll_rows(
            tx,
            hidden || self.page != Page::List || self.wheel.reduced.get(),
        );
        lyrics::poll_panel(self);
        let moved = crate::scene::poll(self, tx);
        dirty |= art::detail(self, tx);
        controls::poll_colours(self, tx);
        dirty |= crate::song::poll(self, tx);
        dirty |= crate::shell::poll_sidebar(self, tx);
        dirty |= crate::playlists::sheet::poll(self, tx);
        dirty |= crate::imports::poll(self, tx);
        queue::poll(self, tx);
        dirty |= queue::comments::compose::poll(self, tx);
        dirty |= search::poll(self, tx);
        dirty |= preferences::poll(self, tx);
        dirty |= home::poll_rail(self, tx);
        dirty |= home::poll_sidebar_rows(self, tx);
        let held = self.wheel.held();
        if self.theme.hover_held != held {
            self.theme.hover_held = held;
            dirty = true;
        }
        dirty |= queue::poll_pointer(self);
        dirty |= browse::poll(self, tx);
        dirty |= browse::podcasts::poll(self, tx);
        dirty |= crate::playlists::marks::poll(self, tx);
        dirty |= browse::flight::poll(self, tx);
        crate::prepare::poll(self, tx);
        lyrics::poll_sweep(self, tx);
        dirty |= lyrics::poll_follow(self, tx);
        #[cfg(feature = "probe")]
        {
            dirty |= mini::poll(self, tx);
            dirty |= crate::quick::poll(self, tx);
            dirty |= lyrics::poll_desktop(self, tx);
        }
        dirty |= controls::poll(self, tx, clock_due);
        dirty |= crate::playing::poll(self, tx);
        dirty |= queue::poll_undo(self);
        crate::frosted::follow(self);
        dirty |= menus::poll(self, tx);
        if dirty && self.art.full.is_some() {
            // The next poll drops what this view no longer draws.
            (self.post.wake)();
        }
        if std::mem::take(&mut self.cold_trim) {
            tx.request_cold_trim();
        }
        self.scene.polled(tx, dirty);
        self.press.redraw(dirty || moved, tx) && !hidden
    }
}

impl Drop for State {
    fn drop(&mut self) {
        // A runtime can also be dropped without a quit event.
        if !rune::quitting() {
            self.save_last();
        }
        self.keep_awake.release();
        desktop::stop(self);
        if let Err(error) = self.transport.stop() {
            featherplay_controller::log!("{error}");
        }
    }
}

pub(crate) fn radio_seed(track: &Track) -> bool {
    matches!(
        track.video_type,
        VideoType::Song | VideoType::MusicVideo | VideoType::Room
    )
}

fn millis(time: Duration) -> u64 {
    time.as_millis().min(u64::MAX as u128) as u64
}
fn clock(p: &PlayerState, elapsed: Duration) -> u64 {
    let at = p
        .position
        .saturating_add(elapsed.mul_f32(p.speed.clamp(0.1, 4.0)));
    millis(
        p.current
            .as_ref()
            .and_then(|t| t.duration)
            .map_or(at, |d| at.min(d)),
    )
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn line_only_lyrics_leave_the_clock_asleep_between_changes() {
    use rune::{App, AppSpec, Env, tooling::HeadlessScopeGuard};
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-lyrics", true).unwrap();
    // An answer that is still on its way would wake the window.
    let read = |s: &State| {
        let lines = crate::lyrics::ready(s) && s.lyrics.next_cue(0, false).is_some();
        Ok(lines && crate::home::settled(s))
    };
    crate::probe::wait(&mut s, read).unwrap();
    // Use the real clock poll without mounting the independently animated
    // transport. The opening line is well over a second away.
    s.position_ms = 0;
    let size = (1100., 760.);
    let mut spec = AppSpec::without_init("test", size, |_: &State, _| rune::el());
    spec.poll = Some(|s, _, tx| {
        let p = s.player.as_mut().unwrap();
        p.playing = true;
        p.audible = true;
        p.loading = false;
        p.position = Duration::ZERO;
        p.current.as_mut().unwrap().duration = None;
        p.speed = 1.;
        s.sampled = Instant::now();
        s.poll(tx)
    });
    let mut rt = App::new(spec)
        .with_state(s)
        .headless_runtime(size, Env::new(true, 1.));
    rt.frame(0.);
    let wake = rt.wake_deadline().expect("next second");
    assert!(
        wake > 0.9 && wake < 1.01,
        "unexpected clock deadline {wake}"
    );
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn crossfade_centres_the_field_on_the_song_change() {
    let mut s = crate::probe::start("still-now-playing", true).unwrap();
    let outgoing = s.player.clone().unwrap();
    let mut incoming = outgoing.clone();
    let before = art::prime_field(&mut s, outgoing.current.as_ref().unwrap());
    incoming.current = Some(incoming.upcoming[0].clone());
    let after = art::prime_field(&mut s, incoming.current.as_ref().unwrap());
    assert_ne!(before, after);
    s.update_theme();
    let now = Instant::now();
    s.clock = 100.;
    let at = |ms: u64| 100. + ms as f64 / 1000.;
    let advance = |s: &mut State, ms: u64| {
        // Past the rounding of a sum of seconds.
        s.clock = at(ms) + 1e-6;
        let changed = s.advance_crossing(now + Duration::from_millis(ms));
        s.clock = at(0);
        changed
    };
    for (fade, start, mid, end) in [
        (12_000, 5400, 6000, 6600),
        (5000, 1900, 2500, 3100),
        (2000, 400, 1000, 1600),
        (1000, 0, 500, 1000),
        (400, 0, 200, 400),
    ] {
        s.event(UiEvent::Player(outgoing.clone()));
        incoming.crossfade = Some(Duration::from_millis(fade));
        assert!(s.project_player(incoming.clone(), now).is_none());
        assert!((art::next_turn(&s).unwrap() - at(start)).abs() < 1e-6);
        assert_eq!(art::current_field(&s).unwrap().mean, before);
        if start > 0 {
            assert!(!advance(&mut s, start - 1), "turned early");
        }
        for (ms, amount) in [
            ((start + mid) / 2, 0.146447),
            (mid, 0.5),
            ((mid + end) / 2, 0.853553),
        ] {
            assert!(advance(&mut s, ms));
            s.update_theme();
            let shown = if ms < mid { &outgoing } else { &incoming };
            assert_eq!(s.current(), shown.current.as_ref());
            let actual = art::current_field(&s).unwrap().mean;
            let expected = before.mix(after, amount);
            assert!(
                (actual.r - expected.r).abs()
                    + (actual.g - expected.g).abs()
                    + (actual.b - expected.b).abs()
                    < 1e-5,
                "field at {ms} ms: {actual:?}, expected {expected:?}"
            );
        }
        assert!(advance(&mut s, end));
        assert_eq!(art::current_field(&s).unwrap().mean, after);
        assert!(art::next_turn(&s).is_none());
        assert!(!advance(&mut s, end + 1));
    }

    s.event(UiEvent::Player(outgoing.clone()));
    assert!(s.project_player(incoming.clone(), now).is_none());
    advance(&mut s, 100);
    let mut replaced = incoming.clone();
    replaced.current = outgoing.current.clone();
    s.event(UiEvent::Player(replaced));
    assert!(s.crossing.is_none() && art::next_turn(&s).is_none());
    assert_eq!(art::current_field(&s).unwrap().mean, before);

    assert!(s.project_player(incoming.clone(), now).is_none());
    advance(&mut s, 250);
    let mut paused = incoming.clone();
    paused.playing = false;
    s.event(UiEvent::Player(paused));
    assert!(art::next_turn(&s).is_none());
    assert_eq!(art::current_field(&s).unwrap().mean, after);

    s.event(UiEvent::Player(outgoing));
    s.wheel.reduced.set(true);
    assert!(s.project_player(incoming.clone(), now).is_none());
    assert!(art::next_turn(&s).is_none());
    assert!(!advance(&mut s, 199));
    assert!(advance(&mut s, 200));
    assert_eq!(art::current_field(&s).unwrap().mean, after);
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn a_speed_change_during_a_crossfade_keeps_the_outgoing_clock_in_step() {
    let mut s = crate::probe::start("now-playing", true).unwrap();
    let mut a = s.player.clone().unwrap();
    a.playing = true;
    a.audible = true;
    a.loading = false;
    a.speed = 1.;
    let left = Duration::from_secs(8);
    a.position = a.current.as_ref().unwrap().duration.unwrap() - left;
    let start = a.position;
    let mut b = a.clone();
    b.current = Some(a.upcoming[0].clone());
    b.crossfade = Some(left);
    b.position = Duration::ZERO;
    s.event(UiEvent::Player(a));
    let now = s.sampled;
    assert!(s.project_player(b.clone(), now).is_none());
    s.clock += 1.;
    b.position = Duration::from_secs(1);
    b.speed = 2.;
    assert!(s.project_player(b, now + Duration::from_secs(1)).is_none());
    let elapsed = now + Duration::from_secs(3) - s.sampled;
    assert_eq!(
        clock(s.player.as_ref().unwrap(), elapsed),
        millis(start) + 5000
    );
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn crossfade_changes_the_song_once_at_the_crossing_unless_interrupted() {
    let mut s = crate::probe::start("now-playing", true).unwrap();
    let mut a = s.player.clone().unwrap();
    a.playing = true;
    a.audible = true;
    let mut b = a.clone();
    b.current = Some(a.upcoming[0].clone());
    b.crossfade = Some(Duration::from_secs(8));
    b.position = Duration::ZERO;
    let now = Instant::now();
    let after = |s: &mut State, seconds: u64| {
        s.clock = seconds as f64;
        now + Duration::from_secs(seconds)
    };
    s.event(UiEvent::Player(a.clone()));
    assert!(s.project_player(b.clone(), now).is_none());
    assert_eq!(s.current(), a.current.as_ref());
    b.position = Duration::from_secs(1);
    let later = after(&mut s, 1);
    assert!(s.project_player(b.clone(), later).is_none());
    assert_eq!(s.crossing.as_ref().unwrap().at, 4.);
    let mut commands = s.transport.capture_actions();
    controls::step_volume(&mut s, -1);
    let Ok(Action::SetVolume {
        value: adjusted,
        save: false,
        ..
    }) = commands.try_recv()
    else {
        panic!("missing volume adjustment");
    };
    assert_ne!(adjusted, b.volume);
    let crossing = after(&mut s, 4);
    s.advance_crossing(crossing);
    assert_eq!(s.current(), b.current.as_ref());
    assert_eq!(s.position_ms, 4000);
    controls::flush_volume(&mut s);
    assert!(
        matches!(commands.try_recv(), Ok(Action::SetVolume { value, save: true, .. }) if value == adjusted),
        "crossing reset the unsaved volume"
    );
    s.transport.restore_actions();
    // From here on the player has heard of it.
    (a.volume_asked, b.volume_asked) = (s.volume_asked, s.volume_asked);

    for cut in [false, true] {
        s.event(UiEvent::Player(a.clone()));
        s.event(UiEvent::Player(b.clone()));
        assert!(s.crossing.is_some());
        let mut interrupted = b.clone();
        if cut {
            interrupted.crossfade = None;
            interrupted.position = Duration::from_secs(6);
        } else {
            interrupted.playing = false;
        }
        s.event(UiEvent::Player(interrupted.clone()));
        assert!(s.crossing.is_none());
        assert_eq!(s.player.as_ref(), Some(&interrupted));
    }

    s.hidden = true;
    s.clock = 0.;
    b.position = Duration::ZERO;
    s.event(UiEvent::Player(a.clone()));
    assert!(s.project_player(b.clone(), now).is_some());
    mini::toggle(&mut s);
    assert!(s.project_player(b.clone(), now).is_none());
    assert_eq!(s.current(), a.current.as_ref());
    let crossing = after(&mut s, 4);
    s.advance_crossing(crossing);
    assert_eq!(s.current(), b.current.as_ref());
    assert_eq!(s.position_ms, 4000);
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn the_field_turns_one_way_about_twenty_times_a_second() {
    let mut s = crate::probe::start("still-now-playing", true).unwrap();
    let outgoing = s.player.clone().unwrap();
    let mut incoming = outgoing.clone();
    incoming.current = Some(incoming.upcoming[0].clone());
    incoming.crossfade = Some(Duration::from_millis(1200));
    let before = art::prime_field(&mut s, outgoing.current.as_ref().unwrap());
    let after = art::prime_field(&mut s, incoming.current.as_ref().unwrap());
    let now = Instant::now();
    assert!(s.project_player(incoming, now).is_none());
    let way = |c: rune::Color| (c.r - before.r) + (c.g - before.g) + (c.b - before.b);
    let whole = way(after);
    let mut turned = vec![0.];
    for frame in 0..75 {
        s.clock = f64::from(frame) * 0.016;
        if s.advance_crossing(now) {
            turned.push(way(art::current_field(&s).unwrap().mean) / whole);
        }
    }
    // Every third frame at 60 Hz, and once more for the crossing itself.
    assert!((25..=27).contains(&turned.len()), "{} blends", turned.len());
    assert!(turned.is_sorted(), "went back: {turned:?}");
    let steps: Vec<_> = turned.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(
        steps[1] < steps[12] / 4.,
        "set off at full speed: {steps:?}"
    );
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn only_a_crossfade_into_another_song_holds_the_last_one() {
    let mut s = crate::probe::start("still-now-playing", true).unwrap();
    let mut a = s.player.clone().unwrap();
    a.playing = true;
    let mut b = a.clone();
    b.current = Some(a.upcoming[0].clone());
    b.crossfade = Some(Duration::from_secs(5));
    let mut c = b.clone();
    c.current = Some(a.upcoming[1].clone());
    let but = |p: &PlayerState, change: fn(&mut PlayerState)| {
        let mut p = Box::new(p.clone());
        change(&mut p);
        p
    };
    let cut = but(&b, |p| p.crossfade = None);
    let paused = but(&b, |p| p.playing = false);
    let resent = but(&a, |p| p.crossfade = Some(Duration::from_secs(5)));
    let shows = |s: &mut State, next: &PlayerState| {
        s.event(UiEvent::Player(Box::new(next.clone())));
        s.crossing.is_none() && s.current() == next.current.as_ref()
    };
    for (next, shown) in [(&cut, true), (&paused, true), (&resent, true), (&b, false)] {
        assert!(shows(&mut s, &a));
        assert_eq!(shows(&mut s, next), shown);
    }
    s.player = None;
    s.crossing = None;
    assert!(shows(&mut s, &b), "nothing was there to hold");

    // While it holds: the same song again, a pause, a seek, and another song.
    let next_cut = but(&c, |p| p.crossfade = None);
    for (next, shown) in [
        (&b, false),
        (&paused, true),
        (&cut, true),
        (&next_cut, true),
        (&c, true),
    ] {
        assert!(shows(&mut s, &a));
        assert!(!shows(&mut s, &b));
        assert_eq!(shows(&mut s, next), shown);
        assert_eq!(s.current() == a.current.as_ref(), !shown);
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn a_catalog_replacement_invalidates_visible_and_pending_song_actions() {
    use featherplay_controller::fixtures::{FixtureSet, Fixtures};
    let mut s = crate::probe::start("search", true).unwrap();
    let old = s.source();
    let Source::Fixtures(set) = old.as_ref() else {
        unreachable!()
    };
    let track = set.radio().unwrap().remove(0);
    s.open_track_menu(track.clone(), old.clone());
    assert!(menus::popup(&s, (1100., 700.)).is_some());

    // The catalog can change before the new account notification reaches the window.
    let next = Fixtures::load_set(FixtureSet::Demo).unwrap();
    s.transport.catalog.set(Source::Fixtures(Arc::new(next)));
    assert!(!s.play_tracks(vec![track.clone()], 0, old.clone()));
    assert!(!s.play_radio(&track, old.clone()));
    s.event(UiEvent::Account { signed_in: true });
    assert_eq!(s.page, Page::Home);
    assert!(menus::popup(&s, (1100., 700.)).is_none());
    s.open_track_menu(track.clone(), old);
    assert!(menus::popup(&s, (1100., 700.)).is_none());
    s.open_track_menu(track.clone(), s.source());
    assert!(menus::popup(&s, (1100., 700.)).is_some());

    s.transport.catalog.set(Source::Unreachable);
    s.event(UiEvent::Unreachable);
    assert!(!s.rate(&track, LikeStatus::Dislike, s.source()));
    assert!(
        s.said().is_some(),
        "an offline rating must explain why it failed"
    );
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn a_notice_counts_its_time_in_frames_even_after_an_idle_hour() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-home", true).unwrap();
    let mut rt = crate::shell::app(s).headless_runtime((1100., 760.), rune::Env::new(true, 1.));
    rt.frame(0.);
    rt.frame(3600.);
    rt.update(|s, _| s.tell("Saved"));
    rt.frame(0.);
    rt.frame(3.9);
    assert!(rt.find("notice").is_some(), "left early");
    rt.frame(0.2);
    assert!(rt.state.said().is_none(), "outlived its four seconds");
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn a_dismissed_notice_leaves_no_wake_behind() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-home", true).unwrap();
    let mut rt = crate::shell::app(s).headless_runtime((1100., 760.), rune::Env::new(true, 1.));
    rt.frame(0.);
    // A cover that comes after the first frame turns the colours for half a second.
    crate::browse::tests::wait_for(&mut rt, "covers", |rt| art::perf_ready(&rt.state));
    for _ in 0..60 {
        rt.frame(1. / 60.);
    }
    assert_eq!(rt.wake_deadline(), None, "awake before the notice");
    rt.update(|s, _| s.tell("Saved"));
    rt.frame(0.5);
    assert!(rt.wake_deadline().is_some(), "nothing ends the notice");
    rt.update(|s, _| s.dismiss_notice());
    // Well inside the four seconds, but past the delay of any tip.
    rt.frame(1.);
    rt.frame(1.);
    assert!(rt.state.said().is_none());
    assert_eq!(rt.wake_deadline(), None, "awake for a notice that is gone");
    // The next one still gets its own four seconds. The pointer would hold it.
    rt.pointer_move(4., 4.);
    rt.update(|s, _| s.tell("Saved again"));
    rt.frame(0.);
    rt.frame(3.9);
    assert!(rt.state.said().is_some(), "left early");
    rt.frame(0.2);
    assert!(rt.state.said().is_none(), "outlived its four seconds");
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn a_crossfade_follows_the_frames_it_is_drawn_in() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-now-playing", true).unwrap();
    let mut outgoing = s.player.clone().unwrap();
    outgoing.playing = true;
    outgoing.audible = true;
    let mut incoming = outgoing.clone();
    incoming.current = Some(incoming.upcoming[0].clone());
    incoming.crossfade = Some(Duration::from_secs(2));
    let before = art::prime_field(&mut s, outgoing.current.as_ref().unwrap());
    let after = art::prime_field(&mut s, incoming.current.as_ref().unwrap());
    let mut rt = crate::shell::app(s).headless_runtime((1100., 760.), rune::Env::new(true, 1.));
    rt.frame(0.);
    rt.update(|s, _| {
        s.event(UiEvent::Player(outgoing.clone()));
        s.event(UiEvent::Player(incoming.clone()));
    });
    let field = |rt: &rune::Runtime<State>| art::current_field(&rt.state).unwrap().mean;
    rt.frame(0.3);
    assert_eq!(field(&rt), before, "turned before its time");
    rt.frame(0.5);
    assert_eq!(rt.state.current(), outgoing.current.as_ref());
    assert!(field(&rt) != before, "the colour has not set off");
    // One slow frame over the crossing: the picture stays with the sound.
    rt.frame(0.25);
    assert_eq!(rt.state.current(), incoming.current.as_ref());
    assert!(field(&rt) != after, "the colour did not finish its turn");
    rt.frame(0.6);
    assert_eq!(field(&rt), after);
    assert!(art::next_turn(&rt.state).is_none(), "left a wake behind");
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn the_tray_reads_the_clock_even_while_the_window_sleeps() {
    let mut s = crate::probe::start("still-home", true).unwrap();
    s.hidden = true;
    let mut player = s.player.clone().unwrap();
    player.playing = true;
    player.audible = true;
    player.loading = false;
    player.position = Duration::from_secs(8);
    player.speed = 1.5;
    s.event(UiEvent::Player(player.clone()));
    s.sampled -= Duration::from_secs(10);
    assert_eq!(s.tray_position().as_secs(), 23);
    player.playing = false;
    s.event(UiEvent::Player(player));
    s.sampled -= Duration::from_secs(10);
    assert_eq!(s.tray_position().as_secs(), 8);
}
