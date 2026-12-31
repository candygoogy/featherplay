//! The Settings page's changes (`Change`): applied to the settings, saved, and passed on
//! to the player, the audio engine, the scrobblers, Discord and the local API.

use featherplay_core::player::Input;
use featherplay_core::tr;
use featherplay_proxy::ProxyAuth;
use featherplay_store::{
    Accent, AccentColour, Backdrop, BarVisualizer, CardSize, CloseAction, ColourTheme,
    DesktopLyrics, DiscordOptions, Equalizer, Hotkeys, Loudness, LyricsSize, MiniCorner, MiniPlace,
    ReduceMotion, Renderer, SecretKey, Settings, SidebarKind, SkipSilence, StreamingQuality,
    ThemeMode, WindowPlace, delete_secret, get_secret, set_secret,
};

use super::{Service, start_presence};
use crate::controller::{Controller, UiEvent, compressor, equalizer_bands, stream_quality};
use crate::presence;

/// One settings change. `apply` is shared by the window's copy and the controller's.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    PreferSongVersions(bool),
    SkipNonMusicInRadio(bool),
    /// Moving on passes over songs the user disliked.
    SkipDisliked(bool),
    /// "Skip explicit songs" (`filters.rs`).
    SkipExplicit(bool),
    Sponsorblock(bool),
    /// `None` is the system default.
    OutputDevice(Option<String>),
    /// If the output device goes away, keep playing on the system default instead of pausing.
    KeepPlayingOnOutputDeviceChange(bool),
    /// Play on lists the speakers on the network (the window searches only then).
    FindSpeakers(bool),
    /// While playing on a speaker the PC is kept awake (the window asks the system).
    KeepAwakeOnSpeaker(bool),
    /// Scrobbling as a whole, for every service.
    Scrobbling(bool),
    /// Last.fm scrobbling on or off; the Last.fm session is kept either way.
    Scrobble(bool),
    /// ListenBrainz on or off; the token is kept either way.
    ListenBrainz(bool),
    ScrobbleOtherMedia(bool),
    AlternativeTitles(bool),
    AlternativeArtists(bool),
    Discord(bool),
    DiscordOptions(DiscordOptions),
    Notifications(bool),
    CloseAction(CloseAction),
    /// The one-time "still playing in the tray" notice has been shown.
    TrayNoticeShown,
    Accent(Accent),
    /// A colour picked for the custom accent, which also becomes the accent.
    CustomAccent(AccentColour),
    /// Under a colour theme, the theme's own accent (`Settings::theme_accent`).
    ThemeAccent(bool),
    Theme(ThemeMode),
    Hotkeys(Option<Hotkeys>),
    /// "Quick search from anywhere" on or off (the window registers its key).
    QuickSearch(bool),
    /// The quick search's key, as `"Ctrl+Alt+K"`.
    QuickSearchKey(String),
    /// Lyrics show at all: the Lyrics toggles and tab, and their lookups.
    Lyrics(bool),
    /// The lyrics view looks up synced lyrics on LRCLIB.
    LyricsLrclib(bool),
    /// The lyrics view looks up lyrics timed by the word on Unison and LRCLIB.
    LyricsWordTimed(bool),
    /// A translation under the lyric lines.
    LyricsTranslation(bool),
    /// The language lyrics are translated into: "follow" (the app's) or a language's code.
    LyricsTranslationTarget(String),
    /// A Latin-script rendering under lyric lines written in another script.
    LyricsRomanization(bool),
    /// Desktop lyrics on or off, and how the strip was left (locked, its size, its place).
    DesktopLyrics(DesktopLyrics),
    /// The mini player opens expanded to its synced-lyrics view.
    MiniLyrics(bool),
    MiniLarge(bool),
    /// Where the mini player opens: where it was carried to, or by the clock.
    MiniPlace(Option<MiniPlace>),
    /// Where the mini player opens. A place that it was put to is forgotten.
    MiniCorner(MiniCorner),
    /// Library's card tabs show a list (on) or the card grid (off).
    LibraryListView(bool),
    /// A list that runs out plays on with similar songs (on) or restarts (off).
    Autoplay(bool),
    /// What an identity (its key) pinned to the top of the sidebar's list, newest first.
    Pins(String, Vec<String>),
    /// "Add what I play to my history": a song that really plays is reported to the account.
    PlayHistory(bool),
    /// Ask GitHub once a day whether a newer featherplay is out.
    CheckForUpdates(bool),
    /// Download a newer release's setup and offer "Restart to update" (the installed copy).
    InstallUpdates(bool),
    /// The local API on or off.
    LocalApi(bool),
    /// The local API's port (1024 or higher; the page checks it).
    LocalApiPort(u16),
    /// The Amuse endpoint on or off.
    Amuse(bool),
    /// The Language setting: "system", "en", or a bundled code.
    Language(String),
    /// What a wheel notch and Up or Down move the volume, in percent (one of
    /// `Settings::VOLUME_STEPS`; the window applies it).
    VolumeStep(u8),
    /// The format streams are asked for, from the next resolve on.
    StreamingQuality(StreamingQuality),
    /// A left click on the tray icon opens the main window (on) or the mini player (off).
    TrayClickOpensWindow(bool),
    /// A start at sign-in shows no window, only the tray icon.
    StartInTray(bool),
    /// "Show tooltips": the player bar's buttons name themselves when the pointer rests.
    Tooltips(bool),
    /// "Title bar": Windows' own (on) or featherplay's (off).
    SystemTitleBar(bool),
    /// "Background": Solid or a system backdrop (the window switches itself).
    Backdrop(Backdrop),
    /// "Frosted glass": blurred translucency on overlays and sheets while drawing on the GPU.
    FrostedGlass(bool),
    /// "Lyrics glow and depth": depth-of-field blur and glow on lyrics while drawing on the GPU.
    LyricsEffects(bool),
    /// "Draw with": the graphics card or the processor (the window switches itself).
    Renderer(Renderer),
    /// "Show settings in search suggestions": the top bar's suggestions end with settings.
    SettingsInSuggestions(bool),
    /// "Shortcuts": Home's first row.
    Shortcuts(bool),
    ContinueListening(bool),
    /// "Suggest from what you play": Shortcuts' suggestions after the pins.
    ShortcutSuggestions(bool),
    /// "Listening stats": songs heard go in the play record (`plays.rs`).
    KeepListeningStats(bool),
    /// The equalizer's choice and the Custom bands (kept while another choice is picked).
    Equalizer(Equalizer, [i8; 5]),
    /// "Even out loudness", the compressor.
    Loudness(Loudness),
    /// "Match song volumes": louder songs play turned down to YouTube's reference level.
    MatchVolumes(bool),
    SkipSilence(SkipSilence),
    /// Seconds the end of a song fades into the next (one of `Settings::CROSSFADES`); 0 off.
    Crossfade(u8),
    /// With crossfade on, Next, Previous and a click fade too.
    FadeOnSkip(bool),
    /// The playback speed in percent, one of `Settings::SPEEDS` (100 is normal).
    PlaybackSpeed(u8),
    PitchFollowsSpeed(bool),
    /// The sleep timer's button and tray submenu; off also turns a running timer off.
    SleepTimer(bool),
    /// Seconds the music fades out before the sleep timer pauses (one of
    /// `Settings::SLEEP_FADES`); 0 is no fade.
    SleepFade(u8),
    /// The browser the sign-in page's browser row opened or was switched to, by its id.
    SignInBrowser(String),
    /// "Look up YouTube directly": YouTube's hosts over DNS over HTTPS.
    DnsOverHttps(bool),
    /// Custom proxy override (`http://`, `https://`, `socks4/4a/5/5h://`, or `host:port`);
    /// empty restores the environment / system proxy and deletes stored credentials.
    /// Credentials embedded as `user:pass@` are split into `SecretKey::ProxyAuth` and never
    /// written to `settings.toml`.
    Proxy(String),
    /// Custom proxy credentials for the OS credential store (`Some` saves, `None` deletes),
    /// and the address they are for. Refused when another proxy is set by then.
    /// Never written to `settings.toml` and redacted in `Debug`.
    ProxyAuth {
        address: String,
        auth: Option<ProxyAuth>,
    },
    /// The lyrics' text size (the window applies it).
    LyricsSize(LyricsSize),
    /// How large cards are in grids (the window applies it).
    CardSize(CardSize),
    /// The whole window's zoom in percent (the window applies it).
    Zoom(u8),
    /// Reduce motion (the window applies it).
    ReduceMotion(ReduceMotion),
    /// Mono on the master bus.
    Mono(bool),
    /// The left/right balance in tenths, -10..=10.
    Balance(i8),
    /// Where the main window was left (the window saves it as it settles and at quit).
    MainWindow(WindowPlace),
    /// The sidebar folded to its icon rail, or unfolded (the window applies it).
    SidebarCollapsed(bool),
    /// Only the pins and what was played lately in the sidebar (the window applies it).
    SidebarShort(bool),
    /// What the sidebar lists (the window applies it).
    SidebarKind(SidebarKind),
    /// The player bar's visualizer (the window applies it).
    BarVisualizer(BarVisualizer),
    /// The colour theme (the window applies it).
    ColourTheme(ColourTheme),
    /// The theme file the custom theme uses.
    CustomTheme(Option<String>),
}

