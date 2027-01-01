//! Account

use serde_json::Value;

use super::playlists::find_first;
use super::{best_raw, check_error, json, logged_in_of, non_empty, strip_xssi, text, walk};
use crate::{AccountIdentity, AccountInfo, ApiError};

const ACCOUNT_HEADER: &str =
    "/actions/0/openPopupAction/popup/multiPageMenuRenderer/header/activeAccountHeaderRenderer";
const SWITCHER_SECTIONS: &str =
    "/actions/0/getMultiPageMenuAction/menu/multiPageMenuRenderer/sections";

/// The account menu's header: name, handle and the widest photo. A signed-out
/// response is `AuthExpired`; an empty name is a parse error.
pub fn account_info(raw: &str) -> Result<AccountInfo, ApiError> {
    let v = json(raw)?;
    check_error(&v)?;
    let header = v
        .pointer(ACCOUNT_HEADER)
        .or_else(|| find_first(&v, "activeAccountHeaderRenderer"));
    let Some(header) = header else {
        return Err(match logged_in_of(&v) {
            Some(false) => ApiError::AuthExpired,
            _ => ApiError::Parse("account menu has no account header".into()),
        });
    };
    let name = text(header.get("accountName"))
        .and_then(non_empty)
        .ok_or_else(|| ApiError::Parse("account menu has no account name".into()))?;
    Ok(AccountInfo {
        name,
        handle: text(header.get("channelHandle")).and_then(non_empty),
        photo: best_raw(header.pointer("/accountPhoto/thumbnails")),
    })
}

/// What an account check (the switcher, or the account menu) says about the session:
/// `Some(false)` for a refusal, a signed-out reply or one that lists no account, `Some(true)`
/// when it lists one, None for an answer that isn't the endpoint's (a page, another error).
pub(crate) fn account_check(raw: &str) -> Option<bool> {
    let body = strip_xssi(raw);
    let v: Value = serde_json::from_str(body).ok()?;
    if let Some(error) = v.get("error") {
        let code = error.get("code").and_then(Value::as_u64);
        return matches!(code, Some(401 | 403)).then_some(false);
    }
    if super::signed_out_of(v.get("data").unwrap_or(&v)) {
        return Some(false);
    }
    if accounts(body, &crate::Identity::default()).is_ok() || account_info(body).is_ok() {
        return Some(true);
    }
    // No account listed: signed out only when the reply is the endpoint's own (the
    // switcher's `SUCCESS` with its data, or a response context); any other JSON is an
    // answer we don't know.
    let switcher =
        v.get("code").and_then(Value::as_str) == Some("SUCCESS") && v.get("data").is_some();
    let data = v.get("data").unwrap_or(&v);
    (switcher || data.get("responseContext").is_some()).then_some(false)
}

/// The reply that both `accounts` and `whose` read. Signed out it is `AuthExpired`.
fn switcher(raw: &str) -> Result<Value, ApiError> {
    // The endpoint answers with the anti-JSON-hijacking prefix `)]}'` on its own line.
    let v = json(strip_xssi(raw))?;
    check_error(&v)?;
    let data = v.get("data").unwrap_or(&v);
    let logged_out = data
        .pointer("/responseContext/mainAppWebResponseContext/loggedOut")
        .and_then(Value::as_bool);
    if logged_out == Some(true) {
        return Err(ApiError::AuthExpired);
    }
    Ok(v)
}

/// The Google account id carried by a `datasyncId` ("user||", or "brand||user").
fn datasync_user(id: &str) -> Option<&str> {
    let user = match id.split_once("||") {
        Some((user, "")) | Some((_, user)) => user,
        None => id,
    };
    (!user.is_empty()).then_some(user)
}

/// The account that `current` is, by the id that the service has for it, and by the brand
/// account's: the same whatever its place among the signed-in ones is, and after every
/// sign-in.
pub fn whose(raw: &str, current: &crate::Identity) -> Result<String, ApiError> {
    let v = switcher(raw)?;
    let data = v.get("data").unwrap_or(&v);
    let id = data.pointer("/responseContext/mainAppWebResponseContext/datasyncId");
    let Some(user) = id.and_then(Value::as_str).and_then(datasync_user) else {
        return Err(ApiError::Parse("no id of the account".into()));
    };
    Ok(match current.page_id() {
        Some(brand) => format!("{user}/{brand}"),
        None => user.to_owned(),
    })
}

