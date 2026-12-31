//! Listen together end to end: two controllers in one room on a stand-in relay on a local
//! port (hyper's HTTP/1.1 upgrade and the socket's own frames, `relay_side`), playing the
//! local stream server's tone (`midstream_refusal`'s). The stand-in keeps the relay's rules a
//! room needs here: the host's states and settings go to the guests, a guest's press to the
//! host, the host's leaving ends the room, and a host whose connection drops is waited for.
//! It can also go down (connections dropped unanswered) and come back with or without the
//! room. Zero requests to Google or to the deployed relay.

use std::convert::Infallible;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use featherplay_controller::catalog::{Catalog, Source};
use featherplay_controller::controller::{
    AccountAction, Action, Change, Controller, Mark, PlayerState, PlayingFrom, QueueAction,
    SleepAction, TogetherAction, TogetherNotice, TogetherPhase, TogetherView, UiEvent, UiLink,
};
use featherplay_core::model::{LikeStatus, RepeatMode, Session, Track, TrackId, VideoType};
use featherplay_integrations::together::socket::relay_side;
use featherplay_integrations::together::{
    ClientMsg, Member, PROTOCOL, PlayState, RelayMsg, RoomSettings, RoomState, Welcome,
};
use featherplay_store::{Paths, Settings, SkipSilence};
use hyper::body::{Body, Incoming};
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;

use crate::midstream_refusal::{FakeResolver, StreamServer, quiet_settings};
use crate::test_home;

const CODE: &str = "ABCD-2345";
/// A room the stand-in has none of, whose lookup it answers slowly.
const SLOW_CODE: &str = "WXYZ-6789";
const HOST_TOKEN: &str = "0123456789abcdef0123456789abcdef";
/// How long the stand-in waits for a host whose connection dropped (the relay's two minutes).
const GRACE_MS: u64 = 120_000;
const TIMEOUT: Duration = Duration::from_secs(15);

/// What a socket's writer sends next.
enum Out {
    Text(String),
    Close,
}

struct Peer {
    member: Member,
    out: mpsc::UnboundedSender<Out>,
}

/// The stand-in's one room.
#[derive(Default)]
struct Room {
    peers: Vec<Peer>,
    /// The host's last state, and when it came: who joins later is told its age.
    state: Option<(PlayState, Instant)>,
    settings: RoomSettings,
    next: u32,
    /// The relay is down: connections are dropped unanswered.
    down: bool,
    /// The room is over (the relay came back without it): joining it finds no room.
    gone: bool,
    /// Connections made to the relay, answered or not.
    connections: u32,
    /// The host's tries to come back are answered 503, as its network can't reach the relay.
    refuse_host: bool,
    /// Those tries.
    host_tries: u32,
}

impl Room {
    fn members(&self) -> Vec<Member> {
        self.peers.iter().map(|p| p.member.clone()).collect()
    }

    /// `msg` to everyone but `except` (a member id).
    fn send(&self, msg: &RelayMsg, except: Option<&str>) {
        let text = serde_json::to_string(msg).expect("a relay message");
        for p in self
            .peers
            .iter()
            .filter(|p| Some(p.member.id.as_str()) != except)
        {
            let _ = p.out.send(Out::Text(text.clone()));
        }
    }
}

type Shared = Arc<Mutex<Room>>;

struct FakeRelay {
    url: String,
    room: Shared,
}

impl FakeRelay {
    async fn start() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind the stand-in relay");
        let url = format!("http://{}", listener.local_addr().expect("its address"));
        let room = Shared::default();
        let shared = room.clone();
        tokio::spawn(async move {
            while let Ok((conn, _)) = listener.accept().await {
                let room = shared.clone();
                {
                    let mut r = room.lock().unwrap();
                    r.connections += 1;
                    if r.down {
                        drop(conn);
                        continue;
                    }
                }
                tokio::spawn(async move {
                    let service = hyper::service::service_fn(move |req: Request<Incoming>| {
                        let room = room.clone();
                        async move {
                            if req.uri().path().contains(SLOW_CODE) {
                                tokio::time::sleep(Duration::from_millis(800)).await;
                            }
                            Ok::<_, Infallible>(answer(req, room))
                        }
                    });
                    let _ = hyper::server::conn::http1::Builder::new()
                        .serve_connection(TokioIo::new(conn), service)
                        .with_upgrades()
                        .await;
                });
            }
        });
        Self { url, room }
    }

    /// The host's connection drops (the relay closes it), as after a network change.
    fn drop_host(&self) {
        let room = self.room.lock().unwrap();
        let host = room.peers.iter().find(|p| p.member.host).expect("a host");
        let _ = host.out.send(Out::Close);
    }

    /// The guest's connection drops, as the host's in `drop_host`.
    fn drop_guest(&self) {
        let room = self.room.lock().unwrap();
        let guest = room.peers.iter().find(|p| !p.member.host).expect("a guest");
        let _ = guest.out.send(Out::Close);
    }

    /// The relay goes down: every connection drops, and new ones are dropped unanswered.
    fn go_down(&self) {
        let mut room = self.room.lock().unwrap();
        room.down = true;
        for p in room.peers.drain(..) {
            let _ = p.out.send(Out::Close);
        }
    }

    /// The relay is back, with the room (`keep`) or without it.
    fn come_back(&self, keep: bool) {
        let mut room = self.room.lock().unwrap();
        room.down = false;
        room.gone = !keep;
        if !keep {
            room.state = None;
        }
    }

    fn connections(&self) -> u32 {
        self.room.lock().unwrap().connections
    }

    fn refuse_host(&self, refuse: bool) {
        self.room.lock().unwrap().refuse_host = refuse;
    }

    fn host_tries(&self) -> u32 {
        self.room.lock().unwrap().host_tries
    }
}

fn json(status: StatusCode, body: String) -> Response<String> {
    let mut reply = Response::new(body);
    *reply.status_mut() = status;
    reply
}

/// A query parameter, as the socket's URL writes simple names.
fn param(query: &str, key: &str) -> Option<String> {
    query
        .split('&')
        .find_map(|kv| kv.strip_prefix(key)?.strip_prefix('='))
        .map(str::to_string)
}

/// The relay's routes: a peek, a new room, or joining (the host's token brings it back). As
/// the relay does, it turns away a request that names a web page.
fn answer(mut req: Request<Incoming>, room: Shared) -> Response<String> {
    if req.headers().contains_key("origin") {
        return json(StatusCode::FORBIDDEN, r#"{"error":"origin"}"#.into());
    }
    let path = req.uri().path().to_string();
    let query = req.uri().query().unwrap_or_default().to_string();
    if path == format!("/v1/rooms/{CODE}/peek") {
        let r = room.lock().unwrap();
        let host = r.peers.iter().find(|p| p.member.host);
        let body = serde_json::json!({
            "code": CODE,
            "host": host.map(|p| p.member.name.clone()),
            "members": r.peers.len(),
            "locked": r.settings.locked,
        });
        return json(StatusCode::OK, body.to_string());
    }
    let gone = room.lock().unwrap().gone;
    let host = match path.as_str() {
        "/v1/rooms/new" => true,
        p if p == format!("/v1/rooms/{CODE}") && !gone => {
            let host = param(&query, "token").as_deref() == Some(HOST_TOKEN);
            let mut r = room.lock().unwrap();
            if host && r.host_tries < u32::MAX {
                r.host_tries += 1;
                if r.refuse_host {
                    return json(StatusCode::SERVICE_UNAVAILABLE, String::new());
                }
            }
            host
        }
        _ => return json(StatusCode::NOT_FOUND, r#"{"error":"no_room"}"#.into()),
    };
    let Some(key) = req
        .headers()
        .get("sec-websocket-key")
        .and_then(|v| v.to_str().ok())
    else {
        return json(StatusCode::BAD_REQUEST, String::new());
    };
    let accept = relay_side::accept(key);
    let name = param(&query, "name").unwrap_or_default();
    let on_upgrade = hyper::upgrade::on(&mut req);
    tokio::spawn(async move {
        if let Ok(upgraded) = on_upgrade.await {
            session(TokioIo::new(upgraded), room, name, host).await;
        }
    });
    let mut reply = json(StatusCode::SWITCHING_PROTOCOLS, String::new());
    let headers = reply.headers_mut();
    headers.insert("upgrade", "websocket".parse().unwrap());
    headers.insert("connection", "Upgrade".parse().unwrap());
    headers.insert("sec-websocket-accept", accept.parse().unwrap());
    reply
}

/// One member's socket: the welcome, then its messages, until it closes or is closed.
async fn session(
    io: impl AsyncRead + AsyncWrite + Send + 'static,
    room: Shared,
    name: String,
    host: bool,
) {
    let (mut rd, mut wr) = tokio::io::split(io);
    let (out, mut outbox) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Some(o) = outbox.recv().await {
            let bytes = match &o {
                Out::Text(t) => relay_side::text(t),
                Out::Close => relay_side::close(),
            };
            if wr.write_all(&bytes).await.is_err() || matches!(o, Out::Close) {
                break;
            }
        }
        let _ = wr.shutdown().await;
    });
    let id = {
        let mut r = room.lock().unwrap();
        r.next += 1;
        let id = format!("m{}", r.next);
        let member = Member {
            id: id.clone(),
            name: if name.is_empty() {
                format!("Guest {}", r.next)
            } else {
                name
            },
            host,
        };
        r.peers.push(Peer {
            member,
            out: out.clone(),
        });
        let welcome = RelayMsg::Welcome(Welcome {
            protocol: PROTOCOL,
            code: CODE.into(),
            you: id.clone(),
            host_token: host.then(|| HOST_TOKEN.into()),
            member_token: (!host).then(|| format!("{id:0>32}")),
            members: r.members(),
            settings: r.settings,
            state: r.state.clone().map(|(play, at)| RoomState {
                play,
                age_ms: at.elapsed().as_millis() as u64,
            }),
            host_grace_ms: None,
        });
        let _ = out.send(Out::Text(serde_json::to_string(&welcome).unwrap()));
        r.send(
            &RelayMsg::Members {
                members: r.members(),
            },
            Some(&id),
        );
        id
    };
    let mut left = false;
    while let Ok(Some(text)) = relay_side::read_text(&mut rd).await {
        if text == "ping" {
            let _ = out.send(Out::Text("pong".into()));
            continue;
        }
        let Ok(msg) = serde_json::from_str::<ClientMsg>(&text) else {
            continue;
        };
        let mut r = room.lock().unwrap();
        match msg {
            ClientMsg::State(play) if host => {
                r.state = Some((play.clone(), Instant::now()));
                r.send(&RelayMsg::State(RoomState { play, age_ms: 0 }), Some(&id));
            }
            ClientMsg::Settings(s) if host => {
                r.settings = s;
                r.send(&RelayMsg::Settings(s), None);
            }
            ClientMsg::Control {
                action,
                position_ms,
            } => {
                let msg = RelayMsg::Control {
                    from: id.clone(),
                    action,
                    position_ms,
                };
                let text = serde_json::to_string(&msg).unwrap();
                if let Some(h) = r.peers.iter().find(|p| p.member.host) {
                    let _ = h.out.send(Out::Text(text));
                }
            }
            ClientMsg::Leave => {
                left = true;
                if host {
                    let ended = RelayMsg::Ended {
                        reason: "host_left".into(),
                    };
                    r.send(&ended, Some(&id));
                    for p in r.peers.drain(..) {
                        let _ = p.out.send(Out::Close);
                    }
                    r.state = None;
                }
            }
            _ => {}
        }
    }
    let mut r = room.lock().unwrap();
    r.peers.retain(|p| p.member.id != id);
    if r.peers.is_empty() {
        return;
    }
    r.send(
        &RelayMsg::Members {
            members: r.members(),
        },
        None,
    );
    if host && !left {
        r.send(
            &RelayMsg::HostAway {
                grace_ms: Some(GRACE_MS),
            },
            None,
        );
    }
}