impl Change {
    pub fn apply(&self, s: &mut Settings) {
        match self.clone() {
            Change::PreferSongVersions(v) => s.prefer_song_versions = v,
            Change::SkipNonMusicInRadio(v) => s.skip_non_music_in_radio = v,
            Change::SkipDisliked(v) => s.skip_disliked = v,
            Change::SkipExplicit(v) => s.skip_explicit = v,
            Change::Sponsorblock(v) => s.sponsorblock = v,
            Change::OutputDevice(v) => s.output_device = v,
            Change::KeepPlayingOnOutputDeviceChange(v) => {
                s.keep_playing_on_output_device_change = v
            }
            Change::FindSpeakers(v) => s.find_speakers = v,
            Change::KeepAwakeOnSpeaker(v) => s.keep_awake_on_speaker = v,
            Change::Scrobbling(v) => s.scrobbling = v,
            Change::Scrobble(v) => s.lastfm_enabled = v,
            Change::ListenBrainz(v) => s.listenbrainz_enabled = v,
            Change::ScrobbleOtherMedia(v) => s.scrobble_other_media = v,
            Change::AlternativeTitles(v) => s.alternative_titles = v,
            Change::AlternativeArtists(v) => s.alternative_artists = v,
            Change::Discord(v) => s.discord = v,
            Change::DiscordOptions(v) => s.discord_options = v,
            Change::Notifications(v) => s.notifications = v,
            Change::CloseAction(v) => s.close_action = v,
            Change::TrayNoticeShown => s.tray_notice_shown = true,
            Change::Accent(v) => s.accent = v,
            Change::ThemeAccent(v) => s.theme_accent = v,
            Change::CustomAccent(v) => {
                s.accent = Accent::Custom;
                s.custom_accent = v;
            }
            Change::Theme(v) => s.theme = v,
            Change::Hotkeys(v) => s.hotkeys = v,
            Change::QuickSearch(v) => s.quick_search = v,
            Change::QuickSearchKey(v) => s.quick_search_key = v,
            Change::Lyrics(v) => s.lyrics = v,
            Change::LyricsLrclib(v) => s.lyrics_lrclib = v,
            Change::LyricsWordTimed(v) => s.lyrics_word_timed = v,
            Change::LyricsTranslation(v) => s.lyrics_translation = v,
            Change::LyricsTranslationTarget(v) => s.lyrics_translation_target = v,
            Change::LyricsRomanization(v) => s.lyrics_romanization = v,
            Change::DesktopLyrics(v) => s.desktop_lyrics = v,
            Change::MiniLyrics(v) => s.mini_lyrics = v,
            Change::MiniLarge(v) => s.mini_large = v,
            Change::MiniPlace(v) => s.mini_place = v,
            Change::MiniCorner(v) => {
                s.mini_corner = v;
                s.mini_place = None;
            }
            Change::LibraryListView(v) => s.library_list_view = v,
            Change::Autoplay(v) => s.autoplay = v,
            Change::PlayHistory(v) => s.play_history = v,
            Change::CheckForUpdates(v) => s.check_for_updates = v,
            Change::InstallUpdates(v) => s.install_updates = v,
            Change::Pins(identity, pins) => {
                if pins.is_empty() {
                    s.pins.remove(&identity);
                } else {
                    s.pins.insert(identity, pins);
                }
            }
            Change::LocalApi(v) => s.local_api = v,
            Change::LocalApiPort(v) => s.local_api_port = v,
            Change::Amuse(v) => s.amuse = v,
            Change::Language(v) => s.language = v,
            Change::VolumeStep(v) => s.volume_step = v,
            Change::StreamingQuality(v) => s.streaming_quality = v,
            Change::TrayClickOpensWindow(v) => s.tray_click_opens_window = v,
            Change::StartInTray(v) => s.start_in_tray = v,
            Change::Tooltips(v) => s.tooltips = v,
            Change::SystemTitleBar(v) => s.system_title_bar = v,
            Change::Backdrop(v) => s.backdrop = v,
            Change::FrostedGlass(v) => s.frosted_glass = v,
            Change::LyricsEffects(v) => s.lyrics_effects = v,
            Change::Renderer(v) => s.renderer = v,
            Change::SettingsInSuggestions(v) => s.settings_in_suggestions = v,
            Change::Shortcuts(v) => s.shortcuts = v,
            Change::ContinueListening(v) => s.continue_listening = v,
            Change::ShortcutSuggestions(v) => s.shortcut_suggestions = v,
            Change::KeepListeningStats(v) => s.keep_listening_stats = v,
            Change::Equalizer(v, bands) => {
                s.equalizer = v;
                s.equalizer_bands = bands;
            }
            Change::Loudness(v) => s.loudness = v,
            Change::MatchVolumes(v) => s.match_volumes = v,
            Change::SkipSilence(v) => s.skip_silence = v,
            Change::Crossfade(v) => s.crossfade = v,
            Change::FadeOnSkip(v) => s.fade_on_skip = v,
            Change::PlaybackSpeed(v) => s.playback_speed = v,
            Change::PitchFollowsSpeed(v) => s.pitch_follows_speed = v,
            Change::SleepTimer(v) => s.sleep_timer = v,
            Change::SleepFade(v) => s.sleep_fade = v,
            Change::SignInBrowser(v) => s.sign_in_browser = Some(v),
            Change::DnsOverHttps(v) => s.dns_over_https = v,
            Change::Proxy(v) => match featherplay_proxy::split_credentials(&v) {
                Ok(Some((clean, _))) => s.proxy = clean,
                Ok(None) => s.proxy = String::new(),
                Err(_) => {}
            },
            Change::ProxyAuth { .. } => {}
            Change::LyricsSize(v) => s.lyrics_size = v,
            Change::CardSize(v) => s.card_size = v,
            Change::Zoom(v) => s.zoom = v,
            Change::ReduceMotion(v) => s.reduce_motion = v,
            Change::Mono(v) => s.mono = v,
            Change::Balance(v) => {
                s.balance = v.clamp(-Settings::BALANCE_MAX, Settings::BALANCE_MAX)
            }
            Change::MainWindow(v) => s.main_window = Some(v),
            Change::SidebarCollapsed(v) => s.sidebar_collapsed = v,
            Change::SidebarShort(v) => s.sidebar_short = v,
            Change::SidebarKind(v) => s.sidebar_kind = v,
            Change::BarVisualizer(v) => s.bar_visualizer = v,
            Change::ColourTheme(v) => s.colour_theme = v,
            Change::CustomTheme(v) => s.custom_theme = v,
        }
    }
}

