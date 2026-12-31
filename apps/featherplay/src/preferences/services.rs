//! What featherplay sends or offers to other services. Controller notices are
//! the authority on whether one of them is there. A stored setting alone does
//! not mean a connection or a local server is running.
pub(super) mod card;

use featherplay_controller::task;
use featherplay_controller::{
    controller::{
        AccountAction, AccountEvent, Action, Change, LastfmStatus, ListenBrainzStatus,
        LocalApiNotice, LocalApiStatus, UiEvent,
    },
    diagnostics,
    presence::Status,
};
use featherplay_core::{tr, trn};
use featherplay_store::{DiscordOptions, DiscordStatusText, DiscordTime, Paths, Settings};
use rune::{Align, Tx, row};

use super::editor::{self, Field};
use super::form::{Form, Row};
use super::page::needed;
use super::table::Entry;
use super::{Open, State, save};
use crate::ui::parts::{Say, dialog, setting};
use crate::ui::tokens::{height, radius};

#[derive(Default)]
pub(super) struct Services {
    pub(super) discord: Option<Status>,
    pub(super) local: Option<LocalApiNotice>,
    pub(super) lastfm: Option<LastfmStatus>,
    pub(super) custom_keys: bool,
    pub(super) brainz: Option<ListenBrainzStatus>,
    changes_token: bool,
    refused: bool,
    waiting: Option<usize>,
}

#[cfg(feature = "probe")]
pub(super) fn connected(status: &mut Services, on: bool) {
    (status.discord, status.lastfm, status.brainz) = if on {
        (
            Some(Status::Connected),
            Some(LastfmStatus::SignedIn),
            Some(ListenBrainzStatus::SignedIn),
        )
    } else {
        (
            Some(Status::NotConnected),
            Some(LastfmStatus::SignedOut),
            Some(ListenBrainzStatus::SignedOut),
        )
    };
}

pub(super) fn refresh(s: &mut State) {
    if cfg!(feature = "probe") {
        return;
    }
    for action in [
        AccountAction::LastfmStatus,
        AccountAction::DiscordCheck,
        AccountAction::LocalApiCheck,
    ] {
        if !s.send(Action::Account(action)) {
            break;
        }
    }
}

pub(super) fn event(s: &mut State, event: &UiEvent) {
    if cfg!(feature = "probe") {
        return;
    }
    let status = &mut s.preferences.services;
    match event {
        UiEvent::Discord(v) => status.discord = Some(*v),
        UiEvent::LocalApi(notice) => status.local = Some(notice.clone()),
        UiEvent::LastfmKeyRefused => status.refused = true,
        UiEvent::AccountNotice(AccountEvent::LastfmKeys { custom }) => status.custom_keys = *custom,
        UiEvent::AccountNotice(AccountEvent::LastfmRefused { builtin, waiting }) => {
            status.refused = *builtin;
            status.waiting = *waiting;
        }
        UiEvent::AccountNotice(AccountEvent::Lastfm(v, message)) => {
            if *v == LastfmStatus::SignedIn && status.lastfm == Some(LastfmStatus::Finishing) {
                s.settings.lastfm_enabled = true;
            }
            status.lastfm = Some(*v);
            if let Some(message) = message {
                s.notice(message.clone());
            }
        }
        UiEvent::AccountNotice(AccountEvent::ListenBrainz(v, message)) => {
            // A token in the place of another leaves the switch as it is.
            match (status.brainz, *v) {
                (Some(ListenBrainzStatus::SignedIn), ListenBrainzStatus::Checking) => {
                    status.changes_token = true;
                }
                (Some(ListenBrainzStatus::Checking), ListenBrainzStatus::SignedIn) => {
                    if !std::mem::take(&mut status.changes_token) {
                        s.settings.listenbrainz_enabled = true;
                    }
                }
                _ => status.changes_token = false,
            }
            status.brainz = Some(*v);
            if let Some(message) = message {
                s.notice(message.clone());
            }
        }
        _ => {}
    }
}