/// One featherplay: a controller on its own thread, and what it told the window.
struct Side {
    catalog: Catalog,
    actions: mpsc::UnboundedSender<Action>,
    commands: mpsc::UnboundedSender<featherplay_integrations::UiCommand>,
    states: Arc<Mutex<Vec<(Instant, PlayerState)>>>,
    views: Arc<Mutex<Vec<Option<TogetherView>>>>,
    notices: Arc<Mutex<Vec<TogetherNotice>>>,
    silences: Arc<Mutex<Vec<Vec<Mark>>>>,
    settings_applied: Arc<Mutex<Vec<bool>>>,
    thread: Option<std::thread::JoinHandle<()>>,
    _home: crate::TestHome,
}

impl Side {
    async fn start(name: &str, relay: &str, resolver: Arc<FakeResolver>) -> Self {
        Self::start_with(name, relay, resolver, None).await
    }

    /// As `start`, a lost connection tried quickly for `reconnect` rather than the 30 s.
    async fn start_with(
        name: &str,
        relay: &str,
        resolver: Arc<FakeResolver>,
        reconnect: Option<Duration>,
    ) -> Self {
        Self::start_scrobbling(name, relay, resolver, reconnect, None).await
    }

    /// As `start_with`, scrobbling to a stand-in for Last.fm at `lastfm`: songs and music
    /// videos only.
    async fn start_scrobbling(
        name: &str,
        relay: &str,
        resolver: Arc<FakeResolver>,
        reconnect: Option<Duration>,
        lastfm: Option<&str>,
    ) -> Self {
        Self::start_with_queue(name, relay, resolver, reconnect, lastfm, Vec::new()).await
    }

    /// As `start_scrobbling`, started again with `queue` saved.
    async fn start_with_queue(
        name: &str,
        relay: &str,
        resolver: Arc<FakeResolver>,
        reconnect: Option<Duration>,
        lastfm: Option<&str>,
        queue: Vec<Track>,
    ) -> Self {
        let home = test_home(&format!("together-{name}"));
        let paths = Paths {
            config: home.join("config"),
            cache: home.join("cache"),
            state: home.join("cache"),
        };
        if !queue.is_empty() {
            let session = Session {
                tuning: None,
                queue: queue.into(),
                continued: Vec::new(),
                picked: Vec::new(),
                promised: Vec::new(),
                queued: Vec::new(),
                index: 0,
                position_ms: 0,
                radio: false,
                shuffle: false,
                repeat: RepeatMode::Off,
            };
            featherplay_store::save_session(&session, 1, &paths).expect("save the queue");
        }
        let (actions, actions_rx) = mpsc::unbounded_channel();
        let (commands, commands_rx) = mpsc::unbounded_channel();
        let controls = commands.downgrade();
        let states: Arc<Mutex<Vec<(Instant, PlayerState)>>> = Arc::default();
        let views: Arc<Mutex<Vec<Option<TogetherView>>>> = Arc::default();
        let notices: Arc<Mutex<Vec<TogetherNotice>>> = Arc::default();
        let silences: Arc<Mutex<Vec<Vec<Mark>>>> = Arc::default();
        let settings_applied: Arc<Mutex<Vec<bool>>> = Arc::default();
        let (s, v, n, m, a) = (
            states.clone(),
            views.clone(),
            notices.clone(),
            silences.clone(),
            settings_applied.clone(),
        );
        let rt = tokio::runtime::Handle::current();
        // No catalog: a guest looks up the room's songs, which must not reach Google from
        // here.
        let catalog = Catalog::new(rt.clone()).expect("catalog");
        catalog.set(Source::Unreachable);
        let ui = UiLink {
            actions: actions_rx,
            commands: commands_rx,
            controls,
            catalog: catalog.clone(),
            events: Box::new(move |ev| match ev {
                UiEvent::Player(state) => s.lock().unwrap().push((Instant::now(), *state)),
                UiEvent::Together(view) => v.lock().unwrap().push(view.map(|b| *b)),
                UiEvent::TogetherNotice(notice) => n.lock().unwrap().push(notice),
                UiEvent::Silences(marks) => m.lock().unwrap().push(marks),
                UiEvent::SettingsApplied(ok) => a.lock().unwrap().push(ok),
                _ => {}
            }),
        };
        let mut settings = quiet_settings();
        settings.listen_together_relay = relay.into();
        settings.listen_together_name = name.into();
        settings.scrobble_other_media = lastfm.is_none();
        let mut controller = Controller::start_with_test_resolver(paths, ui, settings, resolver)
            .await
            .expect("start controller");
        controller.restore_test_session();
        if let Some(window) = reconnect {
            controller.set_together_reconnect(window);
        }
        if let Some(url) = lastfm {
            controller.set_test_lastfm(url);
        }
        let thread = std::thread::Builder::new()
            .name(format!("test-ctrl-{name}"))
            .spawn(move || rt.block_on(controller.run()))
            .expect("spawn controller thread");
        let side = Self {
            catalog,
            actions,
            commands,
            states,
            views,
            notices,
            silences,
            settings_applied,
            thread: Some(thread),
            _home: home,
        };
        side.send(Action::SetRepeat(RepeatMode::Off));
        side
    }

    fn send(&self, action: Action) {
        self.actions.send(action).expect("the controller runs");
    }

    fn play(&self, tracks: Vec<Track>) {
        self.send(Action::Play {
            tracks,
            start: 0,
            radio: false,
        });
    }

    async fn open_room(&self) {
        self.send(Action::Together(TogetherAction::Start));
        wait_until("the host's room open", || {
            self.view()
                .is_some_and(|v| v.phase == TogetherPhase::Open && v.host)
        })
        .await;
    }

    /// The player as last told, its position where it is now (the window counts it on
    /// between states, as here).
    fn state(&self) -> Option<PlayerState> {
        let (at, mut s) = self.states.lock().unwrap().last().cloned()?;
        if s.audible {
            s.position += at.elapsed();
        }
        Some(s)
    }

    /// The room as the window last heard it (`None`: none, or nothing heard yet).
    fn view(&self) -> Option<TogetherView> {
        self.views.lock().unwrap().last().cloned().flatten()
    }

    /// The seek bar's skip-silence marks as the window last heard them.
    fn marks(&self) -> Vec<Mark> {
        self.silences
            .lock()
            .unwrap()
            .last()
            .cloned()
            .unwrap_or_default()
    }

    fn heard(&self, pick: impl Fn(&TogetherNotice) -> bool) -> Option<TogetherNotice> {
        self.notices
            .lock()
            .unwrap()
            .iter()
            .find(|n| pick(n))
            .cloned()
    }

    fn playing_id(&self) -> Option<String> {
        let s = self.state()?;
        s.current.filter(|_| s.audible).map(|t| t.id.0)
    }

    async fn quit(mut self) {
        let _ = self.actions.send(Action::Quit);
        if let Some(t) = self.thread.take() {
            let _ = tokio::task::spawn_blocking(move || {
                let _ = t.join();
            })
            .await;
        }
    }
}