impl Controller {
    pub(super) fn change(&mut self, change: Change) {
        log!("setting {}", describe(&change));
        match &change {
            Change::Proxy(raw) => {
                let find = Settings::put_aside(&self.paths).is_some();
                let edit = apply_proxy_change(&mut self.settings, raw, find);
                return self.proxy_changed(edit);
            }
            Change::ProxyAuth { address, auth } => {
                let edit = apply_proxy_auth_change(&mut self.settings, address, auth.as_ref());
                return self.proxy_changed(edit);
            }
            _ => {}
        }
        change.apply(&mut self.settings);
        self.save_settings();
        self.changed(change);
    }

    pub(super) fn apply_settings(&mut self, edit: &featherplay_store::portable::Edit) -> bool {
        let mut next = self.settings.clone();
        edit.apply(&mut next);
        if !self.settings_file.replace(&next) {
            return false;
        }
        // All observers must see the final settings, even from the first effect.
        // Feed the player one set of preferences, not a series of queue edits.
        let old = std::mem::replace(&mut self.settings, next);
        let s = &self.settings;
        let prefs_changed = crate::controller::prefs(&old) != crate::controller::prefs(s);
        let speed_changed = s.playback_speed != old.playback_speed;
        if speed_changed {
            self.audio.set_speed(self.effective_speed());
        }
        if s.crossfade != old.crossfade {
            self.audio.set_crossfade(self.crossfades());
        }
        let room_changed = s.listen_together_everyone != old.listen_together_everyone
            || s.listen_together_skip_unplayable != old.listen_together_skip_unplayable;
        // A provider can be turned on together with its parent switch. Start
        // it once, using only the connection already on this computer.
        if s.scrobble_other_media != old.scrobble_other_media
            || s.alternative_titles != old.alternative_titles
            || s.alternative_artists != old.alternative_artists
        {
            self.scrobblers.set_options(s);
        }
        let discord_options = s.discord_options != old.discord_options;
        let both = s.scrobbling != old.scrobbling;
        let changes = [
            (s.keep_listening_stats != old.keep_listening_stats)
                .then_some(Change::KeepListeningStats(s.keep_listening_stats)),
            (s.sponsorblock != old.sponsorblock).then_some(Change::Sponsorblock(s.sponsorblock)),
            (both || s.lastfm_enabled != old.lastfm_enabled)
                .then_some(Change::Scrobble(s.lastfm_enabled)),
            (both || s.listenbrainz_enabled != old.listenbrainz_enabled)
                .then_some(Change::ListenBrainz(s.listenbrainz_enabled)),
            // Applying options already starts an enabled presence. Stop an
            // existing presence first when the file turns Discord off.
            (s.discord != old.discord && (!s.discord || !discord_options))
                .then_some(Change::Discord(s.discord)),
            discord_options.then(|| Change::DiscordOptions(s.discord_options.clone())),
            (s.skip_explicit != old.skip_explicit).then_some(Change::SkipExplicit(s.skip_explicit)),
            (s.pitch_follows_speed != old.pitch_follows_speed)
                .then_some(Change::PitchFollowsSpeed(s.pitch_follows_speed)),
            (s.skip_silence != old.skip_silence).then_some(Change::SkipSilence(s.skip_silence)),
            (s.sleep_timer != old.sleep_timer).then_some(Change::SleepTimer(s.sleep_timer)),
            (s.streaming_quality != old.streaming_quality)
                .then_some(Change::StreamingQuality(s.streaming_quality)),
            (s.equalizer != old.equalizer || s.equalizer_bands != old.equalizer_bands)
                .then_some(Change::Equalizer(s.equalizer, s.equalizer_bands)),
            (s.loudness != old.loudness).then_some(Change::Loudness(s.loudness)),
            (s.match_volumes != old.match_volumes).then_some(Change::MatchVolumes(s.match_volumes)),
            (s.mono != old.mono || s.balance != old.balance).then_some(Change::Mono(s.mono)),
            (s.keep_playing_on_output_device_change != old.keep_playing_on_output_device_change)
                .then_some(Change::KeepPlayingOnOutputDeviceChange(
                    s.keep_playing_on_output_device_change,
                )),
        ];
        for change in changes.into_iter().flatten() {
            self.changed(change);
        }
        if room_changed {
            self.share_room_defaults();
        }
        if prefs_changed {
            self.input(Input::SetPrefs(self.playback_prefs()));
        }
        if speed_changed {
            self.push_now_playing();
        }
        true
    }

