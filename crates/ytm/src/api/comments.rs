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
    checked: Option<(u64, Result<Option<Actor>, Failure>)>,
}

impl Pool {
    fn cached(&self, route: u64, first: bool) -> Option<Result<Option<Actor>, Failure>> {
        let (id, actor) = self.checked.as_ref()?;
        (*id == route && (!first || matches!(actor, Ok(Some(_))))).then(|| actor.clone())
    }
}

fn authorize(
    mut page: Page,
    actor: Result<Option<Actor>, Failure>,
    writing: bool,
) -> Result<Page, Failure> {
    // WEB already proved that this is a signed-in feed. Missing evidence
    // about the posting channel disables participation only.
    page.no_channel = matches!(actor, Ok(None));
    page.actor = if writing {
        Some(actor?.ok_or(Failure::Unverified)?)
    } else {
        actor.ok().flatten()
    };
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
        if page.more.as_ref() == Some(&cursor) {
            page.more = None;
        }
        for row in &mut page.rows {
            if row.more.as_ref() == Some(&cursor) {
                row.more = None;
            }
        }
        // A single edit dialog can include the entire emoji picker. Free the
        // response tree before waiting on either channel menu.
        drop(data);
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
        .and_then(|v| v.to_str().ok()?.parse::<u64>().ok())
        .unwrap_or(60)
        .clamp(1, 3600)
}

