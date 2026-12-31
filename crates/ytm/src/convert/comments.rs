//! Only follow the comments section of the requested recording. View models
//! define the order. The independently ordered mutations supply their content.
mod body;
pub(crate) mod forms;
use crate::comments::{Comment, Cursor, Failure, Page, Vote, identifier};
pub(super) use body::clean;
use serde_json::Value;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

pub(crate) fn answer(raw: &str, signed: bool) -> Result<Value, Failure> {
    let data = super::json(raw).map_err(|_| Failure::Invalid)?;
    if data.get("error").is_some() {
        return Err(Failure::Restricted);
    }
    if signed
        && (super::signed_out_of(&data)
            || super::logged_in_of(&data) != Some(true)
                && data.pointer("/responseContext/mainAppWebResponseContext/loggedOut")
                    != Some(&Value::Bool(false)))
    {
        return Err(Failure::Unverified);
    }
    Ok(data)
}

fn opaque(v: &Value) -> Option<&str> {
    v.as_str()
        .filter(|s| !s.is_empty() && s.len() <= 8192 && !s.contains(char::is_control))
}

fn cursor(v: &Value) -> Option<Cursor> {
    let item = &v["continuationItemRenderer"];
    let command = item
        .get("continuationEndpoint")
        .unwrap_or(&item["button"]["buttonRenderer"]["command"]);
    opaque(&command["continuationCommand"]["token"]).map(|s| Cursor(s.to_owned()))
}

fn message(item: &Value) -> Option<Failure> {
    let text = super::text(item.pointer("/messageRenderer/text"))?.to_ascii_lowercase();
    Some(
        if text.contains("turned off") || text.contains("disabled") {
            Failure::Disabled
        } else {
            Failure::Restricted
        },
    )
}

pub(crate) fn discover(data: &Value, id: &str) -> Result<Cursor, Failure> {
    if data
        .pointer("/currentVideoEndpoint/watchEndpoint/videoId")
        .and_then(Value::as_str)
        != Some(id)
    {
        return Err(Failure::Unavailable);
    }
    let sections = data
        .pointer("/contents/twoColumnWatchNextResults/results/results/contents")
        .and_then(Value::as_array)
        .ok_or(Failure::Invalid)?;
    let mut found = None;
    let mut offered = false;
    for section in sections.iter().filter_map(|s| s.get("itemSectionRenderer")) {
        if section["sectionIdentifier"] != "comment-item-section" {
            continue;
        }
        offered = true;
        for item in section["contents"].as_array().ok_or(Failure::Invalid)? {
            if let Some(reason) = message(item) {
                return Err(reason);
            }
            if let Some(token) = cursor(item)
                && found.replace(token).is_some()
            {
                return Err(Failure::Invalid);
            }
        }
    }
    // A live station has a chat instead, so its page has no comments section.
    found.ok_or(if offered {
        Failure::Invalid
    } else {
        Failure::Unavailable
    })
}

fn short(v: &Value) -> String {
    clean(v.as_str().unwrap_or_default(), 128, true)
}

type Entities<'a> = HashMap<(&'a str, &'a str), Cow<'a, Value>>;

// Sparse mutations can refresh counts or a vote without resending the author
// and text. Never splice action forms or combine contradictory identities.
fn update(old: &mut Cow<'_, Value>, patch: &Value, kind: &str) -> Result<(), Failure> {
    if old.as_ref() == patch {
        return Ok(());
    }
    if !matches!(
        kind,
        "commentEntityPayload" | "engagementToolbarStateEntityPayload"
    ) {
        return Err(Failure::Invalid);
    }
    let entry = old.to_mut();
    for (name, value) in patch.as_object().ok_or(Failure::Invalid)? {
        if matches!(name.as_str(), "properties" | "author" | "toolbar") && entry.get(name).is_some()
        {
            let target = entry[name].as_object_mut().ok_or(Failure::Invalid)?;
            for (key, field) in value.as_object().ok_or(Failure::Invalid)? {
                if (name == "author"
                    || matches!(key.as_str(), "commentId" | "parentCommentId" | "videoId"))
                    && target.get(key).is_some_and(|v| v != field)
                {
                    return Err(Failure::Invalid);
                }
                target.insert(key.clone(), field.clone());
            }
        } else {
            entry[name] = value.clone();
        }
    }
    Ok(())
}