    fn changed(&mut self, change: Change) {
        match change {
            Change::PreferSongVersions(_)
            | Change::SkipNonMusicInRadio(_)
            | Change::ScrobbleOtherMedia(_) => {
                self.input(Input::SetPrefs(self.playback_prefs()));
                self.scrobblers.set_options(&self.settings);
            }
            // The autoplay tracks not played yet go when it's turned off.
            Change::Autoplay(_) => self.input(Input::SetPrefs(self.playback_prefs())),
            Change::SkipDisliked(_) | Change::FadeOnSkip(_) => {
                self.input(Input::SetPrefs(self.playback_prefs()))
            }
            Change::SkipExplicit(_) => self.apply_filters(),
            // From the next song's end; the decoders start finding where songs end.
            Change::Crossfade(_) => {
                self.audio.set_crossfade(self.crossfades());
                self.input(Input::SetPrefs(self.playback_prefs()));
            }
            // Heard within ~30 ms. Scrobbling counts the song's time from the next tick;
            // the bar, Discord and the media card follow the new rate.
            Change::PlaybackSpeed(_) => {
                self.audio.set_speed(self.effective_speed());
                self.input(Input::SetPrefs(self.playback_prefs()));
                self.push_now_playing();
            }
            Change::PitchFollowsSpeed(on) => self.audio.set_pitch_follows_speed(on),
            // At once, without a fade, and the volume comes back.
            Change::SleepTimer(false) => self.sleep_action(crate::controller::SleepAction::Off),
            // Streams already resolved keep their format.
            Change::StreamingQuality(q) => self.resolver.set_quality(stream_quality(q)),
            // Heard within a device buffer, mid-song too.
            Change::Equalizer(..) => self.audio.set_equalizer(equalizer_bands(&self.settings)),
            Change::Loudness(l) => self.audio.set_compressor(compressor(l)),
            // The playing songs move to their new level within ~150 ms.
            Change::MatchVolumes(on) => self.audio.set_match_volumes(on),
            // Heard within a device buffer, on speakers too.
            Change::Mono(_) | Change::Balance(_) => self.audio.set_stereo(
                self.settings.mono,
                crate::controller::balance(&self.settings),
            ),
            // From the next silence the decoder reaches.
            // The bar's marks follow at once.
            Change::SkipSilence(_) => {
                self.audio.set_skip_silences(self.effective_skip_silences());
                self.push_marks();
            }
            Change::Sponsorblock(false) => self.segments = None,
            Change::KeepListeningStats(true) => {
                // The choice is known from here on, whatever the file said at the start.
                if std::mem::take(&mut self.settings.listening_stats_unknown) {
                    self.recover_listen();
                }
            }
            Change::KeepListeningStats(false) => self.stop_recording(),
            Change::OutputDevice(name) => self.audio.set_device(name.as_deref()),
            Change::KeepPlayingOnOutputDeviceChange(on) => {
                self.audio.set_keep_playing_on_output_device_change(on)
            }
            Change::Scrobbling(_) => {
                self.restart_scrobbler(Service::Lastfm);
                self.restart_scrobbler(Service::ListenBrainz);
            }
            Change::Scrobble(_) => self.restart_scrobbler(Service::Lastfm),
            Change::ListenBrainz(_) => self.restart_scrobbler(Service::ListenBrainz),
            Change::AlternativeTitles(_) | Change::AlternativeArtists(_) => {
                self.scrobblers.set_options(&self.settings)
            }
            Change::Discord(true) => {
                if self.presence.is_none() {
                    self.presence = start_presence(&self.settings, &self.tx);
                    if self.presence.is_none() {
                        (self.ui.events)(UiEvent::Discord(presence::off_status_for(
                            &self.settings.discord_options,
                        )));
                    }
                    // Shows the current track on the new connection.
                    self.shown = None;
                    self.push_now_playing();
                }
            }
            Change::Discord(false) => {
                if let Some(p) = self.presence.take() {
                    // Clears the activity; waits up to a second for Discord.
                    crate::task::blocking_detached(&tokio::runtime::Handle::current(), move || {
                        p.quit()
                    });
                }
                (self.ui.events)(UiEvent::Discord(presence::off_status_for(
                    &self.settings.discord_options,
                )));
            }
            Change::DiscordOptions(o) => {
                presence::note_options(&o);
                let has_id = presence::effective_client_id(&o).is_some();
                match (self.presence.is_some(), self.settings.discord, has_id) {
                    (true, _, true) => {
                        if let Some(p) = &self.presence {
                            p.set_options(&o);
                        }
                    }
                    (true, _, false) => {
                        if let Some(p) = self.presence.take() {
                            crate::task::blocking_detached(
                                &tokio::runtime::Handle::current(),
                                move || p.quit(),
                            );
                        }
                        (self.ui.events)(UiEvent::Discord(presence::off_status_for(&o)));
                    }
                    (false, true, true) => {
                        self.presence = start_presence(&self.settings, &self.tx);
                        if self.presence.is_none() {
                            (self.ui.events)(UiEvent::Discord(presence::off_status_for(&o)));
                        }
                        self.shown = None;
                        self.push_now_playing();
                    }
                    (false, _, _) => {
                        (self.ui.events)(UiEvent::Discord(presence::off_status_for(&o)));
                    }
                }
            }
            Change::LocalApi(true) => self.start_local_api(),
            Change::LocalApi(false) => self.stop_local_api(),
            Change::LocalApiPort(_) => self.local_api_port_changed(),
            Change::Amuse(true) => self.start_amuse(),
            Change::Amuse(false) => self.stop_amuse(),
            // From the next lookup; the streams and refusals of the old route go.
            Change::DnsOverHttps(on) => {
                featherplay_proxy::doh::set(on);
                self.route_changed();
            }
            // Read when needed (notifications, SponsorBlock on) or applied by the window
            // (the close button, the accent, the theme, hotkeys).
            _ => {}
        }
    }
}