async fn wait_until(what: &str, mut cond: impl FnMut() -> bool) {
    let deadline = Instant::now() + TIMEOUT;
    while Instant::now() < deadline {
        if cond() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("timed out waiting for: {what}");
}

/// A 10 s song with a video id's shape (the relay's rule).
fn song(n: u32) -> Track {
    Track {
        id: TrackId(format!("songAAAA00{n}")),
        title: format!("Song {n}"),
        artists: Vec::new(),
        album: None,
        duration: Some(Duration::from_secs(10)),
        video_type: VideoType::Song,
        thumbnail: None,
        like: LikeStatus::Indifferent,
        like_known: false,
        episode: None,
        counterpart: None,
        explicit: false,
        library: None,
    }
}

/// The guest plays the host's song within the drift a guest corrects (`DRIFT`).
fn in_step(host: &Side, guest: &Side) -> bool {
    let (Some(h), Some(g)) = (host.state(), guest.state()) else {
        return false;
    };
    let same = h.current.as_ref().map(|t| &t.id) == g.current.as_ref().map(|t| &t.id);
    same && h.audible && g.audible && h.position.abs_diff(g.position) <= Duration::from_millis(1500)
}

/// Start, join with the confirm, the host playing, skipping and seeking with the guest
/// following, the guest's own pause then Catch up, the host's connection dropping (the
/// guest's wait counted from what the relay said) and coming back, and the host leaving
/// with the guest playing on.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_guest_follows_the_host_through_a_room() {
    let (_server, resolver) = tone();
    let relay = FakeRelay::start().await;
    let host = Side::start("Ana", &relay.url, resolver()).await;
    let guest = Side::start("Bo", &relay.url, resolver()).await;

    // Start, then join: a code is only looked up until the confirm's Join.
    host.open_room().await;
    guest.send(Action::Together(TogetherAction::Look(format!(
        "https://featherplay.candygoogy.dev/join/{CODE}"
    ))));
    wait_until("the confirm's question", || {
        guest
            .heard(|n| matches!(n, TogetherNotice::Ask(_)))
            .is_some()
    })
    .await;
    let Some(TogetherNotice::Ask(peek)) = guest.heard(|n| matches!(n, TogetherNotice::Ask(_)))
    else {
        unreachable!()
    };
    assert_eq!((peek.host.as_deref(), peek.members), (Some("Ana"), 1));
    assert!(guest.view().is_none(), "looking a code up never joins");
    guest.send(Action::SetShuffle(true));
    guest.send(Action::SetRepeat(RepeatMode::One));
    guest.send(Action::Together(TogetherAction::Join(peek.code)));
    wait_until("the guest in the room", || {
        guest
            .view()
            .is_some_and(|v| v.phase == TogetherPhase::Open && !v.host && v.members.len() == 2)
    })
    .await;
    wait_until("the host told", || {
        host.heard(|n| *n == TogetherNotice::Joined("Bo".into()))
            .is_some()
    })
    .await;

    // The host plays: the guest plays the same song, the host's next songs queued.
    let mut second = song(2);
    second.thumbnail = Some("https://lh3.googleusercontent.com/album=w120".into());
    host.play(vec![song(1), second.clone(), song(3)]);
    wait_until("the guest playing the host's song", || {
        guest.playing_id().as_deref() == Some("songAAAA001")
    })
    .await;
    let upcoming: Vec<String> = guest
        .state()
        .unwrap()
        .upcoming
        .iter()
        .map(|t| t.id.0.clone())
        .collect();
    assert_eq!(upcoming, ["songAAAA002", "songAAAA003"]);
    assert!(!guest.state().unwrap().shuffle);
    assert_eq!(guest.state().unwrap().repeat, RepeatMode::Off);
    assert_eq!(
        guest.state().unwrap().upcoming[0].thumbnail,
        second.thumbnail
    );

    // A pick in search or Up next can't silently detach the guest from the room.
    guest.play(vec![song(4)]);
    let second = guest.state().unwrap().upcoming.ids()[1];
    guest.send(Action::Queue(QueueAction::SkipTo(second)));
    guest.send(Action::Queue(QueueAction::PlayFrom {
        tracks: vec![song(5)],
        start: 0,
        radio: false,
        from: PlayingFrom::named("Playlist"),
    }));
    // The host-only Next is processed after all three picks on the same channel.
    guest.send(Action::Next);
    wait_until("the guest's Next refused", || {
        times_heard(&guest, &TogetherNotice::HostControls) == 1
    })
    .await;
    assert!(
        guest.view().unwrap().following,
        "lost the host after a local pick"
    );
    assert_eq!(times_heard(&guest, &TogetherNotice::RoomQueue), 3);
    assert_eq!(guest.playing_id().as_deref(), Some("songAAAA001"));
    assert_eq!(guest.state().unwrap().upcoming.len(), 2);

    // The host skips: the guest moves on with it.
    host.send(Action::Next);
    wait_until("the guest on the next song", || {
        guest.playing_id().as_deref() == Some("songAAAA002")
    })
    .await;

    // The host seeks back, once the guest's stream has settled after its load: the guest
    // seeks after it.
    wait_until("the guest settled into the song", || {
        guest
            .state()
            .is_some_and(|s| s.audible && s.position >= Duration::from_millis(3500))
    })
    .await;
    host.send(Action::SeekTo(Duration::from_secs(1)));
    wait_until("the guest back with the host", || {
        guest
            .state()
            .is_some_and(|s| s.position < Duration::from_secs(3))
            && in_step(&host, &guest)
    })
    .await;

    // The guest's own pause pauses only them; Catch up follows the host again.
    guest.send(Action::Toggle);
    wait_until("the guest paused, the room playing on", || {
        guest
            .heard(|n| *n == TogetherNotice::PausedForYou)
            .is_some()
            && guest.state().is_some_and(|s| !s.playing)
            && guest.view().is_some_and(|v| !v.following)
    })
    .await;
    guest.send(Action::radio(&guest.catalog, song(4).id));
    wait_until("radio refused during the guest's own pause", || {
        times_heard(&guest, &TogetherNotice::RoomQueue) == 4
    })
    .await;
    assert!(!guest.view().unwrap().following && !guest.state().unwrap().playing);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(host.state().unwrap().playing, "the host plays on");
    guest.send(Action::Together(TogetherAction::CatchUp));
    wait_until("the guest caught up", || {
        guest.view().is_some_and(|v| v.following && !v.catching_up) && in_step(&host, &guest)
    })
    .await;

    // The host's connection drops: the guest waits as long as the relay said; the host's
    // featherplay comes back with its token.
    relay.drop_host();
    wait_until("the guest waiting for the host", || {
        guest.view().is_some_and(|v| v.host_away)
    })
    .await;
    let due = guest.view().unwrap().host_due.expect("the relay's wait");
    let left = due.saturating_duration_since(Instant::now());
    assert!(
        left > Duration::from_secs(100) && left <= Duration::from_millis(GRACE_MS),
        "{left:?}"
    );
    wait_until("the host back", || {
        guest
            .view()
            .is_some_and(|v| !v.host_away && v.host_due.is_none() && v.members.len() == 2)
            && host.view().is_some_and(|v| v.phase == TogetherPhase::Open)
    })
    .await;

    // The host leaves: the room ends, and the guest's music plays on.
    host.send(Action::Together(TogetherAction::Leave));
    wait_until("the guest told the room ended", || {
        guest
            .heard(|n| matches!(n, TogetherNotice::Ended { reason, host } if reason == "host_left" && host == "Ana"))
            .is_some()
            && guest.views.lock().unwrap().last() == Some(&None)
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let s = guest.state().unwrap();
    assert!(s.playing, "the guest plays on");
    assert!(s.shuffle);
    assert_eq!(s.repeat, RepeatMode::One);
    assert!(s.current.is_some_and(|t| t.id.0.starts_with("songAAAA")));

    host.quit().await;
    guest.quit().await;
}

/// A guest who blocked the host's song's main artist hears it anyway, and the next one by
/// them when the room moves on: the room's songs are the host's pick, as a song one picks
/// still plays. Nothing is reported to the host.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_guest_hears_the_hosts_songs_by_an_artist_they_blocked() {
    let (_server, resolver) = tone();
    let relay = FakeRelay::start().await;
    let (host, guest) = room_of_two(&relay, resolver, Some(QUICK)).await;
    let blocked = featherplay_core::model::ArtistRef {
        id: None,
        name: "Blocked Band".into(),
    };
    guest.send(Action::BlockArtist(blocked.clone(), true));
    guest.send(Action::Account(AccountAction::Set(Change::PlaybackSpeed(
        150,
    ))));
    let by_blocked = |n| {
        let mut t = song(n);
        t.artists = vec![blocked.clone()];
        t
    };
    // One the host blocked itself: its player passes over it, so the guest never hears of it.
    let hosts = featherplay_core::model::ArtistRef {
        id: None,
        name: "The Host's Blocked Band".into(),
    };
    host.send(Action::BlockArtist(hosts.clone(), true));
    let mut passed = song(3);
    passed.artists = vec![hosts];
    host.play(vec![by_blocked(1), passed, by_blocked(2)]);
    wait_until("the guest playing the host's song", || {
        in_step(&host, &guest)
    })
    .await;
    let next = guest.state().unwrap().upcoming.iter().next().cloned();
    assert_eq!(next.map(|t| t.id), Some(song(2).id));
    host.send(Action::Next);
    wait_until("the guest on the host's next song", || {
        in_step(&host, &guest) && guest.playing_id().as_deref() == Some("songAAAA002")
    })
    .await;
    let view = guest.view().unwrap();
    assert_eq!(guest.state().unwrap().speed, 1.0);
    assert_eq!(view.sitting_out, None);
    assert!(
        host.view().unwrap().cant_hear.is_empty(),
        "nothing reported"
    );

    // Once the room is lost the guest's own filters must work again.
    relay.go_down();
    wait_until("the room lost", || {
        phase(&guest) == Some(TogetherPhase::Lost)
    })
    .await;
    guest.play(vec![song(3), by_blocked(4), song(5)]);
    wait_until("own music", || {
        guest.playing_id().as_deref() == Some("songAAAA003")
    })
    .await;
    guest.send(Action::Next);
    wait_until("skipped the blocked artist", || {
        guest.playing_id().as_deref() == Some("songAAAA005")
    })
    .await;
    assert_eq!(guest.state().unwrap().speed, 1.5);
    host.quit().await;
    guest.quit().await;
}

/// A guest's sleep timer pauses them alone, as their own Pause does: the host's next song
/// doesn't start the music again, and Play follows the room again. A song's end is the room
/// going on to another one, which reaches a guest a moment before their own song is over.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_guests_sleep_timer_outlasts_the_hosts_next_song() {
    let (_server, resolver) = tone();
    let relay = FakeRelay::start().await;
    let (host, guest) = room_of_two(&relay, resolver, None).await;
    host.play(vec![song(1), song(2), song(3), song(4)]);
    for (n, timer) in [SleepAction::Minutes(0), SleepAction::SongEnd]
        .into_iter()
        .enumerate()
    {
        wait_until("the guest playing with the host", || in_step(&host, &guest)).await;
        let before = host.playing_id();
        guest.send(Action::Sleep(timer));
        wait_until("the host on its next song", || {
            host.playing_id() != before && host.state().is_some_and(|s| s.audible)
        })
        .await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(!guest.state().unwrap().playing, "{timer:?}: plays again");
        assert!(!guest.view().unwrap().following, "{timer:?}");
        assert_eq!(times_heard(&guest, &TogetherNotice::PausedForYou), n + 1);
        guest.send(Action::Toggle);
    }
    wait_until("the guest back with the host", || in_step(&host, &guest)).await;
    host.quit().await;
    guest.quit().await;
}