/// The account switcher (`getAccountSwitcherEndpoint`): every identity it lists, in its
/// order, once each. The Google account index comes from each item's sign-in URL
/// (`authuser`), the brand account from its `pageIdToken`. `current` is the identity the
/// request was sent as: it is the active one when listed; without a saved identity, the
/// Google account the session actually acts as (never a brand account suggested by the
/// switcher, since default requests carry no `X-Goog-PageId`), else the server's selection.
/// Disabled items are left out. A signed-out response is `AuthExpired`.
pub fn accounts(raw: &str, current: &crate::Identity) -> Result<Vec<AccountIdentity>, ApiError> {
    let v = switcher(raw)?;
    let data = v.get("data").unwrap_or(&v);
    let mut sections: Vec<&Value> = Vec::new();
    match data.pointer(SWITCHER_SECTIONS).and_then(Value::as_array) {
        Some(list) => sections.extend(
            list.iter()
                .filter_map(|s| s.get("accountSectionListRenderer")),
        ),
        None => walk(data, &mut |key, val| {
            if key == "accountSectionListRenderer" {
                sections.push(val);
            }
        }),
    }
    let mut out: Vec<AccountIdentity> = Vec::new();
    let mut datasyncs: Vec<Option<String>> = Vec::new();
    let mut selected = Vec::new();
    for section in sections {
        let section_email =
            text(section.pointer("/header/googleAccountHeaderRenderer/email")).and_then(non_empty);
        let groups = section.get("contents").and_then(Value::as_array);
        for group in groups.into_iter().flatten() {
            let Some(group) = group.get("accountItemSectionRenderer") else {
                continue;
            };
            let email = text(group.pointer("/header/accountItemSectionHeaderRenderer/title"))
                .and_then(non_empty)
                .or_else(|| section_email.clone());
            let items = group.get("contents").and_then(Value::as_array);
            for item in items.into_iter().flatten() {
                let Some(item) = item.get("accountItem") else {
                    continue;
                };
                let flag = |k: &str| item.get(k).and_then(Value::as_bool).unwrap_or(false);
                if flag("isDisabled") {
                    continue;
                }
                let Some(name) = text(item.get("accountName")).and_then(non_empty) else {
                    continue;
                };
                let is_selected = flag("isSelected");
                let (Some(identity), datasync) = switcher_identity(item, is_selected) else {
                    continue;
                };
                let premium = premium(item);
                if let Some(seen) = out.iter().position(|a| a.identity == identity) {
                    out[seen].premium = out[seen].premium.max(premium);
                    if is_selected {
                        selected.push(seen);
                    }
                    if datasyncs[seen].is_none() {
                        datasyncs[seen] = datasync;
                    }
                    continue;
                }
                if is_selected {
                    selected.push(out.len());
                }
                datasyncs.push(datasync);
                out.push(AccountIdentity {
                    name,
                    handle: text(item.get("channelHandle")).and_then(non_empty),
                    byline: text(item.get("accountByline")).and_then(non_empty),
                    has_channel: flag("hasChannel"),
                    premium,
                    photo: best_raw(item.pointer("/accountPhoto/thumbnails")),
                    account: email.clone(),
                    active: false,
                    identity,
                });
            }
        }
    }
    if out.is_empty() {
        return Err(ApiError::Parse("account switcher lists no accounts".into()));
    }
    let explicit = (!current.is_default())
        .then(|| out.iter().position(|a| &a.identity == current))
        .flatten();
    if let Some(i) = explicit {
        out[i].active = true;
    } else if current.is_default() {
        // Without a saved identity, requests send no X-Goog-PageId and act as the Google
        // account itself (`page_id == None`), even when the switcher selects a brand account.
        let response_user = data
            .pointer("/responseContext/mainAppWebResponseContext/datasyncId")
            .and_then(Value::as_str)
            .and_then(datasync_user);
        let matches_response = |i: usize| match (
            response_user,
            datasyncs[i].as_deref().and_then(datasync_user),
        ) {
            (Some(want), Some(got)) => got == want,
            _ => true,
        };
        let acting = response_user
            .and_then(|user| {
                out.iter().zip(&datasyncs).position(|(a, token)| {
                    a.identity.page_id().is_none()
                        && token.as_deref().and_then(datasync_user) == Some(user)
                })
            })
            .or_else(|| {
                let first = *selected.first()?;
                let auth_user = out[first].identity.auth_user()?;
                out[first].identity.page_id()?;
                out.iter()
                    .position(|a| {
                        a.identity.auth_user() == Some(auth_user) && a.identity.page_id().is_none()
                    })
                    .filter(|&i| matches_response(i))
            });
        match acting {
            Some(i) => out[i].active = true,
            None => {
                for i in selected {
                    if matches_response(i) {
                        out[i].active = true;
                    }
                }
            }
        }
    } else {
        for i in selected {
            out[i].active = true;
        }
    }
    Ok(out)
}