/// The change for the log: the setting and its new value (device names included, never
/// secrets or proxy credentials).
fn describe(c: &Change) -> String {
    match c {
        Change::Hotkeys(Some(h)) => {
            format!("hotkeys {} / {} / {}", h.play_pause, h.next, h.previous)
        }
        Change::Proxy(p) => match featherplay_proxy::validate_custom(p) {
            Ok(Some(proxy)) => {
                let auth = if proxy.has_auth() { " (auth)" } else { "" };
                format!("proxy {}{auth}", proxy.kind())
            }
            Ok(None) => "proxy off".into(),
            Err(_) => "proxy (invalid)".into(),
        },
        // A device can carry a person's name, and a pin's key and ids name an account's lists.
        Change::OutputDevice(Some(_)) => "output device: a chosen one".into(),
        Change::Pins(_, ids) => format!("pins: {}", ids.len()),
        Change::ProxyAuth { auth: Some(_), .. } => "proxy credentials saved".into(),
        Change::ProxyAuth { auth: None, .. } => "proxy credentials cleared".into(),
        other => format!("{other:?}"),
    }
}

/// Every edit selects its route immediately. Only the keyring operation can
/// wait behind an unlock prompt. At most one more edit is kept while it waits.
#[derive(Default)]
pub(crate) struct ProxySaves {
    worker: super::KeyringWork,
    result: Option<tokio::sync::oneshot::Receiver<Result<ProxySaved, ()>>>,
}

/// What came of an edit in the credential store.
pub(crate) enum ProxySaved {
    Login,
    NoLogin,
    /// The login that was there already, as the URL it was saved with.
    Found(String),
}

impl ProxySaves {
    pub(crate) fn pending(&self) -> bool {
        self.result.is_some()
    }

    fn submit(&mut self, save: impl FnOnce() -> Result<ProxySaved, ()> + Send + 'static) {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.result = Some(rx);
        self.worker.submit(move || {
            let _ = tx.send(save());
        });
    }

    pub(crate) async fn finish(&mut self) -> Result<ProxySaved, ()> {
        let rx = self.result.as_mut().expect("pending proxy save");
        let result = rx.await.unwrap_or(Err(()));
        self.result = None;
        result
    }
}

impl Controller {
    fn proxy_changed(&mut self, edit: Option<ProxyEdit>) {
        let Some(edit) = edit else { return };
        let (edit, for_now) = edit.kept(Settings::held(&self.paths));
        if for_now {
            (self.ui.events)(UiEvent::Toast(tr!(
                "featherplay can't read its settings, so your proxy credentials aren't saved. They last until featherplay closes."
            )));
        }
        match edit {
            ProxyEdit::Preserve => {}
            ProxyEdit::Replace(url) => {
                self.proxy_saves.submit(move || save_proxy(url.as_deref()));
            }
            ProxyEdit::Find => self.proxy_saves.submit(|| {
                Ok(get_secret(SecretKey::ProxyAuth).map_or(ProxySaved::NoLogin, ProxySaved::Found))
            }),
        }
        self.save_settings();
        self.route_changed();
    }

    /// Restores saved proxy credentials once a late-starting keyring appears, if the
    /// configured proxy still expects them and the user hasn't edited it meanwhile.
    pub(super) fn restore_late_proxy(&mut self) -> bool {
        if !self.settings.use_saved_proxy_auth
            || self.settings.proxy.is_empty()
            || featherplay_proxy::custom().is_some_and(|p| p.has_auth())
            || self.proxy_saves.pending()
        {
            return false;
        }
        let outside = self.account.outside;
        self.proxy_saves.submit(move || {
            Ok(outside
                .get(SecretKey::ProxyAuth)
                .map_or(ProxySaved::NoLogin, ProxySaved::Found))
        });
        true
    }

    pub(crate) fn proxy_saved(&mut self, result: Result<ProxySaved, ()>) {
        match result {
            Ok(ProxySaved::Login) => {
                self.settings.use_saved_proxy_auth = true;
                self.save_settings();
            }
            Ok(ProxySaved::NoLogin) => {}
            Ok(ProxySaved::Found(saved)) => {
                if use_found_login(&mut self.settings, &saved) {
                    self.save_settings();
                    self.route_changed();
                    // The window reads the login's name with the next state.
                    self.push_state();
                }
            }
            Err(()) => (self.ui.events)(UiEvent::ToastError(tr!(
                "Couldn't save your proxy credentials. They last until featherplay closes."
            ))),
        }
        if std::mem::take(&mut self.account.late_login_after_proxy) {
            self.start_late_login();
        }
    }
}

enum ProxyEdit {
    Preserve,
    Replace(Option<String>),
    /// The saved login stays, and is used if it's this address's.
    Find,
}

impl ProxyEdit {
    /// The edit as far as it's kept, and whether it has a login that isn't. While the
    /// settings can't be read, the login in the credential store belongs to the address
    /// in that file: it's neither replaced nor deleted.
    fn kept(self, held: bool) -> (ProxyEdit, bool) {
        match self {
            ProxyEdit::Replace(url) if held => (ProxyEdit::Preserve, url.is_some()),
            edit => (edit, false),
        }
    }
}

