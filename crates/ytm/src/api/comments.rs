//! WEB comments have their own client version. Never pass a Music cursor
//! here or follow a redirect with account headers or a public write.
use super::{YtMusic, http};
use crate::comments::{Cursor, Failure, Page, video_id};
use crate::convert::comments::{answer, discover, page};
use reqwest::Client;
use serde_json::{Value, json};
use std::time::Duration;

const FIELDS: &str = "currentVideoEndpoint/watchEndpoint/videoId,responseContext/mainAppWebResponseContext/loggedOut,contents/twoColumnWatchNextResults/results/results/contents/itemSectionRenderer(sectionIdentifier,contents(continuationItemRenderer/continuationEndpoint/continuationCommand/token,messageRenderer/text))";
const ROOT: &str = "https://www.youtube.com/youtubei/v1/";

// YtMusic::as_identity constructs a new pool even within a cookie session.
// Dropping idle sockets leaves only the last read-only channel decision.
#[derive(Default)]
pub(super) struct Pool {
    http: Option<(u64, Client)>,
    checked: Option<(u64, Result<Actor, Failure>)>,
}

impl Pool {
    fn cached(&self, route: u64, first: bool) -> Option<Result<Actor, Failure>> {
        let (id, actor) = self.checked.as_ref()?;
        (*id == route && (!first || actor.is_ok())).then(|| actor.clone())
    }
}

fn authorize(
    mut page: Page,
    actor: Result<Actor, Failure>,
    writing: bool,
) -> Result<Page, Failure> {
    // WEB already proved that this is a signed-in feed. Missing evidence
    // about the posting channel disables participation only.
    page.actor = if writing { Some(actor?) } else { actor.ok() };
    Ok(page)
}

impl YtMusic {
    fn discussion_client(&self) -> Result<Client, Failure> {
        let mut pool = self
            .discussion
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let route = featherplay_proxy::route();
        if let Some((id, client)) = &pool.http
            && *id == route
        {
            return Ok(client.clone());
        }
        let client = discussion_builder()
            .default_headers(http::identity_headers(self.identity()))
            .build()
            .map_err(|_| Failure::Offline)?;
        pool.http = Some((route, client.clone()));
        Ok(client)
    }

    /// Drop idle WEB connections on tab close. An action already on the wire
    /// keeps its own handle until the reply arrives.
    pub fn release_comments(&self) {
        self.discussion
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .http
            .take();
    }

    fn discussion_request(
        &self,
        http: &Client,
        path: &str,
        mut body: Value,
    ) -> Result<reqwest::RequestBuilder, Failure> {
        body["context"] =
            json!({"client":{"clientName":"WEB","clientVersion":"2.20261215.01.00","hl":"en"}});
        let request = http
            .post(format!("{ROOT}{path}?prettyPrint=false"))
            .json(&body);
        let request = if self.signed_in() {
            self.sign_web(request).map_err(|_| Failure::Unverified)?
        } else {
            request
        };
        Ok(request.header("User-Agent", "Mozilla/5.0 (gzip)"))
    }

    async fn discussion_read(
        &self,
        http: &Client,
        path: &str,
        body: Value,
        mask: bool,
    ) -> Result<Value, Failure> {
        let mut req = self.discussion_request(http, path, body)?;
        if mask {
            req = req.query(&[("fields", FIELDS)])
        }
        let res = req.send().await.map_err(|_| Failure::Offline)?;
        match res.status().as_u16() {
            200 => {}
            401 | 403 => return Err(Failure::Restricted),
            429 => return Err(Failure::Wait(cooldown(&res))),
            _ => return Err(Failure::Offline),
        }
        let raw = http::sized_body(res).await.map_err(|_| Failure::Invalid)?;
        answer(&raw, self.signed_in())
    }

    pub async fn comments(
        &self,
        video: &str,
        at: Option<&Cursor>,
        parent: Option<&str>,
    ) -> Result<Page, Failure> {
        self.comments_page(video, at, parent, false).await
    }