/// Free accounts have no badge on an otherwise complete switcher row. An
/// incomplete row or an unfamiliar plan must not erase a previous answer.
fn premium(item: &Value) -> Option<bool> {
    let Some(status) = item.get("unlimitedStatus") else {
        return ["isSelected", "isDisabled", "hasChannel"]
            .iter()
            .all(|key| item[*key].is_boolean())
            .then_some(false);
    };
    let badges = status.as_array()?;
    if badges.is_empty() {
        return Some(false);
    }
    badges
        .iter()
        .any(|badge| {
            matches!(
                text(Some(badge)).as_deref(),
                Some("YouTube Premium" | "YouTube Music Premium" | "Music Premium")
            )
        })
        .then_some(true)
}

/// An item's identity and `datasyncIdToken`: `authuser` from its sign-in URL, the page id
/// from its `pageIdToken` (or the URL's `pageid`). Without an index, only the server's own
/// selection is usable (as the default identity).
fn switcher_identity(item: &Value, selected: bool) -> (Option<crate::Identity>, Option<String>) {
    let tokens = item
        .pointer("/serviceEndpoint/selectActiveIdentityEndpoint/supportedTokens")
        .and_then(Value::as_array);
    let mut page_id = None;
    let mut signin = None;
    let mut datasync = None;
    for t in tokens.into_iter().flatten() {
        if let Some(p) = t.pointer("/pageIdToken/pageId").and_then(Value::as_str) {
            page_id = Some(p.to_string());
        }
        if let Some(u) = t
            .pointer("/accountSigninToken/signinUrl")
            .and_then(Value::as_str)
        {
            signin = Some(u);
        }
        if let Some(d) = t
            .pointer("/datasyncIdToken/datasyncIdToken")
            .and_then(Value::as_str)
        {
            datasync = Some(d.to_string());
        }
    }
    let page_id = page_id.or_else(|| signin.and_then(|u| query_param(u, "pageid")));
    let identity = match signin
        .and_then(|u| query_param(u, "authuser"))
        .and_then(|u| u.parse::<u32>().ok())
    {
        Some(user) => crate::Identity::new(user, page_id.as_deref()),
        None if selected && page_id.is_none() => Some(crate::Identity::default()),
        None => None,
    };
    (identity, datasync)
}