/// The login in `saved`, a URL as `save_proxy` writes it, if that's the host of `address`.
pub(crate) fn login_for(address: &str, saved: &str) -> Option<String> {
    if !featherplay_proxy::same_host(address, saved) {
        return None;
    }
    featherplay_proxy::split_credentials(saved).ok()??.1
}

/// Uses the login found in the credential store with the proxy now set, if it's that one's.
/// Old logins were saved without their address: whose they are can't be told.
fn use_found_login(settings: &mut Settings, saved: &str) -> bool {
    let found = saved.contains("://")
        && login_for(&settings.proxy, saved)
            .and_then(|auth| {
                featherplay_proxy::combine_credentials(&settings.proxy, Some(&auth)).ok()
            })
            .is_some_and(|url| featherplay_proxy::set_custom(&url).is_ok());
    settings.use_saved_proxy_auth |= found;
    found
}

/// `find`: the settings were damaged, so the login in the credential store may belong to the
/// address typed again. An address without a login looks for it then, and deletes nothing.
fn apply_proxy_change(settings: &mut Settings, raw: &str, find: bool) -> Option<ProxyEdit> {
    let (clean, auth) = match featherplay_proxy::split_credentials(raw) {
        Ok(Some(pair)) => pair,
        Ok(None) => (String::new(), None),
        Err(e) => {
            log!("proxy: rejected invalid proxy setting: {e}");
            return None;
        }
    };
    if auth.is_none() && featherplay_proxy::same_host(&settings.proxy, &clean) {
        if let Err(e) = featherplay_proxy::set_custom_preserving_auth(&clean) {
            log!("proxy: rejected invalid proxy setting: {e}");
            return None;
        }
        settings.proxy = clean;
        return Some(ProxyEdit::Preserve);
    }
    let edit = apply_proxy_and_auth(settings, clean, auth.as_deref())?;
    Some(if find && auth.is_none() {
        ProxyEdit::Find
    } else {
        edit
    })
}

fn apply_proxy_auth_change(
    settings: &mut Settings,
    address: &str,
    auth: Option<&ProxyAuth>,
) -> Option<ProxyEdit> {
    let Ok(Some((clean, _))) = featherplay_proxy::split_credentials(&settings.proxy) else {
        return auth.is_none().then(|| {
            settings.use_saved_proxy_auth = false;
            ProxyEdit::Replace(None)
        });
    };
    let meant = featherplay_proxy::split_credentials(address);
    if !matches!(meant, Ok(Some((meant, _))) if meant == clean) {
        log!("proxy: refused credentials for another address");
        return None;
    }
    apply_proxy_and_auth(settings, clean, auth.map(ProxyAuth::as_str))
}

fn apply_proxy_and_auth(
    settings: &mut Settings,
    clean: String,
    auth: Option<&str>,
) -> Option<ProxyEdit> {
    let combined = featherplay_proxy::combine_credentials(&clean, auth)
        .and_then(|url| featherplay_proxy::set_custom(&url).map(|_| url));
    let combined = match combined {
        Ok(url) => url,
        Err(e) => {
            log!("proxy: rejected invalid proxy setting: {e}");
            return None;
        }
    };
    // Persist the address without auth until the matching keyring write succeeds.
    // The full URL belongs only in the keyring, so a failed settings write can't
    // pair an old address with a different host's password either.
    settings.proxy = clean;
    settings.use_saved_proxy_auth = false;
    Some(ProxyEdit::Replace(auth.map(|_| combined)))
}

fn save_proxy(url: Option<&str>) -> Result<ProxySaved, ()> {
    if let Some(url) = url {
        set_secret(SecretKey::ProxyAuth, url).map_err(|e| {
            log!("proxy: saving credentials failed: {e}");
        })?;
        Ok(ProxySaved::Login)
    } else {
        if let Err(e) = delete_secret(SecretKey::ProxyAuth) {
            log!("proxy: deleting credentials failed: {e}");
        }
        Ok(ProxySaved::NoLogin)
    }
}

#[cfg(test)]
mod tests {
    use featherplay_core::player::ListEnd;

    use super::*;

    #[test]
    fn a_custom_colour_is_picked_and_kept_while_another_accent_is_in_use() {
        let mut s = Settings::default();
        Change::CustomAccent(AccentColour(0x3A7BFF)).apply(&mut s);
        assert_eq!(s.accent, Accent::Custom);
        assert_eq!(s.custom_accent, AccentColour(0x3A7BFF));
        Change::Accent(Accent::Teal).apply(&mut s);
        assert_eq!(s.custom_accent, AccentColour(0x3A7BFF));
    }

    #[test]
    fn a_chosen_corner_takes_the_mini_player_from_where_it_was_put() {
        let mut s = Settings::default();
        let place = MiniPlace {
            top: true,
            left: false,
            gaps: [100., 300.],
            high: 210.,
            screen: "ONE".into(),
            bounds: [0, 0, 1920, 1080],
        };
        Change::MiniPlace(Some(place)).apply(&mut s);
        assert!(s.mini_place.is_some());
        Change::MiniCorner(MiniCorner::TopLeft).apply(&mut s);
        assert_eq!((s.mini_corner, s.mini_place), (MiniCorner::TopLeft, None));
    }

    /// The changes that do more than set their one field.
    #[test]
    fn the_changes_with_more_than_a_field_land_whole() {
        let mut s = Settings::default();
        let place = WindowPlace {
            width: 900.0,
            height: 700.0,
            position: None,
            scale: 1.0,
            maximised: true,
            monitor: None,
        };
        let changes = [
            Change::TrayNoticeShown,
            Change::LyricsTranslation(true),
            Change::LyricsTranslationTarget("pt-BR".into()),
            Change::LyricsRomanization(true),
            Change::Equalizer(Equalizer::Custom, [4, 0, -3, 0, 2]),
            Change::SignInBrowser("brave".into()),
            Change::MainWindow(place),
            Change::Pins("".into(), vec!["a".into()]),
            Change::Pins("2".into(), vec!["b".into()]),
        ];
        for c in &changes {
            c.apply(&mut s);
        }
        assert!(s.tray_notice_shown);
        assert!(s.lyrics_translation && s.lyrics_romanization);
        assert_eq!(s.lyrics_translation_target, "pt-BR");
        assert_eq!(
            (s.equalizer, s.equalizer_bands),
            (Equalizer::Custom, [4, 0, -3, 0, 2])
        );
        assert_eq!(s.sign_in_browser.as_deref(), Some("brave"));
        assert!(s.main_window.is_some_and(|w| w.maximised));
        assert_eq!(s.pins.get("2"), Some(&vec!["b".to_string()]));
        // No pins left for an account: its entry goes.
        Change::Pins("".into(), Vec::new()).apply(&mut s);
        assert!(!s.pins.contains_key(""), "{:?}", s.pins);
        assert_eq!(
            s.volume,
            Settings::default().volume,
            "the volume isn't a page setting"
        );
    }