use crate::comments::{Action, Actor, Comment, Origin, Outcome, Submission};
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

    async fn comment_actor(&self, http: &Client) -> Result<Option<Actor>, Failure> {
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
        if forms::no_channel(&music, &web) {
            return Ok(None);
        }
        forms::actor(&music, &web, self.session_number(), self.identity().clone())
            .map(Some)
            .ok_or(Failure::Unverified)
    }

    /// The caller invalidates the guard when the view, entry, account or
    /// editor changes. Once sent, the HTTP operation must run to completion.
    pub async fn send_comment(
        &self,
        send: Submission,
        current: impl Fn() -> bool + Send + Sync,
    ) -> Outcome {
        self.send_comment_with_row(send, current).await.0
    }

    pub async fn send_comment_with_row(
        &self,
        send: Submission,
        current: impl Fn() -> bool + Send + Sync,
    ) -> (Outcome, Option<Comment>) {
        let mut created = None;
        let result = self.submit_comment(send, current, &mut created).await;
        (result, created)
    }

    async fn submit_comment(
        &self,
        send: Submission,
        current: impl Fn() -> bool + Send + Sync,
        created: &mut Option<Comment>,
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
        let mut fresh = match self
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
        // The first reply can arrive before its parent ever had a reply
        // cursor. Follow that parent on the fresh page, never a sibling.
        if let (Some(parent), Some(id)) = (&send.parent, &send.id)
            && !fresh.rows.iter().any(|r| &r.id == id)
            && let Some(cursor) = fresh
                .rows
                .iter()
                .find(|r| &r.id == parent)
                .and_then(|r| r.more.clone())
        {
            fresh = match self
                .comments_page(&origin.video, Some(&cursor), Some(parent), true)
                .await
            {
                Ok(page) if current() => page,
                Err(Failure::Wait(n)) => return Outcome::Wait(n),
                _ => return Outcome::Cancelled,
            };
        }
        let Some(latest) = fresh.submission(send.action, send.id.as_deref(), &send.text) else {
            return Outcome::Cancelled;
        };
        // Top can lag a post. Check its next action in Newest if available.
        // Replies have their own cursor, independent of the chosen sort.
        let location = match send.action {
            Action::Post => fresh.sorts[1].clone().map(|cursor| (cursor, None)),
            Action::Reply => fresh
                .rows
                .iter()
                .find(|r| Some(&r.id) == send.id.as_ref())
                .and_then(|r| r.more.clone().map(|cursor| (cursor, Some(r.id.clone())))),
            _ => None,
        };
        drop(fresh);
        if !same_target(&send, &latest) {
            return Outcome::Cancelled;
        }
        let send = latest;
        let (path, body) = payload(&send);
        let Ok(request) = self.discussion_request(&http, path, body) else {
            return Outcome::Cancelled;
        };
        let result = deliver(request, &send, current, created).await;
        if let Some(row) = created {
            row.forms.origin = match location {
                Some((cursor, parent)) if parent == row.parent => {
                    Some(std::sync::Arc::new(Origin {
                        video: origin.video.clone(),
                        cursor,
                        parent,
                    }))
                }
                _ => send.origin.clone(),
            };
        }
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

fn same_target(send: &Submission, latest: &Submission) -> bool {
    latest.actor.scope() == send.actor.scope()
        && latest.actor.handle == send.actor.handle
        && latest.baseline == send.baseline
        && latest.edit_reply == send.edit_reply
        && latest.parent == send.parent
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
        Action::Edit if send.edit_reply => (
            "comment/update_comment_reply",
            json!({"replyText":send.text,"updateReplyParams":send.token}),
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
    created: &mut Option<Comment>,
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
            forms::confirmed(&data, send, created)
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
        pool.checked = Some((7, Ok(None)));
        let read = authorize(Page::default(), pool.cached(7, false).unwrap(), false).unwrap();
        assert!(read.no_channel && read.actor.is_none());
        assert!(pool.cached(7, true).is_none());
        assert!(authorize(read, Ok(None), true).is_err());
        pool.checked = Some((7, Ok(Some(send().actor))));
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
            edit_reply: false,
            parent: None,
        }
    }

    #[test]
    fn a_changed_identity_invalidates_a_send_even_on_the_same_channel() {
        let mut page = Page::default();
        page.fixture_actions();
        page.actor = Some(send().actor);
        let original = page.submission(Action::Post, None, "unfinished").unwrap();
        let explicit = crate::Identity::new(0, None).unwrap();
        page.actor.as_mut().unwrap().identity = explicit.clone();
        let restored = page.submission(Action::Post, None, "unfinished").unwrap();
        assert_eq!(restored.actor.identity, explicit);
        assert!(original.actor.draft_owner() == restored.actor.draft_owner());
        assert!(!same_target(&original, &restored));
        assert!(same_target(&restored, &restored));

        page.actor.as_mut().unwrap().session += 1;
        let next_login = page.submission(Action::Post, None, "unfinished").unwrap();
        assert!(next_login.actor.draft_owner() != restored.actor.draft_owner());
        assert!(!same_target(&restored, &next_login));
    }

    fn created(action: &str) -> Value {
        let view = json!({"commentId":"new","commentKey":"fresh-key","toolbarStateKey":"state"});
        let mut operation = json!({"contents":{"commentViewModel":view}});
        if action == "createCommentReplyAction" {
            operation["parentCommentId"] = json!("parent");
            operation["replyToCommentId"] = json!("");
        }
        let entity = json!({"key":"fresh-key","author":{"isCurrentUser":true,"channelId":send().actor.id},
            "properties":{"commentId":"new","content":{"content":"hello"},"replyLevel":if action=="createCommentAction"{0}else{1}}
        });
        json!({
            "actions":[{"runAttestationCommand":{"engagementType":"ENGAGEMENT_TYPE_COMMENT_POST",
                        "ids":[{"externalChannelId":"artist"},{"commentId":"new"},{"encryptedVideoId":"recording"}]}},
                        {(action):operation}],
            "actionResult":{"status":"STATUS_SUCCEEDED","feedbackText":{}},
            "frameworkUpdates":{"entityBatchUpdate":{"mutations":[{"payload":{"commentEntityPayload":entity}}]}}
        })
    }

    #[test]
    fn reply_status_and_parent_are_on_different_objects() {
        let mut submission = send();
        submission.action = Action::Reply;
        submission.id = Some("parent".into());
        let reply = created("createCommentReplyAction");
        let mut saved = None;
        assert_eq!(
            forms::confirmed(&reply, &submission, &mut saved),
            Outcome::Sent
        );
        let row = saved.unwrap();
        assert_eq!(row.parent.as_deref(), Some("parent"));
        assert_eq!(row.id, "new");
        for (path, bad) in [
            ("/parentCommentId", "other"),
            ("/replyToCommentId", "other"),
            ("/contents/commentViewModel/commentId", "wrong"),
            ("/contents/commentViewModel/commentKey", "other-key"),
        ] {
            let mut changed = reply.clone();
            *changed["actions"][1]["createCommentReplyAction"]
                .pointer_mut(path)
                .unwrap() = json!(bad);
            assert_eq!(
                forms::outcome(&changed, &submission),
                Outcome::Unknown,
                "{path}"
            );
        }
    }

    #[test]
    fn top_level_post_success_needs_the_new_own_entity_and_exact_text() {
        // The post response was not captured. Exercise the corresponding
        // create action with the same envelope as the observed reply.
        let post = created("createCommentAction");
        let mut saved = None;
        assert_eq!(forms::confirmed(&post, &send(), &mut saved), Outcome::Sent);
        let row = saved.unwrap();
        assert_eq!(
            (row.id.as_str(), row.text.as_str(), row.author.as_str()),
            ("new", "hello", "@test")
        );
        assert_eq!(row.channel.as_ref(), Some(&send().actor.id));
        assert!(row.parent.is_none());
        let mut missing = post.clone();
        missing["actions"][1]["createCommentAction"] = json!({});
        assert_eq!(forms::outcome(&missing, &send()), Outcome::Unknown);
        for (path, bad) in [
            ("/properties/content/content", json!("different")),
            ("/properties/commentId", json!("another")),
            ("/author/channelId", json!("someone-else")),
            ("/author/isCurrentUser", json!(false)),
        ] {
            let mut changed = post.clone();
            let entity = &mut changed["frameworkUpdates"]["entityBatchUpdate"]["mutations"][0]["payload"]
                ["commentEntityPayload"];
            *entity.pointer_mut(path).unwrap() = bad;
            assert_eq!(
                forms::outcome(&changed, &send()),
                Outcome::Unknown,
                "{path}"
            );
        }
        assert_eq!(
            forms::outcome(
                &json!({"actionResult":{"status":"STATUS_SUCCEEDED"}}),
                &send()
            ),
            Outcome::Unknown
        );
    }

    #[test]
    fn top_level_refusal_and_moderation_are_not_unknown() {
        for (status, expected) in [
            ("STATUS_FAILED", Outcome::Refused),
            ("STATUS_HELD_FOR_REVIEW", Outcome::Held),
        ] {
            let mut answer = created("createCommentAction");
            answer["actionResult"]["status"] = json!(status);
            assert_eq!(forms::outcome(&answer, &send()), expected);
        }
    }

    #[test]
    fn a_single_vote_result_can_omit_feedback_but_cannot_contradict_the_press() {
        let mut vote = send();
        vote.id = Some("row".into());
        vote.state_key = "target".into();
        let success = json!({"status":"STATUS_SUCCEEDED"});
        let lean = json!({"actionResults":[success]});
        for action in [
            Action::Undislike,
            Action::Like,
            Action::Dislike,
            Action::Unlike,
        ] {
            vote.action = action;
            assert_eq!(forms::outcome(&lean, &vote), Outcome::Sent);
            for bad in [
                json!({"actionResults":[success,success]}),
                json!({"actionResults":[{"status":"STATUS_SUCCEEDED","commentId":"other"}]}),
                json!({"actionResults":[{"status":"STATUS_SUCCEEDED","feedback":"FEEDBACK_REMOVE"}]}),
                json!({"actionResults":[{"status":"STATUS_FAILED"}]}),
                json!({"actionResults":[{}],"actionResult":success}),
            ] {
                assert_ne!(forms::outcome(&bad, &vote), Outcome::Sent);
            }
        }
        let mut conflicting = lean;
        conflicting["frameworkUpdates"] = json!({"entityBatchUpdate":{"mutations":[{"payload":{
            "engagementToolbarStateEntityPayload":{"key":"target","likeState":"TOOLBAR_LIKE_STATE_DISLIKED"}
        }}]}});
        assert_eq!(forms::outcome(&conflicting, &vote), Outcome::Unknown);
    }

    #[test]
    fn vote_results_require_the_feedback_for_this_press() {
        let mut vote = send();
        vote.id = Some("row".into());
        vote.action = Action::Like;
        let mut like = json!({"actionResults":[{"status":"STATUS_SUCCEEDED","feedback":"FEEDBACK_LIKE"}],
            "actions":[{"runAttestationCommand":{"engagementType":"ENGAGEMENT_TYPE_COMMENT_LIKE","ids":[{"commentId":"row"}]}}]});
        assert_eq!(forms::outcome(&like, &vote), Outcome::Sent);
        like["actions"][0]["runAttestationCommand"]["ids"][0]["commentId"] = json!("other");
        assert_eq!(forms::outcome(&like, &vote), Outcome::Unknown);
        let mut undo =
            json!({"actionResults":[{"status":"STATUS_SUCCEEDED","feedback":"FEEDBACK_UNLIKE"}]});
        assert_eq!(forms::outcome(&undo, &vote), Outcome::Unknown);
        vote.action = Action::Unlike;
        assert_eq!(forms::outcome(&undo, &vote), Outcome::Sent);
        undo["actionResults"][0]["status"] = Value::Null;
        assert_eq!(forms::outcome(&undo, &vote), Outcome::Unknown);
        undo["actionResults"][0]["status"] = json!("STATUS_FAILED");
        assert_eq!(forms::outcome(&undo, &vote), Outcome::Refused);
    }

    #[test]
    fn removing_a_reply_requires_success_and_the_right_id() {
        let mut delete = send();
        delete.action = Action::Delete;
        delete.id = Some("reply".into());
        let mut answer = json!({"actions":[{"removeCommentAction":{"commentId":"reply","parentCommentId":"parent",
            "actionResult":{"status":"STATUS_SUCCEEDED","feedback":"FEEDBACK_REMOVE"}}},{"openPopupAction":{}}]});
        assert_eq!(forms::outcome(&answer, &delete), Outcome::Sent);
        answer["actions"][0]["removeCommentAction"]["commentId"] = json!("other");
        assert_eq!(forms::outcome(&answer, &delete), Outcome::Unknown);
        answer["actions"][0]["removeCommentAction"]["commentId"] = json!("reply");
        answer["actions"][0]["removeCommentAction"]["actionResult"]["status"] =
            json!("STATUS_FAILED");
        assert_eq!(forms::outcome(&answer, &delete), Outcome::Refused);
        answer["actions"][0]["removeCommentAction"]["actionResult"] = Value::Null;
        assert_eq!(forms::outcome(&answer, &delete), Outcome::Unknown);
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
        data["actions"][0]["updateCommentAction"]["commentId"] = json!("own");
        assert_eq!(forms::outcome(&data, &edit), Outcome::Sent);
        data["actions"][0]["updateCommentAction"]["commentId"] = json!("other");
        assert_eq!(forms::outcome(&data, &edit), Outcome::Unknown);
        edit.edit_reply = true;
        edit.parent = Some("parent".into());
        let (route, body) = payload(&edit);
        assert_eq!(route, "comment/update_comment_reply");
        assert_eq!(
            body,
            json!({"replyText":"hello","updateReplyParams":"opaque"})
        );
        data["actions"][0] = json!({"updateCommentReplyAction":{"actionResult":{"status":"STATUS_SUCCEEDED"},"commentId":"own"}});
        assert_eq!(forms::outcome(&data, &edit), Outcome::Sent);
        data["actions"][0]["updateCommentReplyAction"]["parentCommentId"] = json!("wrong");
        assert_eq!(forms::outcome(&data, &edit), Outcome::Unknown);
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
            deliver(request(), &send(), || false, &mut None).await,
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
            assert_eq!(deliver(request(), &send(), || true, &mut None).await, want);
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

    #[tokio::test]
    async fn retry_after_header_is_bounded_to_a_safe_range() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            for header in ["0", "1800", "999999999999"] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0; 1024];
                let _ = stream.read(&mut buf);
                let reply = format!(
                    "HTTP/1.1 429 Too Many Requests\r\nConnection: close\r\nRetry-After: {header}\r\nContent-Length: 0\r\n\r\n"
                );
                stream.write_all(reply.as_bytes()).unwrap();
            }
        });
        let http = discussion_builder()
            .no_proxy()
            .timeout(Duration::from_secs(1))
            .build()
            .unwrap();
        let ask = || {
            http.post(format!("http://{addr}/wait"))
                .json(&payload(&send()).1)
        };
        let zero = deliver(ask(), &send(), || true, &mut None).await;
        let half_hour = deliver(ask(), &send(), || true, &mut None).await;
        let huge = deliver(ask(), &send(), || true, &mut None).await;
        server.join().unwrap();
        assert_eq!(zero, Outcome::Wait(1));
        assert_eq!(half_hour, Outcome::Wait(1800));
        assert_eq!(huge, Outcome::Wait(3600));
    }
}
