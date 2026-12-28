//! Only the form associated with the selected command can supply its parameters.
use super::{body::clean, opaque};
use crate::comments::{Action, Actor, Comment, Forms, Outcome, Submission, Vote, identifier};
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
    if let Some(s) = v.as_str().or_else(|| v["simpleText"].as_str()) {
        return (s.len() <= 40000).then(|| s.to_owned());
    }
    // Skipping an unknown run would silently lose part of the original on Save.
    let mut text = String::new();
    for run in v["runs"].as_array()? {
        let part = run["text"].as_str()?;
        if text.len() + part.len() > 40000 {
            return None;
        }
        text.push_str(part);
    }
    (!text.is_empty()).then_some(text)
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
        forms.mention = original(&dialog["editableText"])
            .map(|s| clean(&s, 128, true))
            .unwrap_or_default();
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
        if item["menuNavigationItemRenderer"]["icon"]["iconType"] == "EDIT"
            && let Some(dialog) = command
                .pointer("/updateCommentReplyDialogEndpoint/dialog/commentReplyDialogRenderer")
            && let Some(text) = original(&dialog["editableText"])
        {
            let endpoint = button(dialog, "replyButton");
            let meta = &endpoint["commandMetadata"]["webCommandMetadata"];
            if meta["sendPost"] == true
                && meta["apiUrl"] == "/youtubei/v1/comment/update_comment_reply"
                && let Some(token) =
                    parameter(endpoint, "/updateCommentReplyEndpoint/updateReplyParams")
            {
                forms.edit = Some((token, text));
                forms.edit_reply = true;
            }
            continue;
        }
        let edit = command
            .get("editCommentEndpoint")
            .or_else(|| command.get("editCommentDialogEndpoint"))
            .and_then(editor)
            .or_else(|| {
                let navigation = item.get("menuNavigationItemRenderer")?;
                if navigation["icon"]["iconType"] != "EDIT" {
                    return None;
                }
                navigation.pointer(
                    "/navigationEndpoint/updateCommentDialogEndpoint/dialog/commentDialogRenderer",
                )
            });
        if let Some(dialog) = edit
            && let Some(text) = original(&dialog["editableText"])
            && let Some(token) = ["saveButton", "submitButton"].into_iter().find_map(|k| {
                parameter(
                    button(dialog, k),
                    "/updateCommentEndpoint/updateCommentParams",
                )
            })
        {
            forms.edit = Some((token, text));
            forms.edit_reply = false;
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
fn links(menu: &Value) -> impl Iterator<Item = &Value> {
    menu["sections"]
        .as_array()
        .into_iter()
        .flatten()
        .take(32)
        .flat_map(|s| {
            s.pointer("/multiPageMenuSectionRenderer/items")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .take(64)
        })
        .map(|item| &item["compactLinkRenderer"])
}

fn needs_channel(data: &Value) -> bool {
    let Some(menu) = data.pointer(MENU) else {
        return false;
    };
    menu.pointer("/header/activeAccountHeaderRenderer")
        .is_some_and(|header| header.is_object() && header.get("channelHandle").is_none())
        && links(menu).any(|link| {
            link.pointer("/navigationEndpoint/channelCreationFormEndpoint")
                .is_some_and(Value::is_object)
        })
}

/// The YouTube Music menu offers to create a channel. YouTube's own menu only
/// leaves the channel out, which alone proves nothing.
pub(crate) fn no_channel(music: &Value, web: &Value) -> bool {
    let unnamed = |menu: &Value| {
        named(menu).is_some_and(|(ids, header)| {
            ids.is_empty() && header.is_object() && header.get("channelHandle").is_none()
        })
    };
    unnamed(music) && unnamed(web) && (needs_channel(music) || needs_channel(web))
}

/// Every channel the menu names as its own, and the active account's header.
fn named(menu: &Value) -> Option<(Vec<&str>, &Value)> {
    if super::super::signed_out_of(menu) {
        return None;
    }
    let menu = menu.pointer(MENU)?;
    let active = menu.pointer("/header/activeAccountHeaderRenderer")?;
    let mut ids = Vec::new();
    for path in [
        "/channelId",
        "/manageAccountTitle/runs/0/navigationEndpoint/browseEndpoint/browseId",
        "/channelHandle/runs/0/navigationEndpoint/browseEndpoint/browseId",
        "/channelTitle/runs/0/navigationEndpoint/browseEndpoint/browseId",
        "/navigationEndpoint/browseEndpoint/browseId",
    ] {
        if let Some(id) = active.pointer(path).and_then(Value::as_str) {
            ids.push(id)
        }
    }
    for link in links(menu) {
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
    Some((ids, active))
}

fn channel(menu: &Value) -> Option<(&str, &Value)> {
    let (ids, active) = named(menu)?;
    let creates = links(menu.pointer(MENU)?).any(|link| {
        link.pointer("/navigationEndpoint/channelCreationFormEndpoint")
            .is_some()
    });
    let id = *ids.first()?;
    (!creates
        && id.starts_with("UC")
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
        || handle.chars().any(char::is_whitespace)
    {
        return None;
    }
    let photo = header
        .pointer("/accountPhoto/thumbnails/0/url")
        .and_then(Value::as_str)
        .and_then(crate::comments::web)
        .filter(|u| u.scheme() == "https")
        .map(String::from);
    Some(Actor {
        id: id.into(),
        name,
        handle,
        photo,
        session,
        identity,
    })
}

/// Require explicit success. A success at one level cannot override a
/// rejection, moderation hold or unrecognised status at another.
fn accepted(data: &Value, result: &Value, action: Action) -> Result<(), Outcome> {
    let mut ok = false;
    for status in [
        data["actionResult"].get("status"),
        result["actionResult"].get("status"),
        result.get("status"),
    ]
    .into_iter()
    .flatten()
    {
        match status.as_str() {
            Some("STATUS_SUCCEEDED") => ok = true,
            Some("STATUS_HELD_FOR_REVIEW") if action.editor() => return Err(Outcome::Held),
            Some("STATUS_FAILED" | "STATUS_REJECTED") => return Err(Outcome::Refused),
            _ => return Err(Outcome::Unknown),
        }
    }
    ok.then_some(()).ok_or(Outcome::Unknown)
}

fn vote_matches(data: &Value, result: &Value, send: &Submission, vote: Vote) -> bool {
    let Some(id) = send.id.as_deref() else {
        return false;
    };
    if data["actions"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|action| {
            action["runAttestationCommand"]["ids"]
                .as_array()
                .into_iter()
                .flatten()
        })
        .filter_map(|entry| entry.get("commentId"))
        .any(|target| target != id)
    {
        return false;
    }
    // A direct result (including undo) may be the entire response.
    let feedback = match send.action {
        Action::Like => "FEEDBACK_LIKE",
        Action::Unlike => "FEEDBACK_UNLIKE",
        Action::Dislike => "FEEDBACK_DISLIKE",
        Action::Undislike => "FEEDBACK_UNDISLIKE",
        _ => return false,
    };
    if [result, &result["actionResult"], &data["actionResult"]]
        .into_iter()
        .any(|e| {
            e.get("feedback").is_some_and(|word| word != feedback)
                || e.get("commentId").is_some_and(|target| target != id)
        })
    {
        return false;
    }
    let Ok(index) = super::entities(data) else {
        return false;
    };
    let state = index.get(&(
        "engagementToolbarStateEntityPayload",
        send.state_key.as_str(),
    ));
    if let Some(state) = state {
        let wanted = match vote {
            Vote::Like => "TOOLBAR_LIKE_STATE_LIKED",
            Vote::Dislike => "TOOLBAR_LIKE_STATE_DISLIKED",
            Vote::None => "TOOLBAR_LIKE_STATE_INDIFFERENT",
        };
        return state["likeState"] == wanted;
    }
    // Each vote request carries exactly one action. WEB can answer with
    // only its status, without even the feedback word (undo dislike).
    let single = data["actionResults"]
        .as_array()
        .is_some_and(|results| results.len() == 1 && std::ptr::eq(&results[0], result));
    result["status"] == "STATUS_SUCCEEDED"
        && (result["feedback"] == feedback
            || single
                && !index
                    .keys()
                    .any(|(kind, _)| *kind == "engagementToolbarStateEntityPayload"))
}

fn reply_target(command: &Value, send: &Submission) -> bool {
    let Some(target) = send.id.as_deref() else {
        return false;
    };
    let Some(parent) = opaque(&command["parentCommentId"]) else {
        return false;
    };
    match command.get("replyToCommentId") {
        None => parent == target,
        Some(reply_to) if reply_to == "" => parent == target,
        Some(reply_to) => {
            reply_to == target
                && (parent == target
                    || send.origin.as_ref().and_then(|o| o.parent.as_deref()) == Some(parent))
        }
    }
}

fn text_matches(
    data: &Value,
    command: &Value,
    send: &Submission,
    created: &mut Option<Comment>,
) -> bool {
    if send.action == Action::Reply && !reply_target(command, send) {
        return false;
    }
    let Ok(index) = super::entities(data) else {
        return false;
    };
    // WEB returns the new id on the view, and the reply parent on the
    // action. Its entity need not repeat the parent.
    let contents = &command["contents"];
    let thread = contents.get("commentThreadRenderer").unwrap_or(contents);
    let outer = &thread["commentViewModel"];
    let view = outer.get("commentViewModel").unwrap_or(outer);
    // Older nested post results carry only a status and an own entity.
    let legacy_post = send.action == Action::Post
        && command.get("contents").is_none()
        && command["actionResult"]["status"] == "STATUS_SUCCEEDED";
    let mut matched = index.iter().filter(|&(&(kind, key), e)| {
        let p = &e["properties"];
        let Some(id) = opaque(&p["commentId"]) else {
            return false;
        };
        if kind != "commentEntityPayload"
            || e["author"]["isCurrentUser"] != true
            || e["author"]["channelId"] != send.actor.id
            || p["content"]["content"] != send.text
            || command.get("commentId").is_some_and(|v| v != id)
        {
            return false;
        }
        if send.action == Action::Edit {
            return Some(id) == send.id.as_deref()
                && [p, command].iter().all(|v| {
                    v.get("parentCommentId")
                        .is_none_or(|parent| parent.as_str() == send.parent.as_deref())
                });
        }
        if !legacy_post
            && (view["commentId"] != id || view.get("commentKey").is_some_and(|v| v != key))
        {
            return false;
        }
        if send.action == Action::Post {
            return p.get("parentCommentId").is_none()
                && command.get("parentCommentId").is_none()
                && p.get("replyLevel").is_none_or(|v| v == 0);
        }
        Some(id) != send.id.as_deref()
            && p.get("replyLevel").is_none_or(|v| v == 1)
            && p.get("parentCommentId")
                .is_none_or(|v| Some(v) == command.get("parentCommentId"))
    });
    let Some((&(_, key), entity)) = matched.next() else {
        return false;
    };
    if matched.next().is_some() {
        return false;
    }
    if send.action != Action::Edit {
        // Use exactly the entity that proved delivery. Older results omit
        // the view key, so join it here before applying the normal row checks.
        let mut model = view.clone();
        if legacy_post {
            model = serde_json::json!({"commentId":entity["properties"]["commentId"]});
        }
        model["commentKey"] = Value::String(key.to_owned());
        let video = send.origin.as_ref().map_or("", |o| &o.video);
        let parent = command["parentCommentId"].as_str();
        let Some(mut row) = super::row(
            &serde_json::json!({"commentViewModel":model}),
            &index,
            video,
            parent,
        ) else {
            return false;
        };
        if row.author.is_empty() {
            row.author.clone_from(&send.actor.handle);
        }
        if row.when.is_empty() {
            row.when = "just now".into();
        }
        *created = Some(row);
    }
    true
}

#[cfg(test)]
pub(crate) fn outcome(data: &Value, send: &Submission) -> Outcome {
    confirmed(data, send, &mut None)
}

/// HTTP success alone never means the mutation took effect.
pub(crate) fn confirmed(data: &Value, send: &Submission, created: &mut Option<Comment>) -> Outcome {
    if super::super::signed_out_of(data) {
        return Outcome::Expired;
    }
    if data["error"].is_object() {
        return Outcome::Refused;
    }
    let key = match send.action {
        Action::Post => "createCommentAction",
        Action::Reply => "createCommentReplyAction",
        Action::Edit if send.edit_reply => "updateCommentReplyAction",
        Action::Edit => "updateCommentAction",
        Action::Delete => "removeCommentAction",
        _ => "performCommentActionResult",
    };
    let actions = ["actions", "onResponseReceivedActions"]
        .into_iter()
        .flat_map(|k| data[k].as_array().into_iter().flatten())
        .filter_map(|a| a.get(key));
    let results = data["actionResults"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            if send.action.vote().is_some() {
                Some(entry.get(key).unwrap_or(entry))
            } else {
                entry.get(key)
            }
        });
    let mut commands = actions.chain(results);
    let result = commands.next();
    if commands.next().is_some() {
        return Outcome::Unknown;
    }
    if let Err(outcome) = accepted(data, result.unwrap_or(&Value::Null), send.action) {
        return outcome;
    }
    let Some(result) = result else {
        return Outcome::Unknown;
    };
    let confirmed = if send.action.editor() {
        text_matches(data, result, send, created)
    } else if result
        .get("commentId")
        .is_some_and(|id| id.as_str() != send.id.as_deref())
    {
        false
    } else if let Some(vote) = send.action.vote() {
        vote_matches(data, result, send, vote)
    } else {
        send.id.is_some()
            && result["commentId"].as_str() == send.id.as_deref()
            && result["actionResult"]
                .get("feedback")
                .is_none_or(|word| word == "FEEDBACK_REMOVE")
    };
    if confirmed {
        Outcome::Sent
    } else {
        Outcome::Unknown
    }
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
    fn own_reply_edit_uses_its_reply_button_and_complete_original() {
        let endpoint = json!({
            "commandMetadata":{"webCommandMetadata":{"apiUrl":"/youtubei/v1/comment/update_comment_reply","sendPost":true}},
            "updateCommentReplyEndpoint":{"updateReplyParams":"save-reply"}
        });
        let mut item = json!({"menuNavigationItemRenderer":{
            "icon":{"iconType":"EDIT"},
            "navigationEndpoint":{"updateCommentReplyDialogEndpoint":{"dialog":{"commentReplyDialogRenderer":{
                "editableText":{"runs":[{"text":"@author "},{"text":"two lines\n🎵"}]},
                "replyButton":{"buttonRenderer":{"serviceEndpoint":endpoint}}
            }}}}
        }});
        let menu = |item: &Value| {
            json!({"menuCommand":{"innertubeCommand":{"menuEndpoint":{
                "menu":{"menuRenderer":{"items":[item]}}
            }}}})
        };
        assert!(!forms(&menu(&item), false).allows(Action::Edit));
        let edit = forms(&menu(&item), true);
        assert_eq!(edit.token(Action::Edit), Some("save-reply"));
        assert_eq!(edit.edit_text(), Some("@author two lines\n🎵"));
        let mut wrong = item.clone();
        let reply = &mut wrong["menuNavigationItemRenderer"]["navigationEndpoint"]["updateCommentReplyDialogEndpoint"]
            ["dialog"]["commentReplyDialogRenderer"]["replyButton"]["buttonRenderer"]["serviceEndpoint"];
        reply["commandMetadata"]["webCommandMetadata"]["apiUrl"] = json!("/other");
        assert!(!forms(&menu(&wrong), true).allows(Action::Edit));
        item["menuNavigationItemRenderer"]["icon"]["iconType"] = json!("OTHER");
        assert!(!forms(&menu(&item), true).allows(Action::Edit));
    }

    #[test]
    fn update_dialog_keeps_the_complete_editable_text_and_only_the_update_form() {
        let categories: Vec<_> = (0..8)
            .map(|category| {
                let ids: Vec<_> = (0..144).map(|n| format!("emoji-{category}-{n}")).collect();
                json!({"emojiIds":ids})
            })
            .collect();
        let dialog = json!({
            "editableText":{"runs":[{"text":"  First line\n"},{"text":"🎵 second  "}]},
            "emojiPicker":{"categories":categories},
            "submitButton":{"buttonRenderer":{"serviceEndpoint":{
                "updateCommentEndpoint":{"updateCommentParams":"update-this"}
            }}}
        });
        let mut toolbar = json!({"menuCommand":{"innertubeCommand":{"menuEndpoint":{"menu":{
            "menuRenderer":{"items":[{"menuNavigationItemRenderer":{
                "icon":{"iconType":"EDIT"},
                "navigationEndpoint":{"updateCommentDialogEndpoint":{"dialog":{"commentDialogRenderer":dialog}}}
            }}]}
        }}}}});
        assert!(!forms(&toolbar, false).allows(Action::Edit));
        let parsed = forms(&toolbar, true);
        let text = "  First line\n🎵 second  ";
        assert_eq!(parsed.edit_text(), Some(text));
        assert_eq!(parsed.token(Action::Edit), Some("update-this"));
        assert_eq!(parsed.bytes(), text.len() + "update-this".len());
        let edit_icon = "/menuCommand/innertubeCommand/menuEndpoint/menu/menuRenderer/items/0/menuNavigationItemRenderer/icon/iconType";
        *toolbar.pointer_mut(edit_icon).unwrap() = json!("OTHER");
        assert!(!forms(&toolbar, true).allows(Action::Edit));
        *toolbar.pointer_mut(edit_icon).unwrap() = json!("EDIT");
        let item = &mut toolbar["menuCommand"]["innertubeCommand"]["menuEndpoint"]["menu"]["menuRenderer"]
            ["items"][0];
        let editor = &mut item["menuNavigationItemRenderer"]["navigationEndpoint"]["updateCommentDialogEndpoint"]
            ["dialog"]["commentDialogRenderer"];
        editor["editableText"]["runs"][1] = json!({"unrecognized":{}});
        assert!(!forms(&toolbar, true).allows(Action::Edit));
    }

    #[test]
    fn brand_menus_agree_by_music_account_link_and_web_manage_link_only() {
        let id = "UCabcdefghijklmnopqrstuv";
        let header =
            json!({"accountName":{"simpleText":"Name"},"channelHandle":{"simpleText":"@test"}});
        let menu = || {
            json!({"actions":[{"openPopupAction":{"popup":{"multiPageMenuRenderer":{
                "header":{"activeAccountHeaderRenderer":header}
            }}}}]})
        };
        let mut music = menu();
        music.pointer_mut(MENU).unwrap()["sections"] = json!([{"multiPageMenuSectionRenderer":{"items":[
            {"compactLinkRenderer":{"icon":{"iconType":"ACCOUNT_BOX"},"navigationEndpoint":{"browseEndpoint":{"browseId":id}}}}
        ]}}]);
        let mut web = menu();
        let link = |channel: &str| json!({"runs":[{"navigationEndpoint":{"browseEndpoint":{"browseId":channel}}}]});
        let manage = |menu: &mut Value, channel: &str| {
            menu.pointer_mut(MENU).unwrap()["header"]["activeAccountHeaderRenderer"]["manageAccountTitle"] =
                link(channel);
        };
        let brand = crate::Identity::new(0, Some("77")).unwrap();
        assert!(actor(&music, &web, 1, brand.clone()).is_none());
        manage(&mut web, id);
        assert!(
            actor(&music, &web, 1, brand.clone())
                .is_some_and(|a| a.id == id && a.identity == brand)
        );
        manage(&mut web, "UCabcdefghijklmnopqrstuw");
        assert!(actor(&music, &web, 1, brand).is_none());
    }

    #[test]
    fn channel_creation_is_distinct_from_a_missing_or_conflicting_menu() {
        for icon in ["CREATOR_STUDIO", "ACCOUNT_BOX"] {
            let mut menu = json!({"actions":[{"openPopupAction":{"popup":{"multiPageMenuRenderer":{
                "header":{"activeAccountHeaderRenderer":{"accountName":{"simpleText":"Name"}}},
                "sections":[{"multiPageMenuSectionRenderer":{"items":[{"compactLinkRenderer":{
                    "icon":{"iconType":icon},"navigationEndpoint":{"channelCreationFormEndpoint":{}}
                }}]}}]
            }}}}]});
            assert!(needs_channel(&menu));
            assert!(channel(&menu).is_none());
            menu.pointer_mut(MENU).unwrap()["sections"] = json!([]);
            assert!(!needs_channel(&menu));
            let header = json!({"channelHandle":{"simpleText":"@test"},"manageAccountTitle":{"runs":[{
                "navigationEndpoint":{"browseEndpoint":{"browseId":"UCabcdefghijklmnopqrstuv"}}
            }]}});
            menu.pointer_mut(MENU).unwrap()["header"]["activeAccountHeaderRenderer"] = header;
            assert!(matches_channel(&menu, "UCabcdefghijklmnopqrstuv"));
            menu.pointer_mut(MENU).unwrap()["header"]["activeAccountHeaderRenderer"]["channelId"] =
                json!("UCabcdefghijklmnopqrstuw");
            assert!(channel(&menu).is_none());
        }
    }

    #[test]
    fn an_account_without_a_channel_is_told_by_the_music_menu() {
        let menu = |header: Value, link: Value| {
            json!({"actions":[{"openPopupAction":{"popup":{"multiPageMenuRenderer":{
                "header":{"activeAccountHeaderRenderer":header},
                "sections":[{"multiPageMenuSectionRenderer":{"items":[{"compactLinkRenderer":link}]}}]
            }}}}]})
        };
        let name = json!({"accountName":{"simpleText":"Name"}});
        let create = json!({"icon":{"iconType":"ACCOUNT_BOX"},"navigationEndpoint":{"channelCreationFormEndpoint":{}}});
        let other = json!({"icon":{"iconType":"SWITCH_ACCOUNTS"},"navigationEndpoint":{"getAccountSwitcherEndpoint":{}}});
        let music = menu(name.clone(), create);
        let web = menu(name.clone(), other.clone());
        assert!(no_channel(&music, &web));
        assert!(!no_channel(&web, &web), "nobody said there is none");
        assert!(!no_channel(&music, &json!({})), "no answer from YouTube");
        for header in [
            json!({"accountName":{"simpleText":"Name"},"channelHandle":{"simpleText":"@name"}}),
            json!({"accountName":{"simpleText":"Name"},"channelId":"UCabcdefghijklmnopqrstuv"}),
        ] {
            assert!(!no_channel(&music, &menu(header, other.clone())));
        }
    }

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

    #[test]
    fn blank_handle_and_non_https_actor_photo_are_rejected() {
        let id = "UCabcdefghijklmnopqrstuv";
        let menu = |handle: &str, photo: &str| {
            json!({"actions":[{"openPopupAction":{"popup":{"multiPageMenuRenderer":{"header":{"activeAccountHeaderRenderer":{
                "accountName":{"simpleText":"Name"},
                "channelHandle":{"simpleText":handle},
                "channelId":id,
                "accountPhoto":{"thumbnails":[{"url":photo}]}
            }}}}}}]})
        };
        for bad_handle in ["@ ", "@\u{200b}", "@\t", "@mira\u{200b} "] {
            let m = menu(bad_handle, "https://yt3.ggpht.com/a");
            assert!(
                actor(&m, &m, 1, Default::default()).is_none(),
                "handle {bad_handle:?} should be rejected"
            );
        }
        let m = menu("@mira", "file:///etc/passwd");
        let a = actor(&m, &m, 1, Default::default()).unwrap();
        assert_eq!(a.photo, None);
    }

    proptest::proptest! {
        #[test]
        fn forms_keep_mention_single_line_and_bounded(
            mention in proptest::prelude::any::<String>(),
            own in proptest::bool::ANY,
        ) {
            let toolbar = json!({
                "replyCommand": {
                    "innertubeCommand": {
                        "createCommentReplyDialogEndpoint": {
                            "dialog": {
                                "commentReplyDialogRenderer": {
                                    "editableText": {"simpleText": mention},
                                    "replyButton": {
                                        "buttonRenderer": {
                                            "serviceEndpoint": {
                                                "createCommentReplyEndpoint": {"createReplyParams": "r"}
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            });
            let parsed = forms(&toolbar, own);
            let m = parsed.mention();
            proptest::prop_assert!(m.chars().count() <= 128);
            proptest::prop_assert!(
                !m.chars().any(|c| c.is_control() || crate::comments::is_bidi(c))
            );
        }
    }
}