fn plays(side: &Side) -> bool {
    side.state().is_some_and(|s| s.playing)
}

/// Asleep in a room that plays on: the guest is told so, once, and a second on is paused still
/// and follows nothing.
async fn stays_asleep(guest: &Side) {
    let told = || times_heard(guest, &TogetherNotice::PausedForYou);
    wait_until("the guest told that the room plays on", || told() > 0).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(!plays(guest), "plays again");
    assert!(!guest.view().unwrap().following);
    assert_eq!(told(), 1);
}

/// A room that isn't playing for the others isn't said to play on.
fn told_nothing(guest: &Side) {
    assert_eq!(times_heard(guest, &TogetherNotice::PausedForYou), 0);
}

/// The sleep timer pauses a guest whose room is lost: the room coming back by itself doesn't
/// start the music again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_guest_asleep_in_a_lost_room_stays_asleep_when_its_back() {
    let (_server, resolver) = tone();
    let relay = FakeRelay::start().await;
    let (host, guest) = room_of_two(&relay, resolver, Some(QUICK)).await;
    host.play((1..=6).map(song).collect());
    wait_until("the guest with the host", || in_step(&host, &guest)).await;
    relay.go_down();
    wait_until("the guest in a lost room", || {
        phase(&guest) == Some(TogetherPhase::Lost)
    })
    .await;
    guest.send(Action::Sleep(SleepAction::Minutes(0)));
    wait_until("the guest asleep", || !plays(&guest)).await;
    told_nothing(&guest);
    relay.come_back(true);
    wait_until("both back in the room", || {
        phase(&host) == Some(TogetherPhase::Open)
            && guest
                .view()
                .is_some_and(|v| v.phase == TogetherPhase::Open && v.members.len() == 2)
    })
    .await;
    stays_asleep(&guest).await;
    guest.send(Action::Toggle);
    wait_until("the guest with the host again", || in_step(&host, &guest)).await;
    host.quit().await;
    guest.quit().await;
}

/// A guest's sleep timer that ends while the host has the room paused: the host's Play doesn't
/// start the guest's music, with no timer left to stop it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_guest_asleep_in_a_paused_room_stays_asleep_at_the_hosts_play() {
    let (_server, resolver) = tone();
    let relay = FakeRelay::start().await;
    let (host, guest) = paused_room_of_two(&relay, resolver).await;
    guest.send(Action::Sleep(SleepAction::Minutes(0)));
    tokio::time::sleep(Duration::from_millis(300)).await;
    told_nothing(&guest);
    host.send(Action::Toggle);
    wait_until("the host playing on", || host.playing_id().is_some()).await;
    stays_asleep(&guest).await;
    host.quit().await;
    guest.quit().await;
}