/// A build without Discord's application ID can never send anything.
pub(crate) fn has_discord(s: &State) -> bool {
    s.preferences.services.discord != Some(Status::Unavailable)
}

fn account(action: fn() -> AccountAction) -> impl Fn(&mut State) + 'static {
    move |s: &mut State| {
        s.send(Action::Account(action()));
    }
}

const PAUSED: &str = /* tr */ "Connected. Paused while Scrobble is off.";

/// Whether plays go to a service. Only that waits for Scrobble, its account does
/// not.
fn service(f: &Form<'_>, e: &Entry, read: fn(&Settings) -> bool, apply: fn(bool) -> Change) -> Row {
    let needs = (!f.s.settings.scrobbling).then(|| needed(f.s, "Scrobble"));
    let f = Form {
        needs: f.needs.or(needs.as_deref()),
        ..*f
    };
    f.switch(e, read(&f.s.settings), move |s: &mut State| {
        if s.settings.scrobbling {
            let change = apply(!read(&s.settings));
            save(s, change);
        }
    })
}

pub(super) fn lastfm(f: &Form<'_>, e: &Entry) -> Row {
    let s = f.s;
    let services = &s.preferences.services;
    // The probe has no controller to ask.
    let status = services
        .lastfm
        .or(cfg!(feature = "probe").then_some(LastfmStatus::SignedOut));
    let cancel = || {
        f.word(
            "pref-lastfm-cancel",
            &f.tr("Cancel"),
            account(|| AccountAction::LastfmCancel),
        )
    };

    let row = match status {
        None => f
            .press("pref-lastfm-status", "Check connection", refresh)
            .text(f.tr("featherplay hasn't heard from Last.fm yet.")),
        Some(LastfmStatus::SignedOut) => f
            .press(
                "pref-lastfm-connect",
                "Connect",
                account(|| AccountAction::LastfmConnect),
            )
            .text(f.tr(
                "Scrobble what you play to your Last.fm profile. Connecting opens Last.fm in your browser.",
            )),
        Some(LastfmStatus::Opening) => Row::new([cancel()])
            .text(f.tr("Opening Last.fm in your browser…")),
        Some(at @ (LastfmStatus::Waiting | LastfmStatus::Finishing)) => {
            // Both stay where they are, or a second press would cancel.
            let connecting = f.tr("Connecting…");
            let busy = (at == LastfmStatus::Finishing).then_some(connecting.as_str());
            let step = Form { needs: busy, ..*f };
            let done = step.pill(
                "pref-lastfm-approved",
                &f.tr("I've approved it"),
                account(|| AccountAction::LastfmApproved),
            );
            let said = busy.map_or_else(
                || f.tr("Approve featherplay on the Last.fm page in your browser, then come back here."),
                str::to_owned,
            );
            Row::new([cancel(), done]).text(said)
        }
        Some(LastfmStatus::SignedIn) => {
            let mut row = service(f, e, |p| p.lastfm_enabled, Change::Scrobble);
            let out = f
                .word("pref-lastfm-disconnect", &f.tr("Disconnect"), |s| {
                    if s.send(Action::Account(AccountAction::LastfmSignOut)) {
                        s.settings.lastfm_enabled = false;
                    }
                })
                .label(f.tr("Disconnect Last.fm"));
            row.controls.insert(0, out);
            row.text(f.tr(if !s.settings.scrobbling {
                PAUSED
            } else if s.settings.lastfm_enabled {
                "Connected. Switch off to pause scrobbles or disconnect to sign out."
            } else {
                "Off keeps the connection."
            }))
        }
    };
    let row = row.turns();
    if let Some(n) = services.waiting {
        row.under([f.wrong(&trn!(
            "Not sending · {n} scrobble waiting. Last.fm takes scrobbles up to 14 days old."
                | "Not sending · {n} scrobbles waiting. Last.fm takes them up to 14 days old." % n
        ))])
    } else if services.refused {
        row.under([f.wrong(&f.tr(if services.custom_keys {
            "Last.fm refused your API key, so your scrobbles are kept here for now. Check it in Last.fm API settings or use ListenBrainz."
        } else {
            "Last.fm refused featherplay's key, so your scrobbles are kept here for now. Add your own key in Last.fm API settings or use ListenBrainz."
        }))])
    } else {
        row
    }
}

