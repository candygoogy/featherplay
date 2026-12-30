//! A playback failure keeps its action until dismissed or superseded. The
//! built-in Last.fm key is independent of the current music account.
use std::sync::Arc;

use featherplay_controller::task;
use featherplay_controller::{
    catalog::Source,
    controller::{AccountAction, AccountEvent, Action, Change, FileProblem, UiEvent},
    updates::Help,
};
use featherplay_core::{failure, model::TrackId, tr};

use crate::messages::Message;
use crate::{Page, State, account, menus};

#[derive(Default)]
pub(crate) struct Recovery {
    playback: Option<Arc<Problem>>,
    /// The song and the number of its connection notice, even under a newer one.
    connection: Option<(TrackId, u64)>,
    login: Option<Arc<Problem>>,
    lastfm: Option<Arc<Problem>>,
    held: Vec<Arc<Problem>>,
    told: bool,
    age_shown: bool,
}

enum Problem {
    Dns(&'static str),
    Helpers(&'static str),
    Stopped(&'static str, Help),
    Age(bool),
    /// The sign-out marker or the removal failed.
    LoginLeft(Option<u64>, bool),
    Files(FileProblem),
    Lastfm,
}

pub(crate) fn event(s: &mut State, event: &UiEvent) {
    let r = &mut s.recovery;
    if s.settings.dns_over_https && matches!(r.playback.as_deref(), Some(Problem::Dns(_))) {
        r.playback = None;
    }
    match event {
        UiEvent::Account { .. }
        | UiEvent::Identity(_)
        | UiEvent::AskIdentity
        | UiEvent::Unreachable => {
            r.playback = None;
            r.connection = None;
        }
        UiEvent::Stopped {
            text,
            help: Some(help),
            ..
        } => {
            r.playback = Some(Arc::new(Problem::Stopped(text, help.clone())));
        }
        UiEvent::Stopped {
            text,
            help: None,
            network_song,
        } => {
            s.notice(*text);
            if let Some(song) = network_song {
                s.recovery.connection = Some((song.clone(), s.messages.last()));
            }
        }
        UiEvent::TrackStarted(song) => recovered(s, &song.id),
        // Resuming an already loaded song need not announce a new track.
        UiEvent::Player(player) if player.audible => {
            if let Some(song) = &player.current {
                recovered(s, &song.id);
            }
        }
        UiEvent::HelpersFailed(text) => r.playback = Some(Arc::new(Problem::Helpers(text))),
        UiEvent::FilesHeld(problem) => {
            let card = Arc::new(Problem::Files(problem.clone()));
            if left_behind(problem) {
                // Other file warnings wait until the listener leaves Account.
                r.held.insert(0, card);
            } else {
                r.held.push(card);
            }
        }
        UiEvent::RefusedByDns(text) if !s.settings.dns_over_https => {
            r.playback = Some(Arc::new(Problem::Dns(text)));
        }
        UiEvent::AgeRestricted { signed_in } => {
            if matches!(r.playback.as_deref(), Some(Problem::Age(_))) {
                return;
            }
            if r.age_shown || r.playback.is_some() || s.hidden || s.desktop.hidden {
                s.notice(failure::age_restricted(*signed_in));
            } else {
                r.playback = Some(Arc::new(Problem::Age(*signed_in)));
            }
        }
        UiEvent::AccountNotice(AccountEvent::LoginLeft { retry, marked }) => {
            r.login =
                (retry.is_some() || !marked).then(|| Arc::new(Problem::LoginLeft(*retry, *marked)));
        }
        UiEvent::LastfmKeyRefused if !r.told => {
            r.lastfm.get_or_insert_with(|| Arc::new(Problem::Lastfm));
        }
        UiEvent::AccountNotice(
            AccountEvent::LastfmRefused { builtin: false, .. }
            | AccountEvent::LastfmKeys { custom: true },
        ) => r.lastfm = None,
        _ => {}
    }
}

fn recovered(s: &mut State, song: &TrackId) {
    if let Some((_, notice)) = s.recovery.connection.take_if(|(id, _)| id == song) {
        s.withdraw(notice);
    }
}

fn open_folder(s: &mut State, dir: std::path::PathBuf) {
    if cfg!(feature = "probe") {
        return;
    }
    let post = s.post();
    task::blocking_detached(&s.transport.runtime, move || {
        if featherplay_platform::open::path(&dir).is_err() {
            post.send(|s: &mut State| {
                s.notice(s.tr("Couldn't open the settings folder."));
            });
        }
    });
}

/// Something a sign-out should have cleared, told where it was asked for.
fn left_behind(problem: &FileProblem) -> bool {
    matches!(
        problem,
        FileProblem::PodcastsLeft | FileProblem::FoldersLeft(_)
    )
}

fn visible(s: &State) -> Option<&Arc<Problem>> {
    let problem = s
        .recovery
        .playback
        .as_ref()
        .or(s.recovery.login.as_ref())
        .or(s.recovery.held.first())
        .or(s.recovery.lastfm.as_ref())?;
    if s.hidden
        || s.desktop.hidden
        || (!cfg!(feature = "probe") && s.desktop.window.is_none())
        || s.asking()
        || menus::visible(s)
        || account::pending(s)
        // Where the person may be after signing out.
        || s.page == Page::Account && !match &**problem {
            Problem::LoginLeft(..) => true,
            Problem::Files(files) => left_behind(files),
            _ => false,
        }
        || s.preferences.editing()
    {
        return None;
    }
    Some(problem)
}

fn setting(s: &mut State, label: &'static str) {
    super::search(s, s.tr(label));
    s.navigate(Page::Settings);
}

// Recovery needs no signed-in session. A failed visitor client also yields
// Unreachable, even though there is no session to accept a catalog write.
fn same_account(s: &State, source: &Arc<Source>) -> bool {
    Arc::ptr_eq(source, &s.source())
        && match source.as_ref() {
            Source::Unreachable => matches!(s.transport.catalog.source(), Source::Unreachable),
            _ => s.transport.catalog.accepts_write(source),
        }
}

impl Problem {
    fn card(&self) -> (Message, &'static str) {
        match self {
            Self::Dns(text) => (Message::new(*text), failure::look_up_directly()),
            Self::Helpers(text) => (Message::new(*text), tr!("Copy diagnostics")),
            Self::Stopped(text, help) => (Message::new(*text), help.label),
            Self::Files(FileProblem::DamagedSettings(old)) => {
                let name = old.file_name().unwrap_or_default().to_string_lossy();
                let detail = tr!(
                    "featherplay kept your old file as {} and started with new settings. Your custom proxy, scrobbling, Discord status, adding plays to your history, SponsorBlock and update checks are off until you turn them on in Settings.",
                    name
                );
                (
                    Message::of(tr!("Your settings file was damaged"), detail),
                    tr!("Open folder"),
                )
            }
            Self::Files(FileProblem::HeldSettings) => (
                Message::of(
                    tr!("Couldn't read your settings"),
                    tr!(
                        "Another program may be using the file. Your custom proxy, scrobbling, Discord status, adding plays to your history, SponsorBlock and update checks are off. Your files are safe, but changes made now won't be saved. Restart featherplay to try again."
                    ),
                ),
                "",
            ),
            Self::Files(FileProblem::HeldFiles) => (
                Message::of(
                    tr!("Another program is using your files"),
                    tr!(
                        "Your queue or other saved items may be missing, but your files are safe. Changes made now won't be saved. Restart featherplay to get your saved items back."
                    ),
                ),
                "",
            ),
            Self::Files(FileProblem::PodcastsLeft) => (
                Message::of(
                    tr!("Couldn't clear all podcast data"),
                    tr!(
                        "Episode details may still be on this PC. Close apps using the files and restart featherplay."
                    ),
                ),
                "",
            ),
            Self::Files(FileProblem::FoldersLeft(_)) => (
                Message::of(
                    tr!("Couldn't clear all playlist folders"),
                    tr!(
                        "Some may still be on this PC. Close apps using the files, then open the folder and delete what's in it."
                    ),
                ),
                tr!("Open folder"),
            ),
            Self::Age(true) => (
                Message::new(failure::age_restricted(true)),
                tr!("Verify on YouTube"),
            ),
            Self::Age(false) => (Message::new(failure::age_restricted(false)), tr!("Sign in")),
            Self::LoginLeft(retry, false) => (
                Message::new(tr!(
                    "Couldn't save your sign-out. You may be signed in again when you restart featherplay."
                )),
                if retry.is_some() {
                    tr!("Try again")
                } else {
                    ""
                },
            ),
            Self::LoginLeft(_, true) => (
                Message::of(
                    tr!("Couldn't delete your saved sign-in"),
                    tr!("It may still be on this PC. This copy of featherplay won't use it."),
                ),
                tr!("Try again"),
            ),
            Self::Lastfm => (
                Message::new(tr!(
                    "Last.fm refused featherplay's key. Add your own key in Last.fm API settings or connect ListenBrainz in Settings > Scrobbling."
                )),
                tr!("Last.fm API settings"),
            ),
        }
    }

    fn act(&self, s: &mut State) {
        match self {
            Self::Dns(_) if !s.settings.dns_over_https => {
                super::save(s, Change::DnsOverHttps(true));
            }
            Self::Helpers(_) if !cfg!(feature = "probe") => super::services::copy_diagnostics(s),
            #[cfg(not(feature = "probe"))]
            Self::Stopped(_, help) if help.restart => {
                if !super::update::restart(s) {
                    setting(s, "Check for updates");
                }
            }
            Self::Stopped(_, help) if !cfg!(feature = "probe") => {
                super::services::open(s, &help.url)
            }
            Self::Age(true) if !cfg!(feature = "probe") => {
                super::services::open(s, "https://myaccount.google.com/age-verification");
            }
            Self::Age(false) => s.navigate(Page::Account),
            Self::Files(FileProblem::DamagedSettings(old)) => {
                if let Some(dir) = old.parent() {
                    open_folder(s, dir.to_owned());
                }
            }
            Self::Files(FileProblem::FoldersLeft(dir)) => open_folder(s, dir.clone()),
            Self::LoginLeft(Some(id), _) => {
                s.send(Action::Account(AccountAction::ForgetLogin(*id)));
            }
            Self::Lastfm => setting(s, "Last.fm API settings"),
            _ => {}
        }
    }

    // A queued press belongs only to the notice and account it was drawn for.
    fn dismiss(self: &Arc<Self>, s: &mut State) -> bool {
        if !visible(s).is_some_and(|current| Arc::ptr_eq(current, self)) {
            return false;
        }
        match self.as_ref() {
            Self::LoginLeft(..) => s.recovery.login = None,
            Self::Lastfm => s.recovery.lastfm = None,
            Self::Files(_) => drop(s.recovery.held.remove(0)),
            _ => s.recovery.playback = None,
        }
        true
    }
}

/// The problem that waits for the card, as a number that no other has.
pub(crate) fn waits(s: &State) -> Option<usize> {
    visible(s).map(|problem| Arc::as_ptr(problem) as usize)
}

/// It is on the card now.
pub(crate) fn shown(s: &mut State) {
    match visible(s).map(Arc::as_ref) {
        Some(Problem::Lastfm) if !s.recovery.told => {
            s.recovery.told = s.send(Action::Account(AccountAction::LastfmRefusalShown));
        }
        Some(Problem::Age(_)) => s.recovery.age_shown = true,
        _ => {}
    }
}

pub(crate) fn message(s: &State) -> Option<Message> {
    let problem = visible(s)?;
    let (card, action) = problem.card();
    let (primary, close) = (problem.clone(), problem.clone());
    let source = s.source();
    let mut message = card.failed().whole();
    if matches!(problem.as_ref(), Problem::Lastfm) {
        let brainz = problem.clone();
        let name = s.tr("Scrobble to ListenBrainz");
        message = message.button("recovery-brainz", name, false, move |s| {
            if brainz.dismiss(s) {
                setting(s, "ListenBrainz token");
            }
        });
    }
    if !action.is_empty() {
        message = message.button("recovery-action", action, true, move |s| {
            let any = matches!(
                primary.as_ref(),
                Problem::Lastfm | Problem::Files(_) | Problem::LoginLeft(..)
            );
            if (any || same_account(s, &source)) && primary.dismiss(s) {
                primary.act(s);
            }
        });
    }
    Some(message.close("recovery-close", move |s| {
        close.dismiss(s);
    }))
}

#[cfg(all(test, feature = "probe"))]
mod tests {
    use super::*;
    use rune::{Env, tooling::HeadlessScopeGuard};

    #[test]
    fn first_sound_withdraws_only_the_recovered_songs_connection_notice() {
        let mut s = crate::probe::start("still-home", true).unwrap();
        let song = s.current().unwrap().clone();
        s.event(UiEvent::Stopped {
            text: failure::Notice::Network.text(),
            help: None,
            network_song: Some(song.id.clone()),
        });
        let old = s.messages.last();
        // A different song doesn't resolve this stop.
        let mut other = song.clone();
        other.id.0.push_str("-other");
        s.event(UiEvent::TrackStarted(Box::new(other)));
        assert!(s.tells(old));
        s.notice("A newer notice");
        let later = s.messages.last();
        s.event(UiEvent::TrackStarted(Box::new(song)));
        assert!(!s.tells(old));
        assert!(s.tells(later));
    }

    #[test]
    fn helper_and_update_actions_survive_ordinary_notices() {
        let mut s = crate::probe::start("settings", true).unwrap();
        s.event(UiEvent::HelpersFailed("helpers"));
        s.event(UiEvent::Toast("other"));
        // It has the card first.
        assert!(s.messages.any());
        s.dismiss_notice();
        let helper = visible(&s).unwrap();
        assert!(matches!(helper.as_ref(), Problem::Helpers("helpers")));
        assert_eq!(helper.card().1, tr!("Copy diagnostics"));
        for restart in [false, true] {
            let help = Help {
                label: if restart {
                    "Restart to update"
                } else {
                    "Details"
                },
                url: "https://example.invalid/details".into(),
                restart,
            };
            s.event(UiEvent::Stopped {
                text: "stopped",
                help: Some(help.clone()),
                network_song: None,
            });
            assert!(
                matches!(visible(&s).unwrap().as_ref(), Problem::Stopped("stopped", actual) if actual == &help)
            );
        }
    }

    #[test]
    fn a_long_file_warning_keeps_close_below_the_title_bar() {
        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-home", true).unwrap();
        s.settings.language = "pt-BR".into();
        s.settings.zoom = 150;
        crate::i18n::Language::new(&s.settings);
        let old = std::path::Path::new("config").join("settings.toml.broken-20261226-154348");
        s.event(UiEvent::FilesHeld(FileProblem::DamagedSettings(old)));
        let mut rt = crate::browse::tests::still(s, (480., 600.));
        rt.step_headless(0.5);
        let [_, y, _, _] = rt.presented("recovery-close").unwrap().0;
        assert!(y >= crate::chrome::HEIGHT, "Close starts at {y}");
        let [left, _, width, _] = rt.presented("notice-details").unwrap().0;
        let [x, _, w, _] = rt.presented("recovery-action").unwrap().0;
        assert!((left + width - x - w).abs() <= 1.);
        rt.click("recovery-close");
        rt.frame(0.1);
        assert!(rt.find("recovery-close").is_none());
    }

    #[test]
    fn file_warnings_keep_the_privacy_details_and_wait_for_dismissal() {
        let _scope = HeadlessScopeGuard::enter();
        let file = "settings.toml.broken-20261226-154348";
        let warning = |rt: &mut rune::Runtime<State>, phrase: &str| {
            rt.frame(60.);
            assert!(rt.find("recovery-close").is_some(), "gone by itself");
            let all = rt.elements();
            let mut words = all.iter().filter(|e| e.path.contains("/said/"));
            let body = words
                .clone()
                .find(|e| e.text.as_ref().is_some_and(|t| t.contains(phrase)))
                .unwrap();
            let style = body.text_style.as_ref().unwrap();
            let headline = words.any(|e| {
                let [_, y, _, h] = e.rect;
                y + h <= body.rect[1] + 1.
                    && e.text_style.as_ref().is_some_and(|title| {
                        title.weight > style.weight && h <= title.line_height + 1.
                    })
            });
            assert!(headline, "expected a single line above lighter text");
            (body.text.clone().unwrap(), body.rect)
        };
        let privacy = |body: &str| {
            for term in [
                "proxy",
                "scrobbling",
                "Discord",
                "history",
                "SponsorBlock",
                "update checks",
            ] {
                assert!(body.contains(term), "{term}");
            }
        };
        for width in [480., 1280.] {
            let mut s = crate::probe::start("still-home", true).unwrap();
            let old = std::path::Path::new("config").join(file);
            s.event(UiEvent::FilesHeld(FileProblem::DamagedSettings(old)));
            s.event(UiEvent::FilesHeld(FileProblem::HeldSettings));
            s.event(UiEvent::FilesHeld(FileProblem::HeldFiles));
            s.event(UiEvent::Account { signed_in: true });
            s.event(UiEvent::HelpersFailed("helpers"));
            let mut rt = crate::browse::tests::still(s, (width, 600.));
            rt.click("recovery-close");
            let (body, [x, y, w, h]) = warning(&mut rt, file);
            privacy(&body);
            assert!(!body.contains("config"));
            assert_eq!(visible(&rt.state).unwrap().card().1, tr!("Open folder"));
            let [left, top, ..] = rt.presented("recovery-action").unwrap().0;
            assert!(x + w > left && y + h <= top, "narrow or beside the action");
            rt.click("recovery-action");

            let (body, _) = warning(&mut rt, "proxy");
            privacy(&body);
            assert!(rt.find("recovery-action").is_none());
            rt.click("recovery-close");
            warning(&mut rt, "queue");
            assert!(rt.find("recovery-action").is_none());
            rt.click("recovery-close");
            rt.frame(0.02);
            assert!(rt.find("recovery-close").is_none());
        }
    }

    #[test]
    fn a_login_that_was_left_can_be_deleted_again_until_it_is_gone() {
        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("still-home", true).unwrap();
        let mut actions = s.transport.capture_actions();
        let left =
            |retry, marked| UiEvent::AccountNotice(AccountEvent::LoginLeft { retry, marked });
        // The sign-out itself is told first, and other news doesn't take it away.
        s.event(UiEvent::Account { signed_in: false });
        s.event(left(Some(7), true));
        s.event(UiEvent::Unreachable);
        s.navigate(Page::Account);
        let mut rt = crate::browse::tests::still(s, (480., 600.));
        for marked in [true, false] {
            rt.click("recovery-action");
            rt.frame(0.02);
            assert!(matches!(
                actions.try_recv(),
                Ok(Action::Account(AccountAction::ForgetLogin(7)))
            ));
            assert!(rt.find("recovery-action").is_none());
            // Refused once more.
            rt.update(|s, _| s.event(left(Some(7), marked)));
            rt.frame(0.02);
            assert!(rt.find("recovery-action").is_some());
        }
        assert!(rt.elements().iter().any(|e| {
            e.text
                .as_ref()
                .is_some_and(|t| t.contains("signed in again"))
        }));
        rt.update(|s, _| s.event(left(None, true)));
        rt.frame(0.02);
        assert!(rt.find("recovery-action").is_none());
        rt.update(|s, _| {
            s.event(UiEvent::FilesHeld(FileProblem::HeldFiles));
            s.event(UiEvent::FilesHeld(FileProblem::PodcastsLeft));
            s.event(UiEvent::FilesHeld(FileProblem::FoldersLeft(
                "folders".into(),
            )));
        });
        rt.frame(60.);
        assert!(rt.elements().iter().any(|e| {
            e.text
                .as_ref()
                .is_some_and(|t| t.contains("Some may still be on this PC"))
                && !e.text_cut
        }));
        rt.click("recovery-action");
        rt.frame(60.);
        assert!(rt.elements().iter().any(|e| {
            e.text
                .as_ref()
                .is_some_and(|t| t.contains("Episode details"))
                && !e.text_cut
        }));
        rt.click("recovery-close");
        assert!(visible(&rt.state).is_none());
    }

    #[test]
    fn direct_lookup_needs_a_current_press_even_when_disconnected() {
        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("settings", true).unwrap();
        let mut actions = s.transport.capture_actions();
        s.dismiss_notice();
        s.settings.dns_over_https = false;
        s.event(UiEvent::RefusedByDns(failure::songs_refused_by_network()));
        let stale = visible(&s).unwrap().clone();
        let old = s.source();
        s.transport.catalog.set(Source::Unreachable);
        assert!(!same_account(&s, &old));
        s.event(UiEvent::Unreachable);
        s.event(UiEvent::RefusedByDns(failure::songs_refused_by_network()));
        assert!(!stale.dismiss(&mut s));
        let mut rt = crate::browse::tests::still(s, (480., 600.));
        assert!(!rt.state.settings.dns_over_https);
        assert!(actions.is_empty());
        rt.click("recovery-action");
        assert!(rt.state.settings.dns_over_https);
        assert!(matches!(
            actions.try_recv(),
            Ok(Action::Account(AccountAction::Set(Change::DnsOverHttps(
                true
            ))))
        ));
        assert!(rt.find("recovery-action").is_none());
    }

    #[test]
    fn lastfm_waits_for_a_visible_notice_and_only_acknowledges_it_once() {
        let _scope = HeadlessScopeGuard::enter();
        let mut s = crate::probe::start("settings", false).unwrap();
        let mut actions = s.transport.capture_actions();
        s.desktop.hidden = true;
        s.event(UiEvent::LastfmKeyRefused);
        s.event(UiEvent::Account { signed_in: true });
        let mut rt = crate::shell::app(s).headless_runtime((480., 600.), Env::new(false, 1.));
        rt.set_system_reduced_motion(true);
        rt.frame(0.);
        assert!(rt.find("recovery-brainz").is_none());
        while let Ok(action) = actions.try_recv() {
            assert!(!matches!(
                action,
                Action::Account(AccountAction::LastfmRefusalShown)
            ));
        }
        rt.update(|s, _| {
            s.desktop.hidden = false;
            s.confirm_close = true;
        });
        rt.frame(0.02);
        assert!(rt.find("recovery-brainz").is_none());
        rt.update(|s, _| {
            s.confirm_close = false;
            s.dismiss_notice();
        });
        rt.frame(0.02);
        assert!(rt.find("recovery-brainz").is_some());
        let sent = actions.try_recv();
        assert!(
            matches!(sent, Ok(Action::Account(AccountAction::LastfmRefusalShown))),
            "unexpected acknowledgement: {sent:?}"
        );
        rt.click("recovery-brainz");
        assert_eq!(
            rt.state.preferences.search.text,
            rt.state.tr("ListenBrainz token")
        );
        rt.update(|s, _| s.event(UiEvent::LastfmKeyRefused));
        rt.frame(0.02);
        assert!(rt.find("recovery-brainz").is_none());
        // The search asks for the audio output, and nothing else.
        while let Ok(action) = actions.try_recv() {
            assert!(
                matches!(
                    action,
                    Action::Headphones(
                        featherplay_controller::controller::HeadphoneAction::RefreshOutput
                    )
                ),
                "unexpected {action:?}"
            );
        }
    }
}
