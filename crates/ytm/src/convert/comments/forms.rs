//! Only the form associated with the selected command can supply its parameters.
use super::{body::clean, opaque};
use crate::comments::{Action, Actor, Forms, Outcome, Submission, Vote, identifier};
use serde_json::Value;

fn parameter(v: &Value, path: &str) -> Option<String> {
    opaque(v.pointer(path)?).map(str::to_owned)
}

fn button<'a>(v: &'a Value, field: &str) -> &'a Value {
    let button = &v[field]["buttonRenderer"];
    button
        .get("serviceEndpoint")
        .or_else(|| button.get("command"))
        .unwrap_or(&Value::Null)
}

pub(super) fn post(header: &Value) -> Forms {
    let form = &header["createRenderer"]["commentSimpleboxRenderer"];
    Forms {
        post: parameter(
            button(form, "submitButton"),
            "/createCommentEndpoint/createCommentParams",
        ),
        ..Default::default()
    }
}

fn editor(v: &Value) -> Option<&Value> {
    v.pointer("/dialog/commentReplyDialogRenderer")
        .or_else(|| v.pointer("/dialog/commentEditDialogRenderer"))
        .or_else(|| v.pointer("/dialog/commentSimpleboxRenderer"))
}

fn original(v: &Value) -> Option<String> {
    if let Some(s) = v.as_str() {
        return (s.len() <= 40000).then(|| s.to_owned());
    }
    super::super::text(Some(v)).filter(|s| s.len() <= 40000)
}

pub(super) fn forms(toolbar: &Value, own: bool) -> Forms {
    let mut forms = Forms {
        own,
        ..Default::default()
    };
    for (i, key) in [
        "likeCommand",
        "dislikeCommand",
        "unlikeCommand",
        "undislikeCommand",
    ]
    .iter()
    .enumerate()
    {
        forms.votes[i] = parameter(
            &toolbar[*key],
            "/innertubeCommand/performCommentActionEndpoint/action",
        );
    }
    let reply = &toolbar["replyCommand"]["innertubeCommand"]["createCommentReplyDialogEndpoint"];
    if let Some(dialog) = editor(reply) {
        forms.reply = parameter(
            button(dialog, "replyButton"),
            "/createCommentReplyEndpoint/createReplyParams",
        );
        forms.mention = original(&dialog["editableText"]).unwrap_or_default();
    }
    if !own {
        return forms;
    }
    let Some(items) = toolbar
        .pointer("/menuCommand/innertubeCommand/menuEndpoint/menu/menuRenderer/items")
        .and_then(Value::as_array)
    else {
        return forms;
    };
    for item in items.iter().take(24) {
        let Some(command) = item
            .pointer("/menuNavigationItemRenderer/navigationEndpoint")
            .or_else(|| item.pointer("/menuServiceItemRenderer/serviceEndpoint"))
        else {
            continue;
        };
        if let Some(endpoint) = command
            .get("editCommentEndpoint")
            .or_else(|| command.get("editCommentDialogEndpoint"))
            && let Some(dialog) = editor(endpoint)
            && let Some(text) = original(&dialog["editableText"])
            && let Some(token) = ["saveButton", "submitButton"].into_iter().find_map(|k| {
                parameter(
                    button(dialog, k),
                    "/updateCommentEndpoint/updateCommentParams",
                )
            })
        {
            forms.edit = Some((token, text));
        }
        if let Some(dialog) =
            command.pointer("/confirmDialogEndpoint/content/confirmDialogRenderer")
            && item
                .pointer("/menuNavigationItemRenderer/icon/iconType")
                .or_else(|| item.pointer("/menuServiceItemRenderer/icon/iconType"))
                .and_then(Value::as_str)
                == Some("DELETE")
        {
            forms.delete = parameter(
                button(dialog, "confirmButton"),
                "/performCommentActionEndpoint/action",
            );
        }
    }
    forms
}