pub(super) fn lastfm_keys(f: &Form<'_>, _: &Entry) -> Row {
    let own = f.s.preferences.services.custom_keys;
    let mut row = if own {
        Row::default()
            .text(f.tr("Your own API account is in use. Saving signs you out of Last.fm."))
    } else {
        Row::default()
    };
    if Open::LastfmKeys.shows(f.s) {
        let fields = [
            (
                Field::ApiKey,
                f.tr("API key"),
                f.tr("32 characters (0-9, a-f, A-F)"),
            ),
            (
                Field::ApiSecret,
                f.tr("Shared secret"),
                f.tr("Shown below the key on Last.fm"),
            ),
        ];
        let wrong = [Field::ApiKey, Field::ApiSecret]
            .into_iter()
            .find_map(|field| f.wrong_in(field));
        let fields = fields.map(|(field, name, empty)| {
            let line = f.field(field, &name, String::new(), &empty);
            (name, line)
        });
        return row
            .under([
                f.note(&f.tr(
                    "Create one at last.fm/api/account/create, leaving the callback URL empty. Saving signs you out of Last.fm.",
                )),
                f.note(&f.tr(
                    "Creating a new Last.fm API key needs Last.fm Pro; existing keys keep working.",
                )),
            ])
            .under(wrong)
            .under([f.stack(fields, editor::save_keys, None)]);
    }
    if own {
        let label = f.tr("Remove API key and disconnect Last.fm");
        row.controls.push(
            f.word("pref-keys-remove", &f.tr("Remove"), |s| {
                if s.send(Action::Account(AccountAction::LastfmKeys(None))) {
                    s.settings.lastfm_enabled = false;
                }
            })
            .label(label),
        );
    }
    let label = f.tr(if own {
        "Change"
    } else {
        /* tr */
        "Add your key"
    });
    let open = f.opens(
        "pref-Last.fm API settings",
        &label,
        Open::LastfmKeys,
        Field::ApiKey,
    );
    row.controls.push(open);
    row.safe("pref-Last.fm API settings")
}

fn brainz_status(s: &State) -> Option<ListenBrainzStatus> {
    s.preferences
        .services
        .brainz
        .or(cfg!(feature = "probe").then_some(ListenBrainzStatus::SignedOut))
}

/// A new token can take the place of one that works. That one stays until
/// ListenBrainz has taken the other.
pub(super) fn takes_token(s: &State) -> bool {
    matches!(
        brainz_status(s),
        Some(ListenBrainzStatus::SignedOut | ListenBrainzStatus::SignedIn)
    )
}

pub(super) fn has_token(s: &State) -> bool {
    brainz_status(s) == Some(ListenBrainzStatus::SignedIn)
}

/// The field for a token, under what the row says already.
fn token_field(f: &Form<'_>, row: Row) -> Row {
    let name = f.tr("User token");
    let empty = f.tr("Paste your user token");
    let line = f.field(Field::Token, &name, String::new(), &empty);
    let help = if cfg!(windows) {
        /* tr */
        "Paste the user token from listenbrainz.org/settings. featherplay checks it with ListenBrainz, then keeps it in Windows Credential Manager."
    } else {
        /* tr */
        "Paste the user token from listenbrainz.org/settings. featherplay checks it with ListenBrainz, then keeps it in your keyring."
    };
    row.under([f.note(&f.tr(help))])
        .under(f.wrong_in(Field::Token))
        .under([f.stack([(name, line)], editor::save_token, None)])
}