    /// The settings the player and the audio bus take converted: autoplay to the list's
    /// end, a crossfade of 0 to none, the speed in percent to a rate, the equalizer to bands.
    #[test]
    fn the_playback_settings_reach_the_player_and_the_audio_bus() {
        let mut s = Settings::default();
        let p = crate::controller::prefs(&s);
        assert_eq!(p.list_end, ListEnd::Autoplay, "autoplay on");
        assert_eq!((p.crossfade, p.fade_on_skip), (None, false), "no crossfade");
        assert_eq!(p.speed_percent, 100);
        assert_eq!(crate::controller::playback_speed(&s), 1.0);
        assert_eq!(equalizer_bands(&s), None, "equalizer off");

        s.autoplay = false;
        s.crossfade = 5;
        s.fade_on_skip = true;
        s.playback_speed = 75;
        s.equalizer = Equalizer::Bass;
        s.equalizer_bands = [1, 1, 1, 1, 1];
        let p = crate::controller::prefs(&s);
        assert_eq!(p.list_end, ListEnd::Restart, "autoplay off");
        assert_eq!(
            (p.crossfade, p.fade_on_skip),
            (Some(std::time::Duration::from_secs(5)), true)
        );
        assert_eq!(p.speed_percent, 75);
        assert_eq!(crate::controller::playback_speed(&s), 0.75);
        assert_eq!(equalizer_bands(&s), Some([8.0, 0.0, 0.0, 0.0, 0.0]));
    }

    #[test]
    fn keeping_playing_on_a_device_change_starts_off_and_toggles() {
        let mut s = Settings::default();
        assert!(
            !s.keep_playing_on_output_device_change,
            "off by default: a lost device pauses, as it always has"
        );
        Change::KeepPlayingOnOutputDeviceChange(true).apply(&mut s);
        assert!(s.keep_playing_on_output_device_change);
        Change::KeepPlayingOnOutputDeviceChange(false).apply(&mut s);
        assert!(!s.keep_playing_on_output_device_change);
    }

    #[test]
    fn describe_never_logs_custom_discord_app_id() {
        let opts = DiscordOptions {
            custom_app_id: "123456789012345678".into(),
            ..Default::default()
        };
        let logged = describe(&Change::DiscordOptions(opts));
        assert!(!logged.contains("123456789012345678"), "{logged}");
    }

    #[test]
    fn describe_never_logs_a_devices_name_or_what_is_pinned() {
        let device = describe(&Change::OutputDevice(Some("Ana's headphones".into())));
        assert_eq!(device, "output device: a chosen one");
        let pins = describe(&Change::Pins("7".into(), vec!["PLprivate".into()]));
        assert_eq!(pins, "pins: 1");
    }

    #[test]
    fn describe_never_logs_proxy_credentials() {
        let logged = describe(&Change::Proxy(
            "http://alice:supersecret@proxy.example:8080".into(),
        ));
        assert_eq!(logged, "proxy http (auth)");
        assert!(!logged.contains("alice") && !logged.contains("supersecret"));

        let socks = describe(&Change::Proxy("socks5://bob:hunter2@127.0.0.1:1080".into()));
        assert_eq!(socks, "proxy socks5 (auth)");
        assert!(!socks.contains("bob") && !socks.contains("hunter2"));

        let invalid = describe(&Change::Proxy("not a proxy secretpass".into()));
        assert_eq!(invalid, "proxy (invalid)");
        assert!(!invalid.contains("secretpass"));

        assert_eq!(describe(&Change::Proxy(String::new())), "proxy off");

        let auth = ProxyAuth::from_raw_pair("alice", "supersecret").unwrap();
        let to = |auth| Change::ProxyAuth {
            address: "http://proxy.example:8080".into(),
            auth,
        };
        let change = to(Some(auth));
        assert_eq!(describe(&change), "proxy credentials saved");
        assert!(!format!("{change:?}").contains("supersecret"));
        assert!(!format!("{change:?}").contains("alice"));
        assert_eq!(describe(&to(None)), "proxy credentials cleared");
    }

    #[test]
    fn proxy_change_applies_to_settings() {
        let mut s = Settings::default();
        Change::Proxy("socks5://127.0.0.1:1080".into()).apply(&mut s);
        assert_eq!(s.proxy, "socks5://127.0.0.1:1080");
        // Credentials embedded in Change::Proxy are stripped before touching Settings.
        Change::Proxy("http://ada:secret@proxy.example:8080".into()).apply(&mut s);
        assert_eq!(s.proxy, "http://proxy.example:8080");
        Change::Proxy(String::new()).apply(&mut s);
        assert_eq!(s.proxy, "");
    }