/// The first `name=value` in a URL's query string, undecoded.
fn query_param(url: &str, name: &str) -> Option<String> {
    let query = url.split_once('?')?.1;
    let query = query.split('#').next().unwrap_or_default();
    query
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Identity;
    use proptest::prelude::*;
    use serde_json::json;

    fn item_json(
        name: &str,
        auth_user: u32,
        page_id: Option<&str>,
        datasync_token: Option<&str>,
        selected: bool,
        disabled: bool,
    ) -> Value {
        let mut tokens = vec![json!({
            "accountSigninToken": {
                "signinUrl": match page_id {
                    Some(p) => format!("/signin?authuser={auth_user}&pageid={p}"),
                    None => format!("/signin?authuser={auth_user}"),
                }
            }
        })];
        if let Some(p) = page_id {
            tokens.push(json!({ "pageIdToken": { "pageId": p } }));
        }
        if let Some(t) = datasync_token {
            tokens.push(json!({ "datasyncIdToken": { "datasyncIdToken": t } }));
        }
        json!({
            "accountItem": {
                "accountName": { "simpleText": name },
                "isSelected": selected,
                "isDisabled": disabled,
                "hasChannel": true,
                "serviceEndpoint": {
                    "selectActiveIdentityEndpoint": { "supportedTokens": tokens }
                }
            }
        })
    }

    proptest! {
        #[test]
        fn accounts_and_whose_never_panic_and_never_attribute_to_another_account(
            junk in any::<String>(),
            logged_out in any::<bool>(),
            xssi in any::<bool>(),
            // (auth_user, has_brand, disabled, brand_disabled, has_token, selected_mask)
            specs in prop::collection::vec(
                (0u32..10, any::<bool>(), any::<bool>(), any::<bool>(), any::<bool>(), 0u8..4),
                1..5,
            ),
            // 0 = missing, 1 = user|| for slot, 2 = brand||user for slot, 3 = unlisted user||, 4 = "||"
            response_kind in 0u8..5,
            response_slot in 0usize..5,
            explicit_brand in prop::option::of("[0-9]{4,12}"),
        ) {
            let current = match &explicit_brand {
                Some(b) => Identity::new(0, Some(b)).unwrap(),
                None => Identity::default(),
            };
            if let Ok(list) = accounts(&junk, &current) {
                prop_assert!(!list.is_empty());
                let unique: std::collections::HashSet<_> = list.iter().map(|a| &a.identity).collect();
                prop_assert_eq!(unique.len(), list.len());
            }
            if let Ok(owner) = whose(&junk, &current) {
                prop_assert!(!owner.is_empty());
                if let Some(b) = current.page_id() {
                    let suffix = format!("/{b}");
                    prop_assert!(owner.ends_with(&suffix));
                }
            }

            // Build a structured switcher with distinct Google users per slot.
            let mut items = Vec::new();
            let mut expected_owner: std::collections::HashMap<Identity, Option<String>> =
                std::collections::HashMap::new();
            let mut used_auth = std::collections::HashSet::new();
            let mut users = Vec::new();
            for (idx, (auth, has_brand, disabled, brand_disabled, has_token, sel)) in
                specs.into_iter().enumerate()
            {
                if !used_auth.insert(auth) {
                    continue;
                }
                let user = format!("10000000000000000000{}", idx + 1);
                let brand = format!("20000000000000000000{}", idx + 1);
                users.push((auth, user.clone(), brand.clone(), disabled, has_token));

                let google_tok = has_token.then(|| format!("{user}||"));
                items.push(item_json(
                    &format!("User {idx}"),
                    auth,
                    None,
                    google_tok.as_deref(),
                    sel & 1 != 0,
                    disabled,
                ));
                if !disabled {
                    expected_owner.insert(
                        Identity::new(auth, None).unwrap(),
                        has_token.then(|| user.clone()),
                    );
                }
                if has_brand {
                    let brand_tok = has_token.then(|| format!("{brand}||{user}"));
                    items.push(item_json(
                        &format!("Brand {idx}"),
                        auth,
                        Some(&brand),
                        brand_tok.as_deref(),
                        sel & 2 != 0,
                        brand_disabled,
                    ));
                    if !brand_disabled {
                        expected_owner.insert(
                            Identity::new(auth, Some(&brand)).unwrap(),
                            has_token.then(|| user.clone()),
                        );
                    }
                }
            }
            prop_assume!(!users.is_empty());

            let chosen = &users[response_slot % users.len()];
            let (datasync_val, named_user): (Option<String>, Option<String>) = match response_kind {
                0 => (None, None),
                1 => (Some(format!("{}||", chosen.1)), Some(chosen.1.clone())),
                2 => (
                    Some(format!("{}||{}", chosen.2, chosen.1)),
                    Some(chosen.1.clone()),
                ),
                3 => (
                    Some("999999999999999999999||".into()),
                    Some("999999999999999999999".into()),
                ),
                _ => (Some("||".into()), None),
            };

            let mut ctx = serde_json::Map::new();
            ctx.insert("loggedOut".into(), json!(logged_out));
            if let Some(ds) = &datasync_val {
                ctx.insert("datasyncId".into(), json!(ds));
            }
            let doc = json!({
                "code": "SUCCESS",
                "data": {
                    "responseContext": { "mainAppWebResponseContext": Value::Object(ctx) },
                    "actions": [{
                        "getMultiPageMenuAction": {
                            "menu": {
                                "multiPageMenuRenderer": {
                                    "sections": [{
                                        "accountSectionListRenderer": {
                                            "contents": [{
                                                "accountItemSectionRenderer": {
                                                    "contents": items
                                                }
                                            }]
                                        }
                                    }]
                                }
                            }
                        }
                    }]
                }
            });
            let raw = if xssi {
                format!(")]}}'\n{doc}")
            } else {
                doc.to_string()
            };

            let got_whose = whose(&raw, &current);
            let got_accounts = accounts(&raw, &Identity::default());

            if logged_out {
                prop_assert_eq!(got_whose, Err(ApiError::AuthExpired));
                prop_assert_eq!(got_accounts, Err(ApiError::AuthExpired));
                return Ok(());
            }

            match &named_user {
                Some(u) => {
                    let want = match current.page_id() {
                        Some(b) => format!("{u}/{b}"),
                        None => u.clone(),
                    };
                    prop_assert_eq!(got_whose, Ok(want));
                }
                None => prop_assert!(matches!(got_whose, Err(ApiError::Parse(_)))),
            }

            if expected_owner.is_empty() {
                prop_assert!(matches!(got_accounts, Err(ApiError::Parse(_))));
                return Ok(());
            }
            let list = got_accounts.expect("enabled accounts must parse");
            prop_assert_eq!(list.len(), expected_owner.len());
            if let Some(want_user) = &named_user {
                let want_google = users.iter().find(|(_, u, _, disabled, has_tok)| {
                    u == want_user && !disabled && *has_tok
                });
                if let Some((auth, ..)) = want_google {
                    let active: Vec<_> = list.iter().filter(|a| a.active).collect();
                    prop_assert_eq!(active.len(), 1);
                    prop_assert_eq!(&active[0].identity, &Identity::new(*auth, None).unwrap());
                }
                // An answer must never be attributed to another account than the one named in datasyncId.
                for acc in list.iter().filter(|a| a.active) {
                    if let Some(Some(owner)) = expected_owner.get(&acc.identity) {
                        prop_assert_eq!(owner, want_user);
                    }
                }
            }
        }
    }
}