pub(super) fn brainz(f: &Form<'_>, e: &Entry) -> Row {
    let s = f.s;
    let status = brainz_status(s);
    let ask = /* tr */ "Copy your user token from ListenBrainz settings to send listens to your profile.";
    let row = match status {
        Some(ListenBrainzStatus::SignedIn) => {
            let mut row = service(f, e, |p| p.listenbrainz_enabled, Change::ListenBrainz);
            let out = f
                .word("pref-brainz-disconnect", &f.tr("Disconnect"), |s| {
                    if s.send(Action::Account(AccountAction::ListenbrainzRemove)) {
                        s.settings.listenbrainz_enabled = false;
                        editor::close(s, Open::Token);
                    }
                })
                .label(f.tr("Disconnect ListenBrainz"));
            row.controls.insert(0, out);
            let open = Open::Token.shows(s);
            if !open {
                let change = f.tr("Change token…");
                let change = f.opens("pref-brainz-change", &change, Open::Token, Field::Token);
                row.controls.insert(1, change);
            }
            let row = row.text(f.tr(if !s.settings.scrobbling {
                PAUSED
            } else if s.settings.listenbrainz_enabled {
                "Connected. Switch off to pause listens and keep your token."
            } else {
                "Off keeps the token."
            }));
            if open { token_field(f, row) } else { row }
        }
        Some(ListenBrainzStatus::Checking) => f
            .quiet(&f.tr("Checking…"))
            .text(f.tr("Checking the token with ListenBrainz…")),
        None => f
            .press("pref-brainz-status", "Check connection", refresh)
            .text(f.tr(ask)),
        Some(ListenBrainzStatus::SignedOut) if Open::Token.shows(s) => {
            token_field(f, Row::default().text(f.tr(ask)))
        }
        Some(ListenBrainzStatus::SignedOut) => {
            let add = f.opens(
                "pref-Scrobble to ListenBrainz",
                &f.tr("Add token…"),
                Open::Token,
                Field::Token,
            );
            Row::new([add])
                .text(f.tr(ask))
                .safe("pref-Scrobble to ListenBrainz")
        }
    };
    row.turns()
}

pub(super) fn past(f: &Form<'_>) -> Row {
    let past = crate::stats::past(f.s);
    let mut row = match past.act {
        Some((key, label, act)) => Row::new([f.pill(key, label, act)]),
        None => Row::default(),
    }
    .text(past.line);
    if past.act.is_some_and(|(key, ..)| key == "stats-remove") {
        row = row.under([
            f.note(&f.tr("Take them out removes imported plays. Plays recorded here stay."))
        ]);
    }
    if past.failed {
        row = row.under([f.wrong(&f.tr("The listens couldn't be brought in. Try again later."))]);
    }
    if let Some(share) = past.share {
        row = row.under([setting::progress(f.look, &f.tr("Past listens"), share)]);
    }
    row
}

/// A step that cannot be taken back is asked about in its own row. Cancel lies
/// over the whole of the button that was pressed, so that a second press at the
/// same place takes nothing away.
pub(super) fn asked(
    f: &Form<'_>,
    e: &Entry,
    open: Open,
    ask: &'static str,
    question: &'static str,
    yes: &'static str,
    act: fn(&mut State),
) -> Row {
    let (key, ask) = (format!("pref-{}", e.name), f.tr(ask));
    if !open.shows(f.s) {
        let say = Say::new(&key, &ask).can(f.can());
        let ask = f.acts(setting::act(f.look, say, false), move |s, tx| {
            editor::end(s);
            if open.stands(s) {
                s.preferences.open = Some(open);
                tx.focus_when_shown("pref-no", tx.focus_visible());
                tx.scroll_into_view("pref-no");
            }
        });
        return Row {
            warns: Some(false),
            ..Row::new([ask]).safe(key)
        };
    }
    let yes = dialog::warning(f.s, "pref-yes", &f.tr(yes))
        .h(height::ANSWER)
        .px(14.)
        .radius(radius::control(height::ANSWER))
        .on_press(move |s: &mut State, tx: &mut Tx| {
            let stands = open.shows(s);
            editor::shut(s, tx);
            if stands {
                act(s);
            }
        });
    let no = f.cancel("pref-no", setting::act_width(&ask));
    Row {
        warns: Some(true),
        ..Row::new([yes, no]).text(f.tr(question)).safe("pref-no")
    }
}