fn entities(data: &Value) -> Result<Entities<'_>, Failure> {
    let mut index = HashMap::new();
    if let Some(mutations) = data
        .pointer("/frameworkUpdates/entityBatchUpdate/mutations")
        .and_then(Value::as_array)
    {
        if mutations.len() > 4096 {
            return Err(Failure::Invalid);
        }
        for mutation in mutations {
            let Some(payload) = mutation["payload"].as_object() else {
                continue;
            };
            for (kind, value) in payload {
                let Some(key) = opaque(&value["key"]) else {
                    continue;
                };
                if mutation["entityKey"].as_str().is_some_and(|k| k != key) {
                    return Err(Failure::Invalid);
                }
                if let Some(old) = index.get_mut(&(kind.as_str(), key)) {
                    update(old, value, kind)?;
                } else {
                    index.insert((kind.as_str(), key), Cow::Borrowed(value));
                }
            }
        }
    }
    Ok(index)
}

fn row(item: &Value, index: &Entities<'_>, video: &str, parent: Option<&str>) -> Option<Comment> {
    let outer = &item["commentViewModel"];
    let model = outer.get("commentViewModel").unwrap_or(outer);
    let read = |field: &str, kind: &'static str| {
        index.get(&(kind, model[field].as_str()?)).map(Cow::as_ref)
    };
    let entity = read("commentKey", "commentEntityPayload")?;
    let p = &entity["properties"];
    let id = p["commentId"].as_str()?;
    if model["commentId"] != id
        || !id.split('.').all(identifier)
        || id.len() > 256
        || p["parentCommentId"]
            .as_str()
            .is_some_and(|v| Some(v) != parent)
    {
        return None;
    }
    let surface = read("commentSurfaceKey", "commentSurfaceEntityPayload").unwrap_or(&Value::Null);
    if surface
        .pointer("/publishedTimeCommand/innertubeCommand/watchEndpoint/videoId")
        .and_then(Value::as_str)
        .is_some_and(|v| v != video)
    {
        return None;
    }
    let (text, links) = body::read(&p["content"], video)?;
    let state =
        read("toolbarStateKey", "engagementToolbarStateEntityPayload").unwrap_or(&Value::Null);
    let author = &entity["author"];
    let toolbar = &entity["toolbar"];
    let channel = author["channelId"]
        .as_str()
        .filter(|s| s.len() == 24 && s.starts_with("UC") && identifier(s));
    let toolbar_surface =
        read("toolbarSurfaceKey", "engagementToolbarSurfaceEntityPayload").unwrap_or(&Value::Null);
    let commands = forms::forms(toolbar_surface, author["isCurrentUser"] == true);
    Some(Comment {
        state_key: opaque(&model["toolbarStateKey"]).unwrap_or_default().into(),
        forms: commands,
        id: id.into(),
        parent: parent.map(str::to_owned),
        text,
        links,
        author: short(&author["displayName"]),
        channel: channel.map(str::to_owned),
        avatar: author["avatarThumbnailUrl"]
            .as_str()
            .and_then(crate::comments::web)
            .filter(|u| u.scheme() == "https")
            .map(String::from),
        when: short(&p["publishedTime"]),
        creator: author["isCreator"] == true,
        verified: author["isVerified"] == true,
        pinned: model.get("pinnedText").is_some_and(|v| !v.is_null())
            || p.get("pinnedText").is_some_and(|v| !v.is_null()),
        heart: state["heartState"] == "TOOLBAR_HEART_STATE_HEARTED",
        vote: match state["likeState"].as_str() {
            Some("TOOLBAR_LIKE_STATE_LIKED") => Vote::Like,
            Some("TOOLBAR_LIKE_STATE_DISLIKED") => Vote::Dislike,
            _ => Vote::None,
        },
        likes: short(&toolbar["likeCountNotliked"]),
        liked: short(&toolbar["likeCountLiked"]),
        replies: short(&toolbar["replyCount"]),
        more: None,
    })
}

impl Comment {
    /// The edit acknowledgement already matched the complete unmodified body,
    /// channel and row ID. Keep the row and its open replies in place.
    pub fn accept_edit(&mut self, text: &str, video: &str) {
        if let Some((_, baseline)) = &mut self.forms.edit
            && let Some((display, links)) = body::read(&serde_json::json!({"content":text}), video)
        {
            text.clone_into(baseline);
            self.text = display;
            self.links = links;
        }
    }
}