/// While someone listens along the host plays at 1x and without crossfade, so the guest hears
/// each song whole and in one piece. A guest whose connection drops for a moment changes
/// nothing; the last one gone, or the room closed, the host's own come back, the song going on
/// where it was. The settings keep the host's own all along, a choice made meanwhile too.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_hosts_speed_and_crossfade_rest_while_someone_listens_along() {
    let (_server, resolver) = tone();
    let relay = FakeRelay::start().await;
    // The guest is waited for a third of it: longer than its first try to come back takes.
    let window = Some(Duration::from_secs(9));
    let host = Side::start_with("Gil", &relay.url, resolver(), window).await;
    let guest = Side::start_with("Hana", &relay.url, resolver(), window).await;
    let set = |change| host.send(Action::Account(AccountAction::Set(change)));
    let speed = || host.state().map(|s| s.speed);
    let paced = || host.view().is_some_and(|v| v.room_pace);
    let saved = || {
        let s = featherplay_store::Settings::load(&Paths {
            config: host._home.join("config"),
            cache: host._home.join("cache"),
            state: host._home.join("cache"),
        });
        (s.playback_speed, s.crossfade)
    };
    let join = || guest.send(Action::Together(TogetherAction::Join(CODE.into())));
    set(Change::PlaybackSpeed(150));
    set(Change::Crossfade(2));
    host.open_room().await;
    host.play((1..=6).map(song).collect());
    wait_until("the host alone, at its own speed", || {
        host.playing_id().is_some() && speed() == Some(1.5) && !paced()
    })
    .await;

    join();
    wait_until("the room's pace", || speed() == Some(1.0) && paced()).await;
    host.send(Action::Next);
    let second = song(2).id;
    let on = |s: &PlayerState, id: &TrackId| s.current.as_ref().is_some_and(|t| t.id == *id);
    wait_until("the guest on the second song", || {
        in_step(&host, &guest) && on(&guest.state().unwrap(), &second)
    })
    .await;
    set(Change::PlaybackSpeed(125));
    let views = host.views.lock().unwrap().len();
    relay.drop_guest();
    wait_until("the guest gone", || {
        host.view().is_some_and(|v| v.members.len() == 1)
    })
    .await;
    wait_until("the guest back", || {
        host.view().is_some_and(|v| v.members.len() == 2)
    })
    .await;
    let since = host.views.lock().unwrap()[views..].to_vec();
    assert!(since.iter().flatten().all(|v| v.room_pace), "waited for");
    wait_until("the second song over", || {
        [&host, &guest]
            .iter()
            .all(|side| !on(&side.state().unwrap(), &second))
    })
    .await;
    // Where each left the second song, and how the third came in.
    for side in [&host, &guest] {
        let states = side.states.lock().unwrap();
        let began = states.iter().position(|(_, s)| on(s, &second)).unwrap();
        let end = began
            + states[began..]
                .iter()
                .position(|(_, s)| !on(s, &second))
                .unwrap();
        let ((at, last), (then, next)) = (&states[end - 1], &states[end]);
        let left = last.position + then.duration_since(*at);
        assert!(left > Duration::from_secs(9), "cut at {left:?}");
        assert_eq!(next.crossfade, None);
        assert!(states[began..end].iter().all(|(_, s)| s.speed == 1.0));
    }
    assert_eq!(
        saved(),
        (125, 2),
        "the host's own, a choice made meanwhile too"
    );

    // The last guest goes: the host's own come back. The host is asked where it is all along,
    // so the two places compared are moments apart: sound that stalls on a busy PC in the
    // seconds between isn't a jump.
    guest.send(Action::Together(TogetherAction::Leave));
    wait_until("the host's own speed", || {
        host.send(Action::SetVolume {
            value: 0.5,
            save: true,
            asked: 0,
        });
        speed() == Some(1.25) && !paced()
    })
    .await;
    let from;
    {
        let states = host.states.lock().unwrap();
        let back = states.iter().rposition(|(_, s)| s.speed == 1.0).unwrap();
        let ((at, before), (then, after)) = (&states[back], &states[back + 1]);
        assert_eq!(before.current, after.current);
        let moved = after
            .position
            .abs_diff(before.position + then.duration_since(*at));
        assert!(moved < Duration::from_millis(500), "a jump of {moved:?}");
        from = back;
    }
    // Nor one a little later: every step of the next two seconds, added up.
    let until = Instant::now() + Duration::from_secs(2);
    while Instant::now() < until {
        host.send(Action::SetVolume {
            value: 0.5,
            save: true,
            asked: 0,
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    {
        let states = host.states.lock().unwrap();
        let id = states[from].1.current.clone().unwrap().id;
        let steps: Vec<_> = (states[from..].iter())
            .take_while(|(_, s)| on(s, &id) && s.crossfade.is_none())
            .map(|(at, s)| (*at, s.position, s.speed))
            .collect();
        assert!(steps.len() > 5, "{} steps", steps.len());
        let most = jump(&steps);
        assert!(most < 0.5, "a jump of {most} s in {steps:?}");
    }
    let faded = || host.state().is_some_and(|s| s.crossfade.is_some());
    wait_until("the host's own crossfade", faded).await;

    // The room closes with a guest in it: at once.
    join();
    wait_until("the room's pace again", || speed() == Some(1.0) && paced()).await;
    host.send(Action::Together(TogetherAction::Leave));
    let closed = Instant::now();
    wait_until("the host's own speed at once", || speed() == Some(1.25)).await;
    assert!(closed.elapsed() < Duration::from_secs(1));
    assert_eq!(saved(), (125, 2));
    host.quit().await;
    guest.quit().await;
}

/// While someone listens along the host's Skip silence rests too, along with its marks on
/// the seek line, so guests don't have to seek after the host. Covers joining mid-song,
/// changing the setting or loading a settings file meanwhile, a guest dropping and
/// reconnecting, leaving, and a guest's own Skip silence afterwards.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_hosts_skip_silence_rests_while_someone_listens_along() {
    let (_server, resolver) = silence_ends();
    let relay = FakeRelay::start().await;
    let window = Some(Duration::from_secs(9));
    let host = Side::start_with("Kai", &relay.url, resolver(), window).await;
    let guest = Side::start_with("Lin", &relay.url, resolver(), window).await;
    let paths_of = |side: &Side| Paths {
        config: side._home.join("config"),
        cache: side._home.join("cache"),
        state: side._home.join("cache"),
    };
    let saved_skip = |side: &Side| Settings::load(&paths_of(side)).skip_silence;
    let paced = || host.view().is_some_and(|v| v.room_pace);
    // Position of `id` once audible for at least 250 ms (so an intro skip has already moved it
    // past 2 s, while unskipped playback sits around 250 ms).
    let played_at = |side: &Side, id: &TrackId| {
        side.state()
            .filter(|s| {
                s.audible
                    && s.current.as_ref().is_some_and(|t| t.id == *id)
                    && s.position >= Duration::from_millis(250)
            })
            .map(|s| s.position)
    };

    host.send(Action::Account(AccountAction::Set(Change::SkipSilence(
        SkipSilence::StartAndEnd,
    ))));
    guest.send(Action::Account(AccountAction::Set(Change::SkipSilence(
        SkipSilence::StartAndEnd,
    ))));
    host.open_room().await;

    let s1 = silent_song(1).id;
    let s2 = silent_song(2).id;
    let s3 = silent_song(3).id;
    let s4 = silent_song(4).id;
    let s5 = silent_song(5).id;
    let s6 = silent_song(6).id;
    host.play((1..=6).map(silent_song).collect());
    wait_until("the host alone, skipping silence with marks", || {
        played_at(&host, &s1).is_some() && !host.marks().is_empty() && !paced()
    })
    .await;
    let alone_at = played_at(&host, &s1).unwrap();
    assert!(
        alone_at >= Duration::from_millis(1800),
        "expected intro skip when alone, at {alone_at:?}"
    );

    // The host restarts this same song while paused, so the decoder gets
    // ahead of playback and queues another intro skip before the guest joins.
    host.send(Action::Toggle);
    wait_until("host paused before seeking", || !plays(&host)).await;
    // The sound fades out a moment longer: a seek meanwhile would play into the intro, and skip
    // it, before anyone joined.
    tokio::time::sleep(Duration::from_millis(200)).await;
    host.send(Action::SeekTo(Duration::ZERO));
    wait_until("host paused at the start", || {
        host.state()
            .is_some_and(|s| !s.playing && s.position.is_zero())
    })
    .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    guest.send(Action::Together(TogetherAction::Join(CODE.into())));
    wait_until("the host resting with no marks", || {
        paced() && host.marks().is_empty()
    })
    .await;

    host.send(Action::Toggle);
    wait_until("host playing the same song at room pace", || {
        played_at(&host, &s1).is_some()
    })
    .await;
    assert!(
        played_at(&host, &s1).unwrap() < Duration::from_millis(1200),
        "buffered intro skipped after the guest joined"
    );

    // Next song with the guest: neither side skips the 2 s intro silence, and neither shows marks.
    // The host's place is read as its song starts: the guest may only load it a moment later.
    host.send(Action::Next);
    wait_until("the host on the second song", || {
        played_at(&host, &s2).is_some()
    })
    .await;
    let host_s2 = played_at(&host, &s2).unwrap();
    assert!(
        host_s2 < Duration::from_millis(1200),
        "host skipped intro while listening together: at {host_s2:?}"
    );
    wait_until("the guest in step on the second song", || {
        played_at(&guest, &s2).is_some() && in_step(&host, &guest)
    })
    .await;
    assert!(host.marks().is_empty(), "host marks stayed off");
    assert!(guest.marks().is_empty(), "guest marks stayed off");

    // Changing Skip silence while someone listens along saves it without waking it.
    host.send(Action::Account(AccountAction::Set(Change::SkipSilence(
        SkipSilence::Everywhere,
    ))));
    wait_until("new skip silence saved", || {
        saved_skip(&host) == SkipSilence::Everywhere
    })
    .await;
    assert!(host.marks().is_empty());
    host.send(Action::Next);
    wait_until("host on third song", || played_at(&host, &s3).is_some()).await;
    let host_s3 = played_at(&host, &s3).unwrap();
    assert!(
        host_s3 < Duration::from_millis(1200),
        "setting change woke skip silence in room: at {host_s3:?}"
    );
    assert!(host.marks().is_empty());

    // Loading a settings file meanwhile saves its choice without waking Skip silence either.
    let current = Settings::load(&paths_of(&host));
    let mut desired = current.clone();
    desired.skip_silence = SkipSilence::StartAndEnd;
    let edit = featherplay_store::portable::File::capture(&desired)
        .edit(&current)
        .expect("settings file changes skip_silence");
    let applied_before = host.settings_applied.lock().unwrap().len();
    host.send(Action::Account(AccountAction::ApplySettings(Box::new(
        edit,
    ))));
    wait_until("settings file applied", || {
        host.settings_applied.lock().unwrap().len() > applied_before
    })
    .await;
    assert!(host.settings_applied.lock().unwrap()[applied_before]);
    assert_eq!(saved_skip(&host), SkipSilence::StartAndEnd);
    assert!(host.marks().is_empty());
    host.send(Action::Next);
    wait_until("host on fourth song", || played_at(&host, &s4).is_some()).await;
    let host_s4 = played_at(&host, &s4).unwrap();
    assert!(
        host_s4 < Duration::from_millis(1200),
        "settings file woke skip silence in room: at {host_s4:?}"
    );
    assert!(host.marks().is_empty());

    // A guest whose connection drops and reconnects keeps the host resting the whole time.
    let views_before = host.views.lock().unwrap().len();
    relay.drop_guest();
    wait_until("guest dropped", || {
        host.view().is_some_and(|v| v.members.len() == 1)
    })
    .await;
    wait_until("guest back", || {
        host.view().is_some_and(|v| v.members.len() == 2)
    })
    .await;
    let since = host.views.lock().unwrap()[views_before..].to_vec();
    assert!(since.iter().flatten().all(|v| v.room_pace), "waited for");
    assert!(host.marks().is_empty());

    // Replay the cached first song while the guest is still there (no marks, no skip), pause,
    // then let the guest leave: once alone again, the marks and skipping both return.
    host.play(vec![silent_song(1), silent_song(5)]);
    wait_until("host playing cached first song", || {
        played_at(&host, &s1).is_some()
    })
    .await;
    assert!(played_at(&host, &s1).unwrap() < Duration::from_millis(1200));
    assert!(host.marks().is_empty());
    host.send(Action::Toggle);
    wait_until("host paused", || host.state().is_some_and(|s| !s.playing)).await;

    guest.send(Action::Together(TogetherAction::Leave));
    wait_until("host alone again with marks back", || {
        !paced() && !host.marks().is_empty()
    })
    .await;
    assert_eq!(saved_skip(&host), SkipSilence::StartAndEnd);

    host.play(vec![silent_song(5)]);
    wait_until("host skipping silence again when alone", || {
        played_at(&host, &s5).is_some() && !host.marks().is_empty()
    })
    .await;
    let back_at = played_at(&host, &s5).unwrap();
    assert!(
        back_at >= Duration::from_millis(1800),
        "expected skip silence back after guest left, at {back_at:?}"
    );

    // Guest's own Skip silence works again once they left the room.
    guest.play(vec![silent_song(6)]);
    wait_until("guest skipping silence again alone", || {
        played_at(&guest, &s6).is_some() && !guest.marks().is_empty()
    })
    .await;
    let guest_alone = played_at(&guest, &s6).unwrap();
    assert!(
        guest_alone >= Duration::from_millis(1800),
        "expected guest skip silence back after leaving, at {guest_alone:?}"
    );
    assert_eq!(saved_skip(&guest), SkipSilence::StartAndEnd);

    host.quit().await;
    guest.quit().await;
}

/// A 6 s song matching `silence-ends.m4a`.
fn silent_song(n: u32) -> Track {
    Track {
        duration: Some(Duration::from_secs(6)),
        ..song(n)
    }
}

/// `silence-ends.m4a` (2 s silence, 2 s tone, 2 s silence) over the local range server.
fn silence_ends() -> (StreamServer, impl Fn() -> Arc<FakeResolver>) {
    let data = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../audio/tests/fixtures/silence-ends.m4a"),
    )
    .expect("the silence-ends fixture");
    let len = data.len() as u64;
    let server = StreamServer::start(data, true, None);
    let base = server.base.clone();
    (server, move || {
        Arc::new(FakeResolver::new(base.clone(), len).saying(Duration::from_secs(6)))
    })
}

/// How far a song's position went ahead of the clock at its speed, or back, in seconds, over
/// `steps` (when, where, how fast) in all. Sound that stalls on a busy PC only falls behind,
/// which isn't a jump.
fn jump(steps: &[(Instant, Duration, f32)]) -> f64 {
    let (mut most, mut ahead, mut lowest) = (0f64, 0f64, 0f64);
    for pair in steps.windows(2) {
        let ((t0, p0, speed), (t1, p1, _)) = (pair[0], pair[1]);
        let moved = p1.as_secs_f64() - p0.as_secs_f64();
        ahead += moved - t1.duration_since(t0).as_secs_f64() * f64::from(speed);
        lowest = lowest.min(ahead);
        most = most.max(ahead - lowest).max(-moved);
    }
    most
}

#[test]
fn a_jump_is_told_from_a_stall_wherever_it_comes() {
    let t0 = Instant::now();
    let ms = Duration::from_millis;
    let at = |places: &[u64]| {
        let steps = places.iter().enumerate();
        jump(
            &steps
                .map(|(n, &p)| (t0 + ms(100 * n as u64), ms(p), 1.0))
                .collect::<Vec<_>>(),
        )
    };
    assert!(at(&[0, 100, 200, 300]) < 0.01);
    assert!(at(&[0, 100, 100, 100, 200]) < 0.01, "a stall");
    assert!(at(&[0, 100, 200, 1200, 1300]) > 0.8, "a later tick's");
    assert!(at(&[0, 300, 600, 900, 1200]) > 0.7, "in small steps");
    assert!(at(&[900, 1000, 100, 200]) > 0.8, "back");
}

/// What a stand-in for Last.fm was sent: each request's body.
/// What a stand-in for Last.fm was sent: each request's body.
type Calls = Arc<Mutex<Vec<String>>>;