    async fn comments_page(
        &self,
        video: &str,
        at: Option<&Cursor>,
        parent: Option<&str>,
        writing: bool,
    ) -> Result<Page, Failure> {
        if !video_id(video) || at.is_none() && parent.is_some() {
            return Err(Failure::Unavailable);
        }
        let http = self.discussion_client()?;
        let cursor = match at {
            Some(c) => c.clone(),
            None => {
                let data = self
                    .discussion_read(&http, "next", json!({"videoId":video}), true)
                    .await?;
                discover(&data, video)?
            }
        };
        let data = self
            .discussion_read(&http, "next", json!({"continuation":cursor.0}), false)
            .await?;
        let mut page = page(&data, video, parent)?;
        if self.signed_in() {
            let route = featherplay_proxy::route();
            let cached = self
                .discussion
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .cached(route, at.is_none());
            let checked = match cached {
                Some(previous) if !writing => previous,
                _ => {
                    let result = self.comment_actor(&http).await;
                    self.discussion
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .checked = Some((route, result.clone()));
                    result
                }
            };
            page = authorize(page, checked, writing)?;
            let origin = std::sync::Arc::new(crate::comments::Origin {
                video: video.into(),
                cursor,
                parent: parent.map(str::to_owned),
            });
            page.forms.origin = Some(origin.clone());
            for row in &mut page.rows {
                row.forms.origin = Some(origin.clone());
            }
        }
        if page
            .rows
            .iter()
            .map(crate::comments::Comment::bytes)
            .sum::<usize>()
            > 4 * 1024 * 1024
        {
            return Err(Failure::Invalid);
        }
        Ok(page)
    }
}

fn discussion_builder() -> reqwest::ClientBuilder {
    featherplay_proxy::client()
        .http1_only()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
}
fn cooldown(res: &reqwest::Response) -> u64 {
    res.headers()
        .get("Retry-After")
        .and_then(|v| v.to_str().ok()?.parse().ok())
        .unwrap_or(60)
}

use crate::comments::{Action, Actor, Outcome, Submission};
use crate::convert::comments::forms;

impl YtMusic {
    /// Reports only whether each account menu carries an unambiguous active
    /// channel, for the opt-in coordinator check.
    pub async fn comment_evidence(&self, expected: &str) -> Result<(bool, bool, bool), Failure> {
        if !self.signed_in() {
            return Err(Failure::Unverified);
        }
        let music = self
            .account_menu_raw()
            .await
            .map_err(|_| Failure::Unverified)?;
        let music = answer(&music, true)?;
        let http = self.discussion_client()?;
        let web = self
            .discussion_read(&http, "account/account_menu", json!({}), false)
            .await?;
        Ok((
            forms::matches_channel(&music, expected),
            forms::matches_channel(&web, expected),
            forms::actor(&music, &web, self.session_number(), self.identity().clone())
                .is_some_and(|a| a.id == expected),
        ))
    }

    async fn comment_actor(&self, http: &Client) -> Result<Actor, Failure> {
        if !self.signed_in() {
            return Err(Failure::Unverified);
        }
        let music = self
            .account_menu_raw()
            .await
            .map_err(|_| Failure::Unverified)?;
        let music = answer(&music, true)?;
        let web = self
            .discussion_read(http, "account/account_menu", json!({}), false)
            .await?;
        forms::actor(&music, &web, self.session_number(), self.identity().clone())
            .ok_or(Failure::Unverified)
    }

    /// The caller invalidates the guard when the view, entry, account or
    /// editor changes. Once sent, the HTTP operation must run to completion.
    pub async fn send_comment(
        &self,
        send: Submission,
        current: impl Fn() -> bool + Send + Sync,
    ) -> Outcome {
        if !current()
            || !self.signed_in()
            || send.actor.session != self.session_number()
            || send.actor.identity != *self.identity()
        {
            return Outcome::Cancelled;
        }
        let Ok(http) = self.discussion_client() else {
            return Outcome::Cancelled;
        };
        // A held editor, a vote changed elsewhere, or a removed parent can
        // invalidate the row. Read its own cursor and take only the fresh form.
        let Some(origin) = &send.origin else {
            return Outcome::Cancelled;
        };
        let fresh = match self
            .comments_page(
                &origin.video,
                Some(&origin.cursor),
                origin.parent.as_deref(),
                true,
            )
            .await
        {
            Ok(page) if current() => page,
            Err(Failure::Wait(n)) => return Outcome::Wait(n),
            _ => return Outcome::Cancelled,
        };
        let Some(latest) = fresh.submission(send.action, send.id.as_deref(), &send.text) else {
            return Outcome::Cancelled;
        };
        if latest.actor.scope() != send.actor.scope()
            || latest.actor.handle != send.actor.handle
            || latest.baseline != send.baseline
        {
            return Outcome::Cancelled;
        }
        let send = latest;
        let (path, body) = payload(&send);
        let Ok(request) = self.discussion_request(&http, path, body) else {
            return Outcome::Cancelled;
        };
        let result = deliver(request, &send, current).await;
        if result == Outcome::Expired {
            return match self
                .write_result::<()>(Err(crate::ApiError::AuthExpired))
                .await
            {
                Err(crate::ApiError::AuthExpired) => Outcome::Expired,
                _ => Outcome::Refused,
            };
        }
        result
    }
}