fn discord_option(s: &mut State, edit: impl FnOnce(&mut DiscordOptions)) {
    let mut next = s.settings.discord_options.clone();
    edit(&mut next);
    save(s, Change::DiscordOptions(next));
}

pub(super) fn discord(f: &Form<'_>, e: &Entry) -> Row {
    let s = f.s;
    let status = s.preferences.services.discord;
    let on = s.settings.discord;
    let text = match status {
        Some(Status::Unavailable) => {
            return f
                .quiet(&f.tr("Unavailable"))
                .text(f.tr("This build has no Discord app ID."));
        }
        _ if !on => return f.toggle(e, |p| p.discord, Change::Discord),
        Some(Status::Connecting) => "Connecting to Discord…",
        Some(Status::Connected) => "Connected to Discord.",
        Some(Status::NotConnected) if s.settings.discord_options.auto_reconnect => {
            "Not connected. Discord isn't running; featherplay tries again while music plays."
        }
        _ => "Not connected. Discord isn't running, or it closed.",
    };
    let mut row = f.toggle(e, |p| p.discord, Change::Discord).text(f.tr(text));
    if status == Some(Status::NotConnected) {
        let connect = f.pill(
            "pref-discord-connect",
            &f.tr("Connect"),
            account(|| AccountAction::DiscordConnect),
        );
        row.controls.insert(0, connect);
    }
    row.turns()
}

pub(super) fn discord_row(f: &Form<'_>, e: &Entry) -> Row {
    let s = f.s;
    let o = &s.settings.discord_options;
    match e.name {
        "Reconnect automatically" => f.switch(e, o.auto_reconnect, |s| {
            discord_option(s, |o| o.auto_reconnect = !o.auto_reconnect);
        }),
        "Live lyrics" => f
            .switch(e, o.live_lyrics, |s| {
                s.preferences.drafts.drop(Field::LyricFormat);
                s.preferences.drafts.drop(Field::LyricOffset);
                discord_option(s, |o| o.live_lyrics = !o.live_lyrics);
            })
            .part(card::LYRICS),
        "Romanize lyrics" => f
            .switch(e, o.romanize_lyrics, |s| {
                discord_option(s, |o| o.romanize_lyrics = !o.romanize_lyrics);
            })
            .part(card::LYRICS),
        "Lyric format" => f
            .typed(
                e,
                Field::LyricFormat,
                230.,
                DiscordOptions::DEFAULT_LYRIC_FORMAT,
            )
            .part(card::LYRICS),
        "Lyrics offset" => f.typed(e, Field::LyricOffset, 96., "0").part(card::LYRICS),
        "Play song button" => f
            .switch(e, o.play_button, |s| {
                discord_option(s, |o| o.play_button = !o.play_button);
            })
            .part(card::BUTTON),
        "Links" => f
            .switch(e, o.links, |s| {
                discord_option(s, |o| o.links = !o.links);
            })
            .part(card::LINKS),
        "Time" => f
            .pick(
                e,
                o.time,
                [
                    (DiscordTime::Bar, "Progress bar"),
                    (DiscordTime::Elapsed, "Time elapsed only"),
                    (DiscordTime::Off, "No time"),
                ],
                |p, time| {
                    Change::DiscordOptions(DiscordOptions {
                        time,
                        ..p.discord_options.clone()
                    })
                },
            )
            .part(card::TIME),
        "Status text" => f
            .pick(
                e,
                (!(o.live_lyrics && o.lyric_status)).then_some(o.status_text),
                [
                    (Some(DiscordStatusText::App), "Listening to featherplay"),
                    (Some(DiscordStatusText::Artist), "Listening to the artist"),
                    (
                        Some(DiscordStatusText::Title),
                        "Listening to the song title",
                    ),
                ]
                .into_iter()
                .chain(
                    o.live_lyrics
                        .then_some((None, /* tr */ "Listening to the current lyric")),
                ),
                |p, status_text| {
                    Change::DiscordOptions(DiscordOptions {
                        lyric_status: status_text.is_none(),
                        status_text: status_text.unwrap_or(p.discord_options.status_text),
                        ..p.discord_options.clone()
                    })
                },
            )
            .part(card::STATUS),
        "Clear activity" if s.preferences.services.discord != Some(Status::Connected) => f
            .quiet(&f.tr("Unavailable"))
            .text(f.tr("Nothing is on your profile while Discord isn't connected.")),
        "Clear activity" => f
            .press(
                "pref-Clear activity",
                "Clear",
                account(|| AccountAction::DiscordClear),
            )
            .part(card::ACTIVITY),
        "Clear after a pause" => f
            .switch(e, o.clear_on_pause, |s| {
                s.preferences.drafts.drop(Field::Minutes);
                discord_option(s, |o| o.clear_on_pause = !o.clear_on_pause);
            })
            .part(card::ACTIVITY),
        _ => minutes(f, e).part(card::ACTIVITY),
    }
}