async fn fake_lastfm() -> (String, Calls) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind the stand-in Last.fm");
    let url = format!(
        "http://{}/2.0/",
        listener.local_addr().expect("its address")
    );
    let calls = Calls::default();
    let kept = calls.clone();
    tokio::spawn(async move {
        while let Ok((conn, _)) = listener.accept().await {
            let calls = kept.clone();
            let service = hyper::service::service_fn(move |req: Request<Incoming>| {
                let calls = calls.clone();
                async move {
                    let mut frames = req.into_body();
                    let mut body = Vec::new();
                    while let Some(frame) =
                        std::future::poll_fn(|cx| Pin::new(&mut frames).poll_frame(cx)).await
                    {
                        if let Ok(data) = frame.expect("a body").into_data() {
                            body.extend_from_slice(&data);
                        }
                    }
                    let mut calls = calls.lock().unwrap();
                    calls.push(String::from_utf8_lossy(&body).into_owned());
                    Ok::<_, Infallible>(json(StatusCode::OK, "{}".into()))
                }
            });
            tokio::spawn(
                hyper::server::conn::http1::Builder::new()
                    .serve_connection(TokioIo::new(conn), service),
            );
        }
    });
    (url, calls)
}

/// A host can send any words with any video id. What the guest's app says in the guest's name
/// (Last.fm, the statistics) is the catalogue's title, artists and kind: a video that isn't
/// music isn't scrobbled for who left that off, and a song the catalogue doesn't know not at
/// all.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_guest_says_only_what_the_catalogue_says() {
    let (_server, resolver) = tone();
    let relay = FakeRelay::start().await;
    let (url, calls) = fake_lastfm().await;
    // Long enough for a scrobble, after 15.5 s heard.
    let long = || {
        let resolver = Arc::into_inner(resolver()).expect("its only owner");
        Arc::new(resolver.saying(Duration::from_secs(31)))
    };
    let host = Side::start("Gu", &relay.url, long()).await;
    let guest = Side::start_scrobbling("Ha", &relay.url, long(), None, Some(&url)).await;
    let fixtures = featherplay_controller::fixtures::Fixtures::load().expect("fixtures");
    guest.catalog.set(Source::Fixtures(Arc::new(fixtures)));
    host.open_room().await;
    guest.send(Action::Together(TogetherAction::Join(CODE.into())));
    // One the catalogue doesn't know, a video that isn't music, a song, and one more to end it.
    let made_up = ["songAAAA009", "3oOPoYHuhXU", "Jb6gcoR266U", "songAAAA008"].map(|id| Track {
        id: TrackId(id.into()),
        title: "Made up".into(),
        artists: vec![featherplay_core::model::ArtistRef {
            id: None,
            name: "Nobody".into(),
        }],
        ..song(1)
    });
    host.play(made_up.to_vec());
    for (i, t) in made_up.iter().take(3).enumerate() {
        wait_until("the guest playing the host's song", || {
            in_step(&host, &guest) && guest.playing_id().as_deref() == Some(&t.id.0)
        })
        .await;
        // The tone lasts 10 s: back to its start, for long enough to scrobble.
        for _ in 0..if i == 2 { 2 } else { 0 } {
            tokio::time::sleep(Duration::from_secs(6)).await;
            host.send(Action::SeekTo(Duration::ZERO));
        }
        tokio::time::sleep(Duration::from_secs(6)).await;
        host.send(Action::Next);
    }
    let mut lines = String::new();
    wait_until("the guest's statistics", || {
        lines = statistics(&guest._home);
        lines.lines().count() >= 2
    })
    .await;
    let calls = calls.lock().unwrap().clone();
    let of = |method: &str| {
        let calls = calls.iter().filter(|c| c.contains(method));
        calls.cloned().collect::<Vec<_>>()
    };
    let said = format!("{calls:?} {lines}");
    assert!(!said.contains("Made") && !said.contains("Nobody"), "{said}");
    for method in ["track.updateNowPlaying", "track.scrobble"] {
        let sent = of(method);
        assert_eq!(sent.len(), 1, "{method}: {calls:?}");
        assert!(sent[0].contains("Daft"), "{method}: {calls:?}");
    }
    let kinds = lines
        .lines()
        .filter(|l| l.contains("Around the World"))
        .count();
    assert_eq!((lines.lines().count(), kinds), (2, 1), "{lines}");
    host.quit().await;
    guest.quit().await;
}

/// The songs that were left. The one playing has a file of its own until its line is written.
fn statistics(home: &crate::TestHome) -> String {
    std::fs::read_dir(home.join("config").join("stats"))
        .into_iter()
        .flatten()
        .filter_map(|f| f.ok().map(|f| f.path()))
        .filter(|f| f.extension().is_some_and(|e| e == "jsonl"))
        .filter_map(|f| std::fs::read_to_string(f).ok())
        .collect()
}

/// A room's song the catalogue has ("Around the World"), in a host's words.
fn made_up() -> Track {
    Track {
        id: TrackId("Jb6gcoR266U".into()),
        title: "Made up".into(),
        video_type: VideoType::Room,
        ..song(1)
    }
}

/// A catalogue that can't be reached as a room's song begins hasn't said it doesn't know the
/// song: it's asked again, and the song is scrobbled and counted once it answers. So it is in
/// a room, and after a restart with the room's song in the saved queue.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_rooms_song_waits_for_a_catalogue_that_cant_be_reached_yet() {
    let (_server, resolver) = tone();
    let relay = FakeRelay::start().await;
    let long = || {
        let resolver = Arc::into_inner(resolver()).expect("its only owner");
        Arc::new(resolver.saying(Duration::from_secs(31)))
    };
    let (url, in_room) = fake_lastfm().await;
    let host = Side::start("Io", &relay.url, long()).await;
    let guest = Side::start_scrobbling("Jo", &relay.url, long(), None, Some(&url)).await;
    let (url, restarted) = fake_lastfm().await;
    let queue = vec![made_up(), song(8)];
    let alone = Side::start_with_queue("Ko", &relay.url, long(), None, Some(&url), queue).await;
    host.open_room().await;
    guest.send(Action::Together(TogetherAction::Join(CODE.into())));
    host.play(vec![made_up(), song(8)]);
    alone.send(Action::Toggle);
    let id = made_up().id;
    wait_until("both playing the room's song", || {
        [&guest, &alone]
            .iter()
            .all(|side| side.playing_id().as_deref() == Some(&id.0))
    })
    .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let fixtures = Arc::new(featherplay_controller::fixtures::Fixtures::load().expect("fixtures"));
    for side in [&guest, &alone] {
        side.catalog.set(Source::Fixtures(fixtures.clone()));
    }
    // The tone lasts 10 s: back to its start, for long enough to scrobble.
    for _ in 0..2 {
        tokio::time::sleep(Duration::from_secs(6)).await;
        host.send(Action::SeekTo(Duration::ZERO));
        alone.send(Action::SeekTo(Duration::ZERO));
    }
    tokio::time::sleep(Duration::from_secs(6)).await;
    host.send(Action::Next);
    alone.send(Action::Next);
    for (side, calls) in [(&guest, &in_room), (&alone, &restarted)] {
        let deadline = Instant::now() + Duration::from_secs(5);
        while statistics(&side._home).is_empty() && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let lines = statistics(&side._home);
        let calls = calls.lock().unwrap().clone();
        let scrobbles = calls.iter().filter(|c| c.contains("track.scrobble"));
        assert_eq!(scrobbles.count(), 1, "{calls:?}");
        assert_eq!(lines.lines().count(), 1, "{lines}");
        assert!(lines.contains("Around the World"), "{lines}");
        assert!(
            !format!("{calls:?}{lines}").contains("Made"),
            "{calls:?} {lines}"
        );
    }
    for side in [host, guest, alone] {
        side.quit().await;
    }
}

/// What waits for the catalogue as the app quits is said if the answer comes soon.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_rooms_song_playing_at_quit_is_still_asked_about() {
    let (_server, resolver) = tone();
    let queue = vec![made_up()];
    let mut side =
        Side::start_with_queue("Lo", "http://127.0.0.1:1", resolver(), None, None, queue).await;
    side.send(Action::Toggle);
    wait_until("the song playing", || side.playing_id().is_some()).await;
    tokio::time::sleep(Duration::from_secs(6)).await;
    let fixtures = featherplay_controller::fixtures::Fixtures::load().expect("fixtures");
    side.catalog.set(Source::Fixtures(Arc::new(fixtures)));
    side.send(Action::Quit);
    let thread = side.thread.take().unwrap();
    let _ = tokio::task::spawn_blocking(move || thread.join()).await;
    let lines = statistics(&side._home);
    assert_eq!(lines.lines().count(), 1, "{lines}");
    assert!(lines.contains("Around the World"), "{lines}");
}

/// A host and a guest in one room, optionally trying a lost connection quickly on both sides.
async fn room_of_two(
    relay: &FakeRelay,
    resolver: impl Fn() -> Arc<FakeResolver>,
    reconnect: Option<Duration>,
) -> (Side, Side) {
    let host = Side::start_with("Ed", &relay.url, resolver(), reconnect).await;
    let guest = Side::start_with("Fa", &relay.url, resolver(), reconnect).await;
    host.open_room().await;
    guest.send(Action::Together(TogetherAction::Join(CODE.into())));
    wait_until("the guest in the room", || {
        guest
            .view()
            .is_some_and(|v| v.phase == TogetherPhase::Open && v.members.len() == 2)
    })
    .await;
    (host, guest)
}

/// Keep the server alive for the test and give each controller its own resolver.
pub(crate) fn tone() -> (StreamServer, impl Fn() -> Arc<FakeResolver>) {
    let data = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../audio/tests/fixtures/tone-10s-frag.m4a"),
    )
    .expect("the tone fixture");
    let len = data.len() as u64;
    let server = StreamServer::start(data, true, None);
    let base = server.base.clone();
    (server, move || {
        Arc::new(FakeResolver::new(base.clone(), len))
    })
}