fn header(h: &Value, page: &mut Page) {
    page.forms = forms::post(h);
    page.count = clean(
        &super::text(h.get("countText")).unwrap_or_default(),
        80,
        true,
    );
    if let Some(items) = h
        .pointer("/sortMenu/sortFilterSubMenuRenderer/subMenuItems")
        .and_then(Value::as_array)
    {
        for (i, item) in items.iter().take(2).enumerate() {
            page.sorts[i] = opaque(&item["serviceEndpoint"]["continuationCommand"]["token"])
                .map(|t| Cursor(t.into()));
            if item["selected"] == true {
                page.newest = i == 1
            }
        }
    }
    page.paused = h["commentsPaused"] == true;
}

struct Reader<'a> {
    video: &'a str,
    index: Entities<'a>,
    seen: HashSet<String>,
    page: Page,
    skipped: bool,
}

impl Reader<'_> {
    fn items(
        &mut self,
        items: &[Value],
        parent: Option<&str>,
        depth: usize,
    ) -> Result<Option<Cursor>, Failure> {
        if depth > 8 || items.len() > 256 {
            return Err(Failure::Invalid);
        }
        let mut more = None;
        for item in items {
            if let Some(h) = item.get("commentsHeaderRenderer") {
                if parent.is_some() {
                    return Err(Failure::Invalid);
                }
                self.page.has_header = true;
                header(h, &mut self.page);
                continue;
            }
            if let Some(e) = message(item) {
                return Err(e);
            }
            if let Some(c) = cursor(item) {
                if more.replace(c).is_some() {
                    return Err(Failure::Invalid);
                }
                continue;
            }
            let thread = item.get("commentThreadRenderer").unwrap_or(item);
            let Some(comment) = row(thread, &self.index, self.video, parent) else {
                self.skipped = true;
                continue;
            };
            if !self.seen.insert(comment.id.clone()) {
                continue;
            }
            let i = self.page.rows.len();
            if i >= 128 {
                return Err(Failure::Invalid);
            }
            let id = comment.id.clone();
            self.page.rows.push(comment);
            if let Some(replies) = thread
                .pointer("/replies/commentRepliesRenderer/contents")
                .and_then(Value::as_array)
            {
                self.page.rows[i].more = self.items(replies, Some(&id), depth + 1)?;
            }
        }
        Ok(more)
    }
}

pub(crate) fn page(data: &Value, video: &str, parent: Option<&str>) -> Result<Page, Failure> {
    let mut r = Reader {
        video,
        index: entities(data)?,
        seen: HashSet::new(),
        page: Page::default(),
        skipped: false,
    };
    let endpoints = data["onResponseReceivedEndpoints"]
        .as_array()
        .ok_or(Failure::Invalid)?;
    let mut empty_replies = false;
    for endpoint in endpoints.iter().take(32) {
        let Some(cmd) = endpoint
            .get("reloadContinuationItemsCommand")
            .or_else(|| endpoint.get("appendContinuationItemsAction"))
        else {
            continue;
        };
        let target = cmd["targetId"].as_str().unwrap_or("");
        let matches = match parent {
            None => matches!(target, "comments-section" | "comments-header-section"),
            Some(id) => {
                target.strip_prefix("comment-replies-item-") == Some(id)
                    || target.strip_prefix("comment-replies-") == Some(id)
            }
        };
        if !matches {
            continue;
        }
        // The reply count may lag behind a deletion. A matching append
        // with no items closes that branch, even if the field is omitted.
        if parent.is_some()
            && endpoint.get("reloadContinuationItemsCommand").is_none()
            && cmd
                .get("continuationItems")
                .is_none_or(|v| v.as_array().is_some_and(Vec::is_empty))
        {
            empty_replies = true;
            continue;
        }
        // Without a visible comment, the list comes without its items. The
        // header, checked below, shows that the discussion itself was read.
        if parent.is_none() && cmd.get("continuationItems").is_none() {
            continue;
        }
        let items = cmd["continuationItems"]
            .as_array()
            .ok_or(Failure::Invalid)?;
        if let Some(next) = r.items(items, parent, 0)? {
            r.page.more = Some(next)
        }
    }
    if r.page.rows.is_empty()
        && (r.skipped || r.page.more.is_some() || !(r.page.has_header || empty_replies))
    {
        return Err(Failure::Invalid);
    }
    if r.page.rows.iter().map(Comment::bytes).sum::<usize>() > 4 * 1024 * 1024 {
        return Err(Failure::Invalid);
    }
    Ok(r.page)
}

#[cfg(test)]
mod tests;