fn payload(send: &Submission) -> (&'static str, Value) {
    match send.action {
        Action::Post => (
            "comment/create_comment",
            json!({"commentText":send.text,"createCommentParams":send.token}),
        ),
        Action::Reply => (
            "comment/create_comment_reply",
            json!({"commentText":send.text,"createReplyParams":send.token}),
        ),
        Action::Edit => (
            "comment/update_comment",
            json!({"commentText":send.text,"updateCommentParams":send.token}),
        ),
        _ => (
            "comment/perform_comment_action",
            json!({"actions":[send.token]}),
        ),
    }
}

async fn deliver(
    request: reqwest::RequestBuilder,
    send: &Submission,
    current: impl Fn() -> bool,
) -> Outcome {
    if !current() {
        return Outcome::Cancelled;
    }
    let Ok(response) = request.send().await else {
        return Outcome::Unknown;
    };
    match response.status().as_u16() {
        401 | 403 => Outcome::Expired,
        429 => Outcome::Wait(cooldown(&response)),
        400 | 404 | 409 => Outcome::Refused,
        200 => {
            let Ok(raw) = http::sized_body(response).await else {
                return Outcome::Unknown;
            };
            let Ok(data) = serde_json::from_str::<Value>(&raw) else {
                return Outcome::Unknown;
            };
            forms::outcome(&data, send)
        }
        _ => Outcome::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        sync::atomic::{AtomicUsize, Ordering},
    };

    #[test]
    fn unavailable_channel_keeps_signed_rows_but_cannot_authorize_a_write() {
        let mut page = Page::default();
        page.rows.push(crate::comments::Comment {
            id: "one".into(),
            ..Default::default()
        });
        let mut pool = Pool {
            checked: Some((7, Err(Failure::Unverified))),
            ..Default::default()
        };
        let failed = pool.cached(7, false).unwrap();
        assert!(pool.cached(7, true).is_none());
        let shown = authorize(page, failed.clone(), false).unwrap();
        assert_eq!(shown.rows[0].id, "one");
        assert!(shown.actor.is_none());
        assert!(authorize(shown, failed, true).is_err());
        pool.checked = Some((7, Ok(send().actor)));
        assert!(pool.cached(7, true).unwrap().is_ok());
        assert!(pool.cached(8, false).is_none());
    }

    fn send() -> Submission {
        Submission {
            actor: Actor {
                id: "UCabcdefghijklmnopqrstuv".into(),
                handle: "@test".into(),
                name: "Test".into(),
                session: 1,
                identity: Default::default(),
                photo: None,
            },
            action: Action::Post,
            id: None,
            text: "hello".into(),
            token: "opaque".into(),
            state_key: String::new(),
            origin: None,
            baseline: None,
        }
    }

    #[test]
    fn edit_and_vote_must_match_their_target_before_changing_a_row() {
        let mut edit = send();
        edit.action = Action::Edit;
        edit.id = Some("own".into());
        let mut data = json!({
            "actions":[{"updateCommentAction":{"actionResult":{"status":"STATUS_SUCCEEDED"}}}],
            "frameworkUpdates":{"entityBatchUpdate":{"mutations":[{"payload":{"commentEntityPayload":{
                "key":"k","properties":{"commentId":"other","content":{"content":"hello"}},
                "author":{"channelId":edit.actor.id,"isCurrentUser":true}
            }}}]}}
        });
        assert_eq!(forms::outcome(&data, &edit), Outcome::Unknown);
        data["frameworkUpdates"]["entityBatchUpdate"]["mutations"][0]["payload"]["commentEntityPayload"]
            ["properties"]["commentId"] = json!("own");
        assert_eq!(forms::outcome(&data, &edit), Outcome::Sent);
        edit.action = Action::Like;
        edit.state_key = "target".into();
        let vote = json!({
          "actionResults":[{"performCommentActionResult":{"status":"STATUS_SUCCEEDED"}}],
          "frameworkUpdates":{"entityBatchUpdate":{"mutations":[{"payload":{"engagementToolbarStateEntityPayload":{
              "key":"target","likeState":"TOOLBAR_LIKE_STATE_LIKED"
          }}}]}}
        });
        assert_eq!(forms::outcome(&vote, &edit), Outcome::Sent);
        edit.action = Action::Unlike;
        assert_eq!(forms::outcome(&vote, &edit), Outcome::Unknown);
    }

    /// A redirect, a disconnect after reading the body, a malformed 200 and a
    /// throttle must each result in precisely one request reaching the server.
    #[tokio::test]
    async fn never_replay_a_public_write() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let hits = std::sync::Arc::new(AtomicUsize::new(0));
        let count = hits.clone();
        let server = std::thread::spawn(move || {
            let end = std::time::Instant::now() + Duration::from_secs(4);
            while std::time::Instant::now() < end && count.load(Ordering::SeqCst) < 5 {
                let Ok((mut stream, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(1)))
                    .unwrap();
                stream
                    .set_write_timeout(Some(Duration::from_secs(1)))
                    .unwrap();
                let mut bytes = Vec::new();
                let mut buf = [0; 512];
                while !bytes.ends_with(b"}") && bytes.len() < 8192 {
                    let n = stream.read(&mut buf).unwrap();
                    if n == 0 {
                        break;
                    }
                    bytes.extend_from_slice(&buf[..n]);
                }
                let index = count.fetch_add(1, Ordering::SeqCst);
                let (status, body) = match index {
                    0 => continue,
                    1 => ("307 Temporary Redirect", ""),
                    2 => ("200 OK", "{}"),
                    3 => ("429 Too Many Requests", ""),
                    _ => (
                        "200 OK",
                        r#"{"actions":[{"createCommentAction":{"actionResult":{"status":"STATUS_FAILED"}}}]}"#,
                    ),
                };
                write!(stream,"HTTP/1.1 {status}\r\nConnection: close\r\nLocation: http://{addr}/again\r\nRetry-After: 80\r\nContent-Length: {}\r\n\r\n{body}",body.len()).unwrap();
            }
        });
        let http = discussion_builder()
            .no_proxy()
            .timeout(Duration::from_secs(1))
            .build()
            .unwrap();
        let request = || {
            http.post(format!("http://{addr}/once"))
                .json(&payload(&send()).1)
        };
        assert_eq!(
            deliver(request(), &send(), || false).await,
            Outcome::Cancelled
        );
        for (i, want) in [
            Outcome::Unknown,
            Outcome::Unknown,
            Outcome::Unknown,
            Outcome::Wait(80),
            Outcome::Refused,
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(deliver(request(), &send(), || true).await, want);
            assert_eq!(hits.load(Ordering::SeqCst), i + 1);
        }
        server.join().unwrap();
    }
    #[test]
    fn only_a_matching_signed_in_channel_and_target_are_evidence() {
        let menu = |id: &str| json!({"actions":[{"openPopupAction":{"popup":{"multiPageMenuRenderer":{"header":{"activeAccountHeaderRenderer":{"accountName":{"simpleText":"Name"},"channelHandle":{"simpleText":"@test"},"channelId":id}}}}}}]});
        let send = send();
        let music = menu(&send.actor.id);
        let verified = |web: &Value| forms::actor(&music, web, 1, Default::default()).is_some();
        assert!(verified(&music));
        assert!(!verified(&menu("")));
        assert!(!verified(&menu("UCabcdefghijklmnopqrstuw")));
        let mut out = music.clone();
        out["responseContext"] = json!({"mainAppWebResponseContext":{"loggedOut":true}});
        assert!(!verified(&out));
        let mut data = json!({"actions":[{"createCommentAction":{"actionResult":{"status":"STATUS_SUCCEEDED"}}}],"frameworkUpdates":{"entityBatchUpdate":{"mutations":[{"payload":{"commentEntityPayload":{"key":"new","author":{"isCurrentUser":true,"channelId":send.actor.id},"properties":{"commentId":"new","content":{"content":"hello"}}}}}]}}});
        assert_eq!(forms::outcome(&data, &send), Outcome::Sent);
        data["frameworkUpdates"]["entityBatchUpdate"]["mutations"][0]["payload"]["commentEntityPayload"]
            ["author"]["isCurrentUser"] = json!(false);
        assert_eq!(forms::outcome(&data, &send), Outcome::Unknown);
    }
}