fn minutes(f: &Form<'_>, e: &Entry) -> Row {
    let now =
        f.s.settings
            .discord_options
            .clear_after_minutes
            .min(DiscordOptions::MAX_MINUTES);
    let mut typed = f.value(e, Field::Minutes, 64., "");
    let line = typed.remove(0).align(Align::Center);
    let value = row().gap(8.).center_y().child(line).children(typed);
    let steps = f.steps(
        e,
        &now.to_string(),
        value,
        [/* tr */ "Shorter", /* tr */ "Longer"],
        [now > 0, step_minutes(now, true) != now],
        |s: &mut State, by| {
            s.preferences.drafts.drop(Field::Minutes);
            discord_option(s, |o| {
                o.clear_after_minutes = step_minutes(o.clear_after_minutes, by > 0);
            });
        },
    );
    let row = Row::new([steps]).under(f.wrong_in(Field::Minutes));
    f.at_field(row, Field::Minutes)
}

pub(super) fn proxy_login(f: &Form<'_>, e: &Entry) -> Row {
    let remove = f
        .word("pref-proxy-forget", &f.tr("Remove"), |s| {
            let address = Field::Proxy.value(&s.settings);
            if save(
                s,
                Change::ProxyAuth {
                    address,
                    auth: None,
                },
            ) {
                editor::close(s, Open::ProxyLogin);
            }
        })
        .label(f.tr("Clear proxy credentials"));
    // Neither the name nor the password is ever shown.
    let saved = featherplay_proxy::custom().is_some_and(|proxy| proxy.has_auth());
    let label = f.tr(if saved {
        "Change"
    } else {
        /* tr */
        "Add"
    });
    if Open::ProxyLogin.shows(f.s) {
        let fields = [
            (Field::ProxyUser, f.tr("Username")),
            (Field::ProxyPassword, f.tr("Password")),
        ]
        .map(|(field, name)| {
            let line = f.field(field, &name, String::new(), "");
            (name, line)
        });
        let first = f.tr(/* tr */ "Save the address first.");
        let first = editor::waits_for_address(f.s).then_some(first.as_str());
        // Keep Remove out of the way of a second press on Change.
        let space = rune::el().w(setting::act_width(&label)).h(height::ANSWER);
        return Row::new([remove, space])
            .under(first.map(|first| f.wrong(first)))
            .under(f.wrong_in(Field::ProxyUser).filter(|_| first.is_none()))
            .under([f.stack(fields, editor::save_login, first)])
            .safe(Field::ProxyUser.key());
    }
    let key = format!("pref-{}", e.name);
    let open = f.opens(&key, &label, Open::ProxyLogin, Field::ProxyUser);
    let row = Row::new([remove, open]).safe(key);
    if saved {
        row.text(f.tr(/* tr */ "Signs in with the saved credentials."))
    } else {
        row
    }
}