/// The host pauses right after a seek, within the gap between its sends: no tick runs while
/// paused, and the pause still reaches the room when the gap ends.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_hosts_pause_right_after_a_seek_reaches_the_room() {
    let (_server, resolver) = tone();
    let relay = FakeRelay::start().await;
    let (host, guest) = room_of_two(&relay, resolver, None).await;
    host.play(vec![song(1)]);
    wait_until("the guest playing with the host", || in_step(&host, &guest)).await;
    host.send(Action::SeekTo(Duration::from_secs(1)));
    host.send(Action::Toggle);
    let deadline = Instant::now() + Duration::from_secs(4);
    while guest.state().is_some_and(|s| s.playing) && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        !guest.state().unwrap().playing,
        "the guest paused with the host"
    );
    host.quit().await;
    guest.quit().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn late_host_covers_reach_the_guests_queue_and_discord_card() {
    let (_server, resolver) = tone();
    let relay = FakeRelay::start().await;
    let (host, guest) = room_of_two(&relay, resolver, None).await;
    let image = || {
        let state = guest.state()?;
        let np = featherplay_controller::controller::now_playing(
            state.current.as_ref()?,
            state.playing,
            state.position,
        );
        featherplay_integrations::discord::card(
            &np,
            std::time::SystemTime::now(),
            &Default::default(),
        )
        .image
    };
    host.play(vec![song(1), song(2)]);
    wait_until("the guest playing with the host", || in_step(&host, &guest)).await;
    assert_eq!(
        image().as_deref(),
        Some("https://i.ytimg.com/vi/songAAAA001/hqdefault.jpg")
    );

    // Both IDs stay put. The guest needs an update even without a new song or queue order.
    let mut first = song(1);
    first.thumbnail = Some("https://lh3.googleusercontent.com/first=w120".into());
    let mut second = song(2);
    second.thumbnail = Some("https://lh3.googleusercontent.com/second=w120".into());
    host.play(vec![first.clone(), second.clone()]);
    wait_until("the guest's current and upcoming covers", || {
        guest.state().is_some_and(|s| {
            s.current.is_some_and(|t| t.thumbnail == first.thumbnail)
                && s.upcoming
                    .first()
                    .is_some_and(|t| t.thumbnail == second.thumbnail)
        })
    })
    .await;
    assert_eq!(
        image().as_deref(),
        Some("https://lh3.googleusercontent.com/first=w544-h544-l90-rj")
    );
    host.send(Action::Next);
    wait_until("the guest playing the second song", || {
        guest.playing_id() == Some(second.id.0.clone())
    })
    .await;
    assert_eq!(
        image().as_deref(),
        Some("https://lh3.googleusercontent.com/second=w544-h544-l90-rj")
    );
    host.quit().await;
    guest.quit().await;
}

/// The host edits Up next twice while paused: the guest's second requeue waits for the load
/// gap, and runs when it ends though no tick runs while paused.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_paused_guest_takes_the_hosts_last_up_next_after_the_load_gap() {
    let (_server, resolver) = tone();
    let relay = FakeRelay::start().await;
    let (host, guest) = room_of_two(&relay, resolver, None).await;
    host.play(vec![song(1)]);
    wait_until("the guest playing with the host", || in_step(&host, &guest)).await;
    host.send(Action::Toggle);
    wait_until("the guest paused with the host", || {
        guest.state().is_some_and(|s| !s.playing)
    })
    .await;
    host.send(Action::AddToQueue(song(2)));
    tokio::time::sleep(Duration::from_millis(400)).await;
    host.send(Action::AddToQueue(song(3)));
    wait_until("the guest's Up next as the host's", || {
        guest.state().is_some_and(|s| {
            s.upcoming
                .iter()
                .map(|t| t.id.0.as_str())
                .collect::<Vec<_>>()
                == ["songAAAA002", "songAAAA003"]
        })
    })
    .await;
    let shown = guest.state().unwrap();
    assert!(!shown.playing, "still paused with the host");
    // The guest added none of them.
    assert_eq!(shown.queue.added, []);
    host.quit().await;
    guest.quit().await;
}

/// The host clearing Up next clears the guest's; a guest who paused for themselves and
/// presses Play while the room is paused plays on their own, without being paused again; and
/// a seek in a paused room doesn't leave "Catching up" on.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_paused_room_leaves_no_state_behind() {
    let (_server, resolver) = tone();
    let relay = FakeRelay::start().await;
    let (host, guest) = room_of_two(&relay, resolver, None).await;
    host.play(vec![song(1), song(2)]);
    wait_until("the guest playing with the host", || {
        in_step(&host, &guest) && guest.state().is_some_and(|s| s.upcoming.len() == 1)
    })
    .await;

    host.send(Action::Queue(QueueAction::Clear));
    wait_until("the guest's Up next cleared with the host's", || {
        guest.state().is_some_and(|s| s.upcoming.is_empty())
    })
    .await;

    guest.send(Action::Toggle);
    wait_until("the guest paused for themselves", || {
        guest
            .view()
            .is_some_and(|v| !v.following && guest.state().is_some_and(|s| !s.playing))
    })
    .await;
    host.send(Action::Toggle);
    wait_until("the host paused", || {
        host.state().is_some_and(|s| !s.playing)
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    guest.send(Action::Toggle);
    wait_until("the guest playing on their own", || {
        guest.state().is_some_and(|s| s.playing)
    })
    .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(guest.state().unwrap().playing, "not paused again");
    assert!(!guest.view().unwrap().following);

    guest.send(Action::Together(TogetherAction::CatchUp));
    wait_until("the guest paused with the room", || {
        guest.state().is_some_and(|s| !s.playing)
    })
    .await;
    host.send(Action::SeekTo(Duration::from_secs(6)));
    wait_until("the guest at the host's paused position", || {
        guest
            .state()
            .is_some_and(|s| s.position.abs_diff(Duration::from_secs(6)) < Duration::from_secs(1))
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!guest.view().unwrap().catching_up, "nothing to catch up to");
    host.quit().await;
    guest.quit().await;
}

/// A host and a guest in one room on `relay`, the host's song paused before the guest joins
/// (the guest's first load is a paused one), as in a room started on a paused song.
async fn paused_room_of_two(
    relay: &FakeRelay,
    resolver: impl Fn() -> Arc<FakeResolver>,
) -> (Side, Side) {
    let host = Side::start("Ed", &relay.url, resolver()).await;
    let guest = Side::start("Fa", &relay.url, resolver()).await;
    host.open_room().await;
    host.play(vec![song(1)]);
    wait_until("the host playing", || {
        host.state().is_some_and(|s| s.audible)
    })
    .await;
    host.send(Action::Toggle);
    wait_until("the host paused", || {
        host.state().is_some_and(|s| !s.playing)
    })
    .await;
    guest.send(Action::Together(TogetherAction::Join(CODE.into())));
    wait_until("the guest on the room's paused song", || {
        guest
            .view()
            .is_some_and(|v| v.phase == TogetherPhase::Open && v.members.len() == 2)
            && guest
                .state()
                .is_some_and(|s| !s.playing && s.current.is_some_and(|t| t.id.0 == "songAAAA001"))
    })
    .await;
    (host, guest)
}

/// A guest who joins a paused room and presses Play, in a room only the host controls, is
/// told so and stays with the room: the host's next song reaches them. (On 2026-12-18 the
/// press played the room's song on its own and followed nothing after: the guest never
/// heard the host's next songs.)
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_guests_play_in_a_paused_room_keeps_them_with_the_host() {
    let (_server, resolver) = tone();
    let relay = FakeRelay::start().await;
    let (host, guest) = paused_room_of_two(&relay, resolver).await;
    // Coming into the paused room, the guest is told the host paused it.
    wait_until("the guest told the host paused", || {
        guest
            .heard(|n| *n == TogetherNotice::HostPaused("Ed".into()))
            .is_some()
    })
    .await;

    guest.send(Action::Toggle);
    wait_until("the guest told only the host plays", || {
        guest
            .heard(|n| *n == TogetherNotice::HostControls)
            .is_some()
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!guest.state().unwrap().playing, "paused with the room");
    assert!(guest.view().unwrap().following, "still following the host");

    guest
        .commands
        .send(featherplay_integrations::UiCommand::Play)
        .unwrap();
    wait_until("media Play respects the paused room", || {
        times_heard(&guest, &TogetherNotice::HostControls) == 2
    })
    .await;
    assert!(!guest.state().unwrap().playing);

    host.play(vec![song(2), song(3)]);
    wait_until("the guest playing the host's next song with it", || {
        guest.playing_id().as_deref() == Some("songAAAA002") && in_step(&host, &guest)
    })
    .await;
    host.quit().await;
    guest.quit().await;
}

/// In a room where everyone controls, a guest's Play in the paused room plays it for
/// everyone: the host's featherplay plays, and the guest follows. Their Next presses in a
/// row move the room one song: the host paces them as a guest paces its loads.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_guests_play_in_a_paused_room_everyone_controls_plays_the_room() {
    let (_server, resolver) = tone();
    let relay = FakeRelay::start().await;
    let (host, guest) = paused_room_of_two(&relay, resolver).await;
    host.send(Action::Together(TogetherAction::Settings(RoomSettings {
        control: featherplay_integrations::together::Control::Everyone,
        skip_unplayable: false,
        locked: false,
    })));
    wait_until("the guest told everyone controls", || {
        guest.view().is_some_and(|v| {
            v.settings.control == featherplay_integrations::together::Control::Everyone
        })
    })
    .await;

    guest.send(Action::Queue(QueueAction::Clear));
    guest.send(Action::PlayNext(song(7)));
    wait_until("shared transport does not grant queue edits", || {
        times_heard(&guest, &TogetherNotice::RoomQueue) == 2
    })
    .await;
    assert!(guest.state().unwrap().upcoming.is_empty());
    guest.send(Action::Toggle);
    wait_until(
        "the host playing at the guest's press, the guest with it",
        || host.state().is_some_and(|s| s.playing) && in_step(&host, &guest),
    )
    .await;
    assert!(guest.view().unwrap().following);

    host.play(vec![song(2), song(3), song(4), song(5)]);
    wait_until("the guest on the host's new song", || {
        guest.playing_id().as_deref() == Some("songAAAA002")
    })
    .await;
    for _ in 0..3 {
        guest.send(Action::Next);
    }
    wait_until("the host's next song", || {
        host.playing_id().as_deref() == Some("songAAAA003")
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(host.playing_id().as_deref(), Some("songAAAA003"));
    host.quit().await;
    guest.quit().await;
}

/// A lookup asked before another, and answered after it, is dropped: the latest one's answer
/// stands.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_earlier_lookups_late_answer_is_dropped() {
    let (_server, resolver) = tone();
    let relay = FakeRelay::start().await;
    let host = Side::start("Gi", &relay.url, resolver()).await;
    let guest = Side::start("Ha", &relay.url, resolver()).await;
    host.open_room().await;
    guest.send(Action::Together(TogetherAction::Look(SLOW_CODE.into())));
    guest.send(Action::Together(TogetherAction::Look(CODE.into())));
    wait_until("the latest lookup's answer", || {
        guest
            .heard(|n| matches!(n, TogetherNotice::Ask(_)))
            .is_some()
    })
    .await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(
        guest.heard(|n| *n == TogetherNotice::NoRoom),
        None,
        "the earlier lookup's answer came through"
    );
    host.quit().await;
    guest.quit().await;
}

/// The listener cancels the invitation and opens their own room while the
/// relay is still looking up the first code.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn starting_a_room_retires_an_unanswered_lookup() {
    let late = tokio::time::timeout(Duration::from_secs(5), async {
        let (_server, resolver) = tone();
        let relay = FakeRelay::start().await;
        let host = Side::start("Jo", &relay.url, resolver()).await;
        host.send(Action::Together(TogetherAction::Look(SLOW_CODE.into())));
        host.open_room().await;
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let late = host.heard(|n| *n == TogetherNotice::NoRoom);
        host.quit().await;
        late
    })
    .await
    .expect("waiting for the host and the delayed invitation answer");
    assert_eq!(late, None, "the cancelled invitation reported an error");
}

/// The relay reconnects the current room by itself while a lookup is pending.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_automatic_reconnect_keeps_an_unanswered_lookup() {
    tokio::time::timeout(Duration::from_secs(5), async {
        let (_server, resolver) = tone();
        let relay = FakeRelay::start().await;
        let host = Side::start("Jo", &relay.url, resolver()).await;
        host.open_room().await;
        let before = relay.connections();
        host.send(Action::Together(TogetherAction::Look(SLOW_CODE.into())));
        wait_until("the pending lookup", || relay.connections() > before).await;
        relay.drop_host();
        wait_until("the automatic reconnect", || {
            relay.connections() > before + 1
        })
        .await;
        wait_until("the lookup answer", || {
            host.heard(|n| *n == TogetherNotice::NoRoom).is_some()
        })
        .await;
        host.quit().await;
    })
    .await
    .expect("waiting for an invitation answer across a reconnect");
}

/// How long the rooms below try a lost connection quickly: a lost room within seconds.
const QUICK: Duration = Duration::from_secs(2);

fn phase(side: &Side) -> Option<TogetherPhase> {
    side.view().map(|v| v.phase)
}

fn times_heard(side: &Side, notice: &TogetherNotice) -> usize {
    side.notices
        .lock()
        .unwrap()
        .iter()
        .filter(|n| *n == notice)
        .count()
}

/// The relay goes down: both featherplays say the room is lost once, keep trying it, and
/// when the relay comes back without the room (it ended meanwhile) both leave it, saying
/// so, the guest's music playing on.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_room_the_relay_lost_is_tried_until_it_says_the_room_is_gone() {
    let (_server, resolver) = tone();
    let relay = FakeRelay::start().await;
    let (host, guest) = room_of_two(&relay, resolver, Some(QUICK)).await;
    host.play(vec![song(1), song(2), song(3)]);
    wait_until("the guest with the host", || in_step(&host, &guest)).await;

    relay.go_down();
    wait_until("both in a lost room", || {
        phase(&host) == Some(TogetherPhase::Lost) && phase(&guest) == Some(TogetherPhase::Lost)
    })
    .await;
    let tried = relay.connections();
    wait_until("the room tried again while lost", || {
        relay.connections() >= tried + 4
    })
    .await;
    for side in [&host, &guest] {
        assert_eq!(phase(side), Some(TogetherPhase::Lost), "still lost");
        assert_eq!(times_heard(side, &TogetherNotice::Lost), 1, "said once");
    }

    relay.come_back(false);
    wait_until("both told the room is over", || {
        [&host, &guest].iter().all(|s| {
            s.heard(|n| *n == TogetherNotice::Gone).is_some()
                && s.views.lock().unwrap().last() == Some(&None)
        })
    })
    .await;
    assert!(guest.state().unwrap().playing, "the guest plays on");
    host.quit().await;
    guest.quit().await;
}