    #[test]
    fn proxy_credentials_stay_with_their_host_when_either_save_fails() {
        use crate::controller::startup::{PROXY_TEST_LOCK, apply_startup_proxy_with};
        let _lock = PROXY_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let original = Settings {
            proxy: "http://first.example:8080".into(),
            ..Settings::default()
        };
        let mut settings = original.clone();
        let mut stored = "old:dummy".to_owned();
        let restart = |settings: &mut Settings, saved: &str| {
            apply_startup_proxy_with(
                settings,
                || Some(saved.to_owned()),
                |_| unreachable!(),
                |_| unreachable!(),
            );
        };

        // Existing installations can still read bare userinfo from the keyring.
        restart(&mut settings, &stored);
        assert_eq!(featherplay_proxy::custom_username().as_deref(), Some("old"));

        // A locked keyring leaves the old value in place. Never use it on the new host.
        assert!(matches!(
            apply_proxy_change(&mut settings, "http://second.example:8080", false),
            Some(ProxyEdit::Replace(None))
        ));
        assert_eq!(settings.proxy, "http://second.example:8080");
        restart(&mut settings, &stored);
        assert!(!featherplay_proxy::custom().unwrap().has_auth());

        // The inverse: a new secret reached the keyring before the address reached disk.
        let Some(ProxyEdit::Replace(Some(new))) =
            apply_proxy_change(&mut settings, "http://new:dummy@second.example:8080", false)
        else {
            panic!("missing keyring write")
        };
        stored = new;
        assert_eq!(stored, "http://new:dummy@second.example:8080");
        assert_eq!(settings.proxy, "http://second.example:8080");
        assert!(!settings.use_saved_proxy_auth);
        let mut reloaded = original;
        restart(&mut reloaded, &stored);
        assert!(!featherplay_proxy::custom().unwrap().has_auth());

        settings.use_saved_proxy_auth = true;
        restart(&mut settings, &stored);
        assert_eq!(featherplay_proxy::custom_username().as_deref(), Some("new"));
        assert!(matches!(
            apply_proxy_change(&mut settings, "https://second.example:8443", false),
            Some(ProxyEdit::Preserve)
        ));
        assert!(settings.use_saved_proxy_auth);
        assert_eq!(featherplay_proxy::custom_username().as_deref(), Some("new"));

        // The replacement works in memory even if the save fails, including
        // after another port change. The old password stays disabled on disk.
        let auth = ProxyAuth::from_raw_pair("bob", "p:ss@1").unwrap();
        let second = "https://second.example:8443";
        for other in [
            "https://proxy.example:8443",
            "http://second.example:8443",
            "",
        ] {
            assert!(apply_proxy_auth_change(&mut settings, other, Some(&auth)).is_none());
            assert!(apply_proxy_auth_change(&mut settings, other, None).is_none());
        }
        assert_eq!(featherplay_proxy::custom_username().as_deref(), Some("new"));
        let Some(ProxyEdit::Replace(Some(url))) =
            apply_proxy_auth_change(&mut settings, second, Some(&auth))
        else {
            panic!("missing keyring update")
        };
        assert_eq!(url, "https://bob:p%3Ass%401@second.example:8443");
        assert_eq!(settings.proxy, "https://second.example:8443");
        assert!(matches!(
            apply_proxy_change(&mut settings, "https://second.example:8444", false),
            Some(ProxyEdit::Preserve)
        ));
        assert_eq!(featherplay_proxy::custom_username().as_deref(), Some("bob"));
        assert!(!settings.use_saved_proxy_auth);

        settings.use_saved_proxy_auth = true;
        assert!(matches!(
            apply_proxy_auth_change(&mut settings, "https://second.example:8444", None),
            Some(ProxyEdit::Replace(None))
        ));
        assert!(!settings.use_saved_proxy_auth);
        apply_startup_proxy_with(
            &mut settings,
            || panic!("removed password should not be read"),
            |_| unreachable!(),
            |_| unreachable!(),
        );
        assert!(!featherplay_proxy::custom().unwrap().has_auth());
        assert!(matches!(
            apply_proxy_change(&mut settings, "", false),
            Some(ProxyEdit::Replace(None))
        ));
        assert!(settings.proxy.is_empty());
        assert_eq!(featherplay_proxy::custom(), None);
    }

    #[test]
    fn after_damaged_settings_the_same_proxy_finds_its_saved_login() {
        let _lock = crate::controller::startup::PROXY_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let saved = "http://ada:dummy@proxy.example:8080";
        let mut s = Settings::default();
        // A mistyped address and turning the proxy off delete nothing, and find nothing.
        for other in ["http://proxi.example:8080", ""] {
            let edit = apply_proxy_change(&mut s, other, true);
            assert!(matches!(edit, Some(ProxyEdit::Find)), "{other}");
            assert!(!use_found_login(&mut s, saved) && !s.use_saved_proxy_auth);
            assert_eq!(featherplay_proxy::custom_username(), None);
        }
        let edit = apply_proxy_change(&mut s, "http://proxy.example:8080", true);
        assert!(matches!(edit, Some(ProxyEdit::Find)));
        assert!(
            !use_found_login(&mut s, "ada:dummy"),
            "whose it is isn't known"
        );
        assert!(use_found_login(&mut s, saved) && s.use_saved_proxy_auth);
        assert_eq!(s.proxy, "http://proxy.example:8080");
        assert_eq!(featherplay_proxy::custom_username().as_deref(), Some("ada"));
        featherplay_proxy::clear_custom();
    }

    #[test]
    fn while_the_settings_are_held_the_saved_proxy_login_stays() {
        for url in [
            None,
            Some("http://ada:dummy@proxy.example:8080".to_string()),
        ] {
            let login = url.is_some();
            let (edit, for_now) = ProxyEdit::Replace(url.clone()).kept(true);
            assert!(matches!(edit, ProxyEdit::Preserve) && for_now == login);
            let (edit, for_now) = ProxyEdit::Replace(url.clone()).kept(false);
            assert!(matches!(edit, ProxyEdit::Replace(kept) if kept == url) && !for_now);
        }
    }

    #[tokio::test]
    async fn a_delayed_proxy_save_cannot_reenable_cleared_credentials() {
        let mut saves = ProxySaves::default();
        let (unlock, locked) = std::sync::mpsc::channel();
        let (started, waiting) = tokio::sync::oneshot::channel();
        saves.submit(move || {
            started.send(()).unwrap();
            locked.recv().unwrap();
            Ok(ProxySaved::Login)
        });
        waiting.await.unwrap();
        saves.submit(|| panic!("superseded password"));
        saves.submit(|| Ok(ProxySaved::NoLogin));
        assert!(saves.pending());
        unlock.send(()).unwrap();
        assert!(matches!(saves.finish().await, Ok(ProxySaved::NoLogin)));
        assert!(!saves.pending());
        saves.submit(|| Err(()));
        assert!(saves.finish().await.is_err());

        let (unlock, locked) = std::sync::mpsc::channel();
        let (started, waiting) = tokio::sync::oneshot::channel();
        saves.submit(move || {
            started.send(()).unwrap();
            locked.recv().unwrap();
            Ok(ProxySaved::Login)
        });
        waiting.await.unwrap();
        let (cleared, done) = tokio::sync::oneshot::channel();
        saves.submit(move || {
            cleared.send(()).unwrap();
            Ok(ProxySaved::NoLogin)
        });
        drop(saves);
        unlock.send(()).unwrap();
        done.await.expect("Clear outlives the controller");
    }
}