pub(super) fn direct(f: &Form<'_>, e: &Entry) -> Row {
    let row = f.toggle(e, |p| p.dns_over_https, Change::DnsOverHttps);
    if e.bar(f.s).is_none() {
        return row;
    }
    row.text(f.tr("A proxy is set, and it finds YouTube's servers itself, so this has no effect."))
}

pub(super) fn token(f: &Form<'_>) -> Row {
    let local = f.s.preferences.services.local.as_ref();
    // Enough to tell it from another one, and never more.
    let end = local.and_then(|n| n.token.as_ref()).map(|token| {
        let last = &token.as_str()[token.as_str().len() - 4..];
        setting::quiet(f.look, &format!("•••• {last}")).label(tr!("Ends in {}", last))
    });
    let none = f.tr(/* tr */ "There is no token yet.");
    let f = Form {
        needs: f
            .needs
            .or(local.is_none_or(|n| n.token.is_none()).then_some(&none)),
        ..*f
    };
    let copy = f.pill("pref-token-copy", &f.tr("Copy token"), copy_token);
    Row::new(end.into_iter().chain([copy]))
}

pub(super) fn api(f: &Form<'_>, e: &Entry) -> Row {
    let row = f.toggle(e, |p| p.local_api, Change::LocalApi);
    let status = f.s.preferences.services.local.as_ref().map(|n| &n.status);
    match status.filter(|_| f.s.settings.local_api) {
        Some(LocalApiStatus::Running { port }) => row.text(tr!(
            "On at http://127.0.0.1:{}. Only apps on this PC that have the token can use it.",
            port
        )),
        Some(LocalApiStatus::Failed(why)) => row.under([f.wrong(why)]),
        _ => row,
    }
}

pub(super) fn amuse(f: &Form<'_>, e: &Entry) -> Row {
    let row = f.toggle(e, |p| p.amuse, Change::Amuse);
    if !f.s.settings.amuse {
        return row;
    }
    match f.s.preferences.services.local.as_ref().map(|n| &n.amuse) {
        Some(LocalApiStatus::Failed(why)) => row.under([f.wrong(why)]),
        Some(LocalApiStatus::Running { .. }) => row.text(f.tr(
            "On at http://127.0.0.1:9863. It needs no token: any app on this PC can see it, but no website other than Amuse's.",
        )),
        _ => row,
    }
}

pub(super) fn regenerate(s: &mut State) {
    s.send(Action::Account(AccountAction::LocalApiRegenerate));
}

pub(super) fn copy_token(s: &mut State) {
    let local = s.preferences.services.local.as_ref();
    let Some(token) = local.and_then(|n| n.token.clone()) else {
        return;
    };
    copies(
        s,
        move || featherplay_platform::clipboard::copy_secret(token.as_str()).is_ok(),
        /* tr */ "Token copied",
        /* tr */ "Couldn't copy the token.",
    );
}

/// Copies off this thread, and says what came of it.
fn copies(
    s: &State,
    copy: impl FnOnce() -> bool + Send + 'static,
    done: &'static str,
    failed: &'static str,
) {
    let post = s.post();
    task::blocking_detached(&s.transport.runtime, move || {
        let copied = copy();
        post.send(move |s: &mut State| s.copied(copied, done, failed));
    });
}

/// Opens something in another app, off this thread. `failed` is said if it does not.
pub(super) fn opens(s: &State, open: impl FnOnce() -> bool + Send + 'static, failed: &'static str) {
    if cfg!(feature = "probe") {
        return;
    }
    let post = s.post();
    task::blocking_detached(&s.transport.runtime, move || {
        if !open() {
            post.send(move |s: &mut State| s.notice(s.tr(failed)));
        }
    });
}

/// What a shortcut of the desktop's own can run.
const COMMAND: &str = "featherplay --quick-search";