const MENU: &str = "/actions/0/openPopupAction/popup/multiPageMenuRenderer";
fn channel(menu: &Value) -> Option<(&str, &Value)> {
    if super::super::signed_out_of(menu) {
        return None;
    }
    let menu = menu.pointer(MENU)?;
    let active = menu.pointer("/header/activeAccountHeaderRenderer")?;
    let mut ids = Vec::new();
    for path in [
        "/channelId",
        "/channelHandle/runs/0/navigationEndpoint/browseEndpoint/browseId",
        "/channelTitle/runs/0/navigationEndpoint/browseEndpoint/browseId",
        "/navigationEndpoint/browseEndpoint/browseId",
    ] {
        if let Some(id) = active.pointer(path).and_then(Value::as_str) {
            ids.push(id)
        }
    }
    for section in menu["sections"].as_array().into_iter().flatten() {
        for item in section
            .pointer("/multiPageMenuSectionRenderer/items")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let link = &item["compactLinkRenderer"];
            if link
                .pointer("/navigationEndpoint/channelCreationFormEndpoint")
                .is_some()
            {
                return None;
            }
            if matches!(
                link.pointer("/icon/iconType").and_then(Value::as_str),
                Some("ACCOUNT_BOX" | "ACCOUNT_CIRCLE" | "MY_CHANNEL" | "PERSON")
            ) && let Some(id) = link
                .pointer("/navigationEndpoint/browseEndpoint/browseId")
                .and_then(Value::as_str)
                && id.starts_with("UC")
            {
                ids.push(id)
            }
        }
    }
    let id = *ids.first()?;
    (id.starts_with("UC")
        && id.len() == 24
        && identifier(id)
        && ids.iter().all(|other| *other == id))
    .then_some((id, active))
}

pub(crate) fn actor(
    music: &Value,
    web: &Value,
    session: u64,
    identity: crate::Identity,
) -> Option<Actor> {
    let (music_id, _) = channel(music)?;
    let (id, header) = channel(web)?;
    if session == 0 || id != music_id {
        return None;
    }
    let name = clean(&super::super::text(header.get("accountName"))?, 128, true);
    let handle = clean(&super::super::text(header.get("channelHandle"))?, 128, true);
    if name.trim().is_empty()
        || name.contains('@') && !name.starts_with('@')
        || !handle.starts_with('@')
        || handle.len() < 2
    {
        return None;
    }
    let photo = header
        .pointer("/accountPhoto/thumbnails/0/url")
        .and_then(Value::as_str)
        .filter(|s| s.len() <= 2048)
        .map(str::to_owned);
    Some(Actor {
        id: id.into(),
        name,
        handle,
        photo,
        session,
        identity,
    })
}

