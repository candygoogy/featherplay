use std::sync::atomic::Ordering;

use featherplay_controller::controller::{Action, SleepAction, TogetherAction};
use featherplay_core::model::{LikeStatus, RepeatMode};
use featherplay_core::tr;
use featherplay_platform::tray::{TrayChoice, TrayEvent};

use crate::State;

/// Shuffle or Repeat was chosen. Whether that may be changed now.
pub(super) fn order(s: &mut State, action: Action) -> bool {
    let may = crate::controls::why_order(s).is_none();
    if may {
        s.send(action);
    }
    super::sync_order(s);
    // As with Like, the native ticks have gone their own way.
    s.desktop.publish(false);
    may
}

pub(super) fn handle(s: &mut State, event: TrayEvent, revision: u64) -> bool {
    use TrayChoice::*;
    #[cfg(not(target_os = "linux"))]
    let at = s.tray_position();
    let d = &mut s.desktop;
    let Some(c) = &mut d.controls else {
        return false;
    };
    let choice = match event {
        TrayEvent::Hover => {
            #[cfg(not(target_os = "linux"))]
            c.native.hover(d.now.as_ref(), at);
            return false;
        }
        TrayEvent::Menu => {
            #[cfg(not(target_os = "linux"))]
            c.native.refresh_icon();
            c.opened_for = Some(revision);
            crate::mini::close_unpinned(s);
            return true;
        }
        TrayEvent::Shown(shown) => {
            let reveal = !shown && d.hidden;
            crate::search::tray_changed(s);
            if reveal {
                super::show(s);
            }
            return true;
        }
        TrayEvent::Click { x, y } if !s.settings.tray_click_opens_window => {
            crate::mini::clicked(s, (x, y));
            return true;
        }
        TrayEvent::Click { .. } | TrayEvent::DoubleClick => Show,
        TrayEvent::Chose(choice) => choice,
    };
    let opened_for = c.opened_for.take().unwrap_or(revision);
    let action = match choice {
        Show => {
            super::show(s);
            return true;
        }
        Quit => return false, // Consumed by poll before any further requests.
        PlayPause => Action::Toggle,
        Previous => Action::Previous,
        Next => Action::Next,
        Shuffle => {
            let on = !d.menu.shuffle;
            return order(s, Action::SetShuffle(on));
        }
        RepeatOff => return order(s, Action::SetRepeat(RepeatMode::Off)),
        RepeatAll => return order(s, Action::SetRepeat(RepeatMode::All)),
        RepeatOne if d.menu.live.is_some() => return false,
        RepeatOne => return order(s, Action::SetRepeat(RepeatMode::One)),
        LeaveRoom if d.menu.room.is_some() => Action::Together(TogetherAction::Leave),
        LeaveRoom => return false,
        Like | NotForMe => {
            let current = c.dispatch.target.load(Ordering::Relaxed);
            // The native checkbox toggles even when the action is rejected.
            d.publish(false);
            if opened_for != current {
                return false;
            }
            if !s.signed_in {
                super::show(s);
                s.tell(tr!("Sign in to rate songs"));
                return true;
            }
            let Some(track) = s.current().filter(|t| !t.id.0.is_empty()).cloned() else {
                return false;
            };
            if choice == NotForMe {
                crate::undo::skip(s, track);
            } else {
                let rating = if track.like == LikeStatus::Like {
                    LikeStatus::Indifferent
                } else {
                    LikeStatus::Like
                };
                s.rate(&track, rating, s.source());
            }
            return true;
        }
        Sleep15 => Action::Sleep(SleepAction::Minutes(15)),
        Sleep30 => Action::Sleep(SleepAction::Minutes(30)),
        Sleep45 => Action::Sleep(SleepAction::Minutes(45)),
        Sleep60 => Action::Sleep(SleepAction::Minutes(60)),
        SleepSongEnd => Action::Sleep(SleepAction::SongEnd),
        SleepListEnd => Action::Sleep(SleepAction::ListEnd),
        SleepAdd => Action::Sleep(SleepAction::AddQuarter),
        SleepOff => Action::Sleep(SleepAction::Off),
        DesktopLyrics | LockDesktopLyrics => {
            if !super::strip_menu(s).offered {
                return false;
            }
            if choice == DesktopLyrics {
                crate::lyrics::edit_desktop(s, |strip| strip.on = !strip.on);
            } else if s.settings.desktop_lyrics.on {
                crate::lyrics::edit_desktop(s, |strip| strip.locked = !strip.locked);
            } else {
                return false;
            }
            return true;
        }
    };
    s.send(action);
    true
}