/// No switch on Wayland. Quick search can still be opened by a desktop shortcut.
pub(super) fn wayland(f: &Form<'_>, e: &Entry) -> Row {
    let quick = e.name == "Quick search from anywhere";
    let text = f.tr(if quick {
        "**Wayland** doesn't let apps hear keys pressed in other apps.\n**Add a shortcut** in your desktop's keyboard settings instead, with this command:"
    } else {
        "**Wayland** leaves where windows sit, and what stays on top, to your desktop, so featherplay can't keep a strip above other apps, put it in one place or let clicks through it.\n**In an X11 session** it works."
    });
    let mut info = crate::ui::parts::info::Info::prose(text);
    if quick && !f.reads && f.s.info == Some(e.name) {
        let copy = f.pill("pref-command-copy", &f.tr("Copy"), copy_command);
        info.action = Some(
            row()
                .key("pref-command")
                .w_full()
                .gap(12.)
                .center_y()
                .child(super::about::command_text(f.look, COMMAND))
                .child(copy),
        );
    }
    Row {
        info: Some(Box::new(info)),
        ..Row::default()
    }
    .text(f.tr("Not available on Wayland."))
    .safe(format!("info-{}", e.name))
}

fn copy_command(s: &mut State) {
    copies(
        s,
        // Never the clipboard of whoever runs the tests.
        || cfg!(feature = "probe") || featherplay_platform::clipboard::copy_text(COMMAND).is_ok(),
        /* tr */ "Command copied",
        /* tr */ "Couldn't copy the command. Try again.",
    );
}

pub(super) fn history(f: &Form<'_>, e: &Entry) -> Row {
    if f.s.signed_in {
        return f.toggle(e, |p| p.play_history, Change::PlayHistory);
    }
    f.quiet(&f.tr("Signed out"))
}

pub(super) fn open_logs(s: &mut State) {
    let open = || {
        let dir = diagnostics::log_dir(&Paths::resolve());
        std::fs::create_dir_all(&dir).is_ok() && featherplay_platform::open::path(&dir).is_ok()
    };
    opens(s, open, /* tr */ "Couldn't open the log folder.");
}

fn step_minutes(minutes: u32, longer: bool) -> u32 {
    let presets = [0, 1, 2, 5, 10, 15, 20, 30, 60, 120];
    let next = if longer {
        presets.into_iter().find(|&m| m > minutes)
    } else {
        presets.into_iter().rev().find(|&m| m < minutes)
    };
    next.unwrap_or(minutes.min(DiscordOptions::MAX_MINUTES))
}

#[cfg(all(test, feature = "probe"))]
std::thread_local! {
    static LAST_OPENED_LINK: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

#[cfg(all(test, feature = "probe"))]
pub(crate) fn take_opened_link() -> Option<String> {
    LAST_OPENED_LINK.with(|cell| cell.borrow_mut().take())
}

pub(crate) fn open(s: &mut State, url: &str) {
    #[cfg(all(test, feature = "probe"))]
    LAST_OPENED_LINK.with(|cell| *cell.borrow_mut() = Some(url.to_owned()));
    let url = url.to_owned();
    let open = move || featherplay_platform::open::url(&url).is_ok();
    opens(s, open, /* tr */ "Couldn't open the link.");
}

pub(super) fn copy_diagnostics(s: &mut State) {
    if cfg!(feature = "probe") {
        return;
    }
    let signed_in = s.signed_in;
    let settings = s.settings.clone();
    let copy = move || {
        let text = diagnostics::report(signed_in, &settings).text();
        featherplay_platform::clipboard::copy_text(&text).is_ok()
    };
    copies(
        s,
        copy,
        /* tr */ "Diagnostics copied",
        /* tr */ "Couldn't copy diagnostics.",
    );
}

#[cfg(test)]
#[test]
fn pause_steps_take_typed_values_between_the_presets() {
    for (minutes, shorter, longer) in [(0, 0, 1), (10, 5, 15), (25, 20, 30), (120, 60, 120)] {
        assert_eq!(step_minutes(minutes, false), shorter);
        assert_eq!(step_minutes(minutes, true), longer);
    }
}