/// The relay comes back with the room: both get back in by themselves. A guest who paused
/// while the room was lost stays paused, and Catch up follows the host again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_lost_room_back_on_the_relay_is_rejoined_without_pulling_a_paused_guest_along() {
    let (_server, resolver) = tone();
    let relay = FakeRelay::start().await;
    let (host, guest) = room_of_two(&relay, resolver, Some(QUICK)).await;
    host.play(vec![song(1), song(2), song(3)]);
    wait_until("the guest with the host", || in_step(&host, &guest)).await;

    relay.go_down();
    wait_until("the guest in a lost room", || {
        phase(&guest) == Some(TogetherPhase::Lost)
    })
    .await;
    // Same song, different queue. Catch up must discard the personal next song.
    guest.play(vec![song(1), song(8)]);
    wait_until("the guest's personal queue", || {
        guest
            .state()
            .is_some_and(|s| s.playing && s.upcoming.first().is_some_and(|t| t.id == song(8).id))
    })
    .await;
    guest.send(Action::Toggle);
    wait_until("the guest paused", || {
        guest.state().is_some_and(|s| !s.playing)
    })
    .await;

    relay.come_back(true);
    wait_until("both back in the room", || {
        phase(&host) == Some(TogetherPhase::Open)
            && guest
                .view()
                .is_some_and(|v| v.phase == TogetherPhase::Open && v.members.len() == 2)
    })
    .await;
    tokio::time::sleep(Duration::from_millis(1000)).await;
    assert!(!guest.view().unwrap().following, "on their own");
    assert!(!guest.state().unwrap().playing, "still paused");

    guest.send(Action::Together(TogetherAction::CatchUp));
    wait_until("the guest caught up", || in_step(&host, &guest)).await;
    assert_eq!(guest.state().unwrap().upcoming[0].id, song(2).id);
    host.quit().await;
    guest.quit().await;
}

/// A host in a lost room plays at its own speed. Tried again, with the relay still down, the
/// room counts again: what's said of the speed is what plays, before and after.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_host_trying_its_lost_room_again_says_the_speed_it_plays_at() {
    let (_server, resolver) = tone();
    let relay = FakeRelay::start().await;
    let (host, guest) = room_of_two(&relay, resolver, Some(QUICK)).await;
    host.send(Action::Account(AccountAction::Set(Change::PlaybackSpeed(
        150,
    ))));
    host.play((1..=6).map(song).collect());
    let speed = || host.state().map(|s| s.speed);
    // How fast the position really moves. It's read a few times a second: seen moving on twice
    // in a row, it's new, at both ends.
    let real = async || {
        let told = async || {
            let last = || host.states.lock().unwrap().last().cloned().unwrap();
            for _ in 0..2 {
                let before = last().1.position;
                wait_until("the position moving", || {
                    host.send(Action::SetVolume {
                        value: 0.5,
                        save: true,
                        asked: 0,
                    });
                    last().1.position != before
                })
                .await;
            }
            last()
        };
        let (t0, a) = told().await;
        // Long enough that a sound thread held up for 100 ms doesn't count.
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let (t1, b) = told().await;
        assert_eq!(a.speed, b.speed, "the same all along");
        (b.position.as_secs_f64() - a.position.as_secs_f64()) / (t1 - t0).as_secs_f64()
    };
    wait_until("the room's pace", || {
        in_step(&host, &guest) && speed() == Some(1.0)
    })
    .await;
    // The host's connection alone: the guest is still in the room, as far as the host knows.
    relay.refuse_host(true);
    relay.drop_host();
    wait_until("the host in a lost room", || {
        phase(&host) == Some(TogetherPhase::Lost)
    })
    .await;
    host.send(Action::SeekTo(Duration::ZERO));
    wait_until("the host's own speed", || speed() == Some(1.5)).await;
    let lost = real().await;
    assert!((lost - 1.5).abs() < 0.2, "{lost}");
    host.send(Action::Together(TogetherAction::Rejoin));
    wait_until("the room tried again", || {
        phase(&host) == Some(TogetherPhase::Reconnecting)
    })
    .await;
    assert!(host.view().is_some_and(|v| v.room_pace), "the room counts");
    let (tried, said) = (real().await, speed().unwrap());
    assert!(
        (tried - f64::from(said)).abs() < 0.2,
        "{tried}, said {said}"
    );
    assert_eq!(phase(&host), Some(TogetherPhase::Reconnecting));
    host.quit().await;
    guest.quit().await;
}

/// The host's connection drops and it can't get back. It quits while a try waits: the relay
/// hears it leave at once, so the guest's room ends rather than waiting for the host.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_host_quitting_while_it_cant_reach_its_room_ends_it_at_once() {
    let (_server, resolver) = tone();
    let relay = FakeRelay::start().await;
    let (host, guest) = room_of_two(&relay, resolver, None).await;
    relay.refuse_host(true);
    relay.drop_host();
    wait_until("the guest waiting for the host", || {
        guest.view().is_some_and(|v| v.host_away)
    })
    .await;
    // Tried after 1, 2 and 4 s: the next try waits 8 s.
    wait_until("the host's third try", || relay.host_tries() >= 3).await;
    relay.refuse_host(false);
    let quit = Instant::now();
    host.quit().await;
    wait_until("the guest told the room ended", || {
        guest
            .heard(|n| matches!(n, TogetherNotice::Ended { reason, .. } if reason == "host_left"))
            .is_some()
    })
    .await;
    assert!(
        quit.elapsed() < Duration::from_secs(3),
        "{:?}",
        quit.elapsed()
    );
    guest.quit().await;
}