/// HTTP success alone never means the mutation took effect.
pub(crate) fn outcome(data: &Value, send: &Submission) -> Outcome {
    let mut ok = false;
    let mut held = false;
    let mut remove = false;
    let result = match send.action {
        Action::Post => "createCommentAction",
        Action::Reply => "createCommentReplyAction",
        Action::Edit => "updateCommentAction",
        _ => "performCommentActionResult",
    };
    if super::super::signed_out_of(data) {
        return Outcome::Expired;
    }
    if data["error"].is_object() {
        return Outcome::Refused;
    }
    for action in ["actions", "actionResults", "onResponseReceivedActions"]
        .into_iter()
        .flat_map(|k| data[k].as_array().into_iter().flatten())
    {
        if send.action == Action::Delete
            && let Some(id) = send.id.as_deref()
            && action["removeCommentAction"]["commentId"] == id
        {
            remove = true
        }
        let v = &action[result];
        if v.is_null() {
            continue;
        }
        if v["commentId"]
            .as_str()
            .is_some_and(|id| send.id.as_deref() != Some(id))
            && !matches!(send.action, Action::Post | Action::Reply)
        {
            return Outcome::Unknown;
        }
        match v["actionResult"]["status"]
            .as_str()
            .or_else(|| v["status"].as_str())
        {
            Some("STATUS_SUCCEEDED") => ok = true,
            Some("STATUS_HELD_FOR_REVIEW") => held = true,
            Some("STATUS_FAILED" | "STATUS_REJECTED") => return Outcome::Refused,
            _ => {}
        }
    }
    if held && send.action.editor() {
        return Outcome::Held;
    }
    if send.action == Action::Delete && (ok || remove) {
        return Outcome::Sent;
    }
    if !ok {
        return Outcome::Unknown;
    }
    let Ok(index) = super::entities(data) else {
        return Outcome::Unknown;
    };
    if let Some(vote) = send.action.vote() {
        let state = index.get(&(
            "engagementToolbarStateEntityPayload",
            send.state_key.as_str(),
        ));
        let wanted = match vote {
            Vote::Like => "TOOLBAR_LIKE_STATE_LIKED",
            Vote::Dislike => "TOOLBAR_LIKE_STATE_DISLIKED",
            Vote::None => "TOOLBAR_LIKE_STATE_INDIFFERENT",
        };
        return if state.is_some_and(|s| s["likeState"] == wanted) {
            Outcome::Sent
        } else {
            Outcome::Unknown
        };
    }
    for ((kind, _), e) in index {
        if kind != "commentEntityPayload"
            || e["author"]["isCurrentUser"] != true
            || e["author"]["channelId"] != send.actor.id
        {
            continue;
        }
        let p = &e["properties"];
        let Some(id) = p["commentId"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        if p["content"]["content"] != send.text {
            continue;
        }
        let exact = match send.action {
            Action::Edit => Some(id) == send.id.as_deref(),
            Action::Reply => {
                p["parentCommentId"].as_str() == send.id.as_deref()
                    && Some(id) != send.id.as_deref()
            }
            Action::Post => p.get("parentCommentId").is_none(),
            _ => false,
        };
        if exact {
            return Outcome::Sent;
        }
    }
    Outcome::Unknown
}

pub(crate) fn matches_channel(menu: &Value, expected: &str) -> bool {
    channel(menu).is_some_and(|(id, _)| id == expected)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::comments::{Comment, Page, valid_text};
    use serde_json::json;

    #[test]
    fn stubs_and_other_channels_never_supply_public_actions() {
        let dialog = json!({"editableText":{"simpleText":"raw\ntext"},"saveButton":{"buttonRenderer":{"serviceEndpoint":{"updateCommentEndpoint":{"updateCommentParams":"save"}}}}});
        let toolbar = json!({
          "likeCommand":{"innertubeCommand":{"clickTrackingParams":"not a form"}},
          "unlikeCommand":{"innertubeCommand":{"performCommentActionEndpoint":{"action":"take-back"}}},
          "replyCommand":{"innertubeCommand":{"createCommentReplyDialogEndpoint":{"dialog":{"commentReplyDialogRenderer":{
            "replyButton":{"buttonRenderer":{"serviceEndpoint":{"createCommentReplyEndpoint":{"createReplyParams":"reply"}}}}
          }}}}},
          "menuCommand":{"innertubeCommand":{"menuEndpoint":{"menu":{"menuRenderer":{"items":[
            {"menuNavigationItemRenderer":{"navigationEndpoint":{"editCommentEndpoint":{"dialog":{"commentEditDialogRenderer":dialog}}}}},
            {"menuNavigationItemRenderer":{"icon":{"iconType":"DELETE"},"navigationEndpoint":{"confirmDialogEndpoint":{"content":{"confirmDialogRenderer":{"confirmButton":{"buttonRenderer":{"serviceEndpoint":{"performCommentActionEndpoint":{"action":"delete"}}}}}}}}}}
          ]}}}}}
        });
        let mut page = Page::default();
        page.fixture_actions();
        let actor = page.actor.as_ref().unwrap();
        let mut row = Comment {
            id: "row".into(),
            forms: forms(&toolbar, true),
            ..Default::default()
        };
        assert!(!row.allows(actor, Action::Like));
        assert!(row.allows(actor, Action::Reply));
        assert!(!row.allows(actor, Action::Edit));
        assert!(!row.allows(actor, Action::Delete));
        row.channel = Some(actor.id.clone());
        assert_eq!(row.forms.edit_text(), Some("raw\ntext"));
        assert!(row.allows(actor, Action::Edit));
        assert!(row.allows(actor, Action::Delete));
        row.forms = forms(&toolbar, false);
        assert!(!row.allows(actor, Action::Delete));
        assert!(!row.allows(actor, Action::Edit));
        assert!(!valid_text("\u{200d}\u{2066} \n"));
        assert!(!valid_text(&"🎵".repeat(5001)));
        assert!(valid_text("مرحبا 🎵"));
    }
}
