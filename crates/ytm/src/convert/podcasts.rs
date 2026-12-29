//! Only cards in the signed playlist grid, never nested recommendations,
//! menu targets or single saved videos.
use featherplay_core::model::PlaylistId;
use serde_json::Value;

use super::playlists::find_first;
use super::{best_raw, check_error, json, logged_in_of};
use crate::{ApiError, PlaylistSummary};

pub(crate) struct WebPage {
    pub rows: Vec<PlaylistSummary>,
    pub next: Option<String>,
    /// No list was left out that we couldn't read.
    pub complete: bool,
    pub known: usize,
    pub strangers: usize,
}

pub(crate) fn web_lists(raw: &str) -> Result<WebPage, ApiError> {
    let v = json(raw)?;
    check_error(&v)?;
    if logged_in_of(&v) == Some(false) {
        return Err(ApiError::AuthExpired);
    }
    let grid = v.get("contents").and_then(|contents| {
        find_first(contents, "richGridRenderer")
            .and_then(|g| g.get("contents"))
            .or_else(|| find_first(contents, "gridRenderer")?.get("items"))
    });
    if grid.is_none()
        && let Some(message) = v
            .get("contents")
            .and_then(|c| find_first(c, "messageRenderer"))
        && let Some(text) = super::text(message.get("text"))
        && matches!(
            text.trim()
                .trim_end_matches('.')
                .to_ascii_lowercase()
                .as_str(),
            "empty"
                | "no playlists"
                | "no playlists yet"
                | "you have no playlists"
                | "you don't have any playlists"
                | "you don't have any playlists yet"
        )
    {
        return Ok(WebPage {
            rows: Vec::new(),
            next: None,
            complete: true,
            known: 0,
            strangers: 0,
        });
    }
    let items = grid
        .or_else(|| find_first(&v, "appendContinuationItemsAction")?.get("continuationItems"))
        .and_then(Value::as_array)
        .ok_or_else(|| ApiError::Parse("missing saved playlist grid".into()))?;
    let mut rows = Vec::new();
    let mut next = None;
    let (mut known, mut unknown) = (0, Vec::new());
    for item in items {
        if let Some(more) = item.get("continuationItemRenderer") {
            let token = find_first(more, "continuationCommand")
                .and_then(|c| c.get("token")?.as_str())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| ApiError::Parse("missing saved playlist continuation".into()))?;
            next = Some(token.to_owned());
            continue;
        }
        let content = item.pointer("/richItemRenderer/content").unwrap_or(item);
        let row = &content["lockupViewModel"];
        match row["contentType"].as_str() {
            Some(kind @ ("LOCKUP_CONTENT_TYPE_PODCAST" | "LOCKUP_CONTENT_TYPE_PLAYLIST")) => {
                // Music supplies its own lists and albums. Their presence
                // says nothing about the completeness of the web grid.
                if row["contentId"].as_str().is_some_and(|id| {
                    matches!(id, "WL" | "YS")
                        || !id.starts_with("VL") && super::account_playlist(id)
                        || !id.starts_with("PL") && super::shaped_playlist(id)
                }) {
                    known += 1;
                    continue;
                }
                match list(row, kind == "LOCKUP_CONTENT_TYPE_PODCAST") {
                    Some(card) => {
                        known += 1;
                        rows.push(card);
                    }
                    None => unknown.push((entry_kind(item, row), names_list(item))),
                }
            }
            Some("LOCKUP_CONTENT_TYPE_VIDEO") => known += 1,
            _ => unknown.push((entry_kind(item, row), names_list(item))),
        }
    }
    if !unknown.is_empty() {
        log::warn!(
            "ytm: {} unrecognised web playlist entries: {}",
            unknown.len(),
            unknown
                .iter()
                .take(3)
                .map(|(kind, list)| format!("{kind}{}", if *list { " list" } else { "" }))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    Ok(WebPage {
        rows,
        next,
        // A stranger without a list's ID can't be a saved list we failed to read.
        complete: !unknown.iter().any(|(_, list)| *list),
        known,
        strangers: unknown.len(),
    })
}

/// Whether an entry carries the ID of a list, as every saved list and show does.
fn names_list(v: &Value) -> bool {
    match v {
        // On its own, as a page's ID or in a link.
        Value::String(s) => s
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_')
            .map(super::saved_playlist_id)
            .any(|id| id.starts_with("PL") && super::shaped_playlist(id)),
        Value::Array(all) => all.iter().any(names_list),
        Value::Object(all) => all.values().any(names_list),
        _ => false,
    }
}

/// What an unknown entry is, without its title or whole ID, for the log.
fn entry_kind(item: &Value, row: &Value) -> String {
    let short = |s: &str, n| {
        s.chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
            .take(n)
            .collect::<String>()
    };
    let content = item.pointer("/richItemRenderer/content").unwrap_or(item);
    let name = content
        .as_object()
        .and_then(|o| o.keys().next())
        .map_or("empty", String::as_str);
    let id = row["contentId"].as_str().unwrap_or_default();
    format!(
        "{} {} {}+{}",
        short(name, 40),
        short(row["contentType"].as_str().unwrap_or("untyped"), 48),
        short(id, 2),
        id.len()
    )
}

fn list(row: &Value, show: bool) -> Option<PlaylistSummary> {
    let bare = row["contentId"].as_str()?;
    let id = format!("MPSP{bare}");
    if !super::search::public_show(&id) {
        return None;
    }
    let about = row.pointer("/metadata/lockupMetadataViewModel")?;
    let text = |path| {
        let value = about.pointer(path)?.as_str()?.trim();
        (!value.is_empty()).then(|| value.to_owned())
    };
    Some(PlaylistSummary {
        id: PlaylistId(if show { id } else { bare.to_owned() }),
        title: text("/title/content")?,
        author: text("/metadata/contentMetadataViewModel/metadataRows/0/metadataParts/0/text/content"),
        thumbnail: best_raw(row.pointer("/contentImage/collectionThumbnailViewModel/primaryThumbnail/thumbnailViewModel/image/sources")),
        count: None,
        views: None,
        avatar: None,
        web_only: !show,
        owned: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use serde_json::json;

    #[test]
    fn only_a_show_in_the_grid_supplies_its_title_maker_and_cover() {
        for page in [
            json!({"contents":{"messageRenderer":{"text":{"simpleText":"Empty"}}}}),
            json!({"contents":{"richGridRenderer":{"contents":[]}}}),
        ] {
            let empty = web_lists(&page.to_string()).unwrap();
            assert!(empty.rows.is_empty() && empty.next.is_none() && empty.complete);
        }
        let unknown = json!({"contents":{"messageRenderer":{"text":{"simpleText":"Try again"}}}});
        assert!(web_lists(&unknown.to_string()).is_err());
        let model = json!({
            "contentType":"LOCKUP_CONTENT_TYPE_PODCAST", "contentId":"PLSoundings123",
            "metadata":{"lockupMetadataViewModel":{
                "title":{"content":" Soundings "},
                "metadata":{"contentMetadataViewModel":{"metadataRows":[
                    {"metadataParts":[{"text":{"content":" Harbour Radio "}}]}
                ]}}
            }},
            "contentImage":{"collectionThumbnailViewModel":{"primaryThumbnail":{
                "thumbnailViewModel":{"image":{"sources":[
                    {"url":"small","width":240},{"url":"large","width":720}
                ]}}
            }}}
        });
        let page = json!({"contents":{"richGridRenderer":{"contents":[
            {"richItemRenderer":{"content":{"lockupViewModel":model}}},
            {"otherRenderer":{"lockupViewModel":model}},
            {"lockupViewModel":{"contentType":"LOCKUP_CONTENT_TYPE_VIDEO"}}
        ]}}});
        let WebPage {
            rows,
            next,
            complete,
            ..
        } = web_lists(&page.to_string()).unwrap();
        assert!(!complete, "unknown entries cannot confirm a removal");
        assert_eq!(next, None);
        let [one] = rows.as_slice() else {
            panic!("expected exactly one show")
        };
        assert_eq!(one.id.0, "MPSPPLSoundings123");
        assert_eq!(one.title, "Soundings");
        assert_eq!(one.author.as_deref(), Some("Harbour Radio"));
        assert_eq!(one.thumbnail.as_deref(), Some("large"));
        assert!(!one.owned);
    }

    #[test]
    fn an_unknown_entry_is_named_without_its_title_or_whole_id() {
        let item = json!({"richItemRenderer":{"content":{"lockupViewModel":{
            "contentType":"LOCKUP_CONTENT_TYPE_COURSE", "contentId":"ECprivate12345",
            "metadata":{"lockupMetadataViewModel":{"title":{"content":"My evening class"}}}
        }}}});
        let row = &item["richItemRenderer"]["content"]["lockupViewModel"];
        assert_eq!(
            entry_kind(&item, row),
            "lockupViewModel LOCKUP_CONTENT_TYPE_COURSE EC+14"
        );
        assert_eq!(entry_kind(&json!({}), &Value::Null), "empty untyped +0");
    }

    #[test]
    fn music_lists_and_automatic_feeds_do_not_make_the_web_grid_partial() {
        let item = |id: &str| {
            json!({"lockupViewModel":{
                "contentId":id, "contentType":"LOCKUP_CONTENT_TYPE_PLAYLIST",
                "metadata":{"lockupMetadataViewModel":{"title":{"content":"Local test"}}}
            }})
        };
        let grid = |ids: &[&str]| {
            let cards = ids.iter().copied().map(item).collect::<Vec<_>>();
            web_lists(&json!({"contents":{"gridRenderer":{"items":cards}}}).to_string())
        };
        let other = [
            "RDCLAK5uy_music",
            "OLAK5uy_album",
            "RDmix01234567",
            "SE",
            "RDPN",
            "UUchannel1234",
            "FLchannel1234",
            "LM",
            "LL",
            "WL",
            "YS",
        ];
        for id in other {
            let mixed = grid(&["PLAfternoon123", id]).unwrap();
            assert!(mixed.complete, "{id}");
            assert_eq!(mixed.rows.len(), 1);
            assert_eq!(mixed.rows[0].id.0, "PLAfternoon123");
        }
        let empty = grid(&other).unwrap();
        assert!(empty.complete && empty.rows.is_empty());
        // A stranger can't be a list we failed to read, but a page of nothing
        // else may be a new answer we don't understand.
        for stranger in ["", "PL", "RDmix/1234567", "VLSE", "ZZunknown1234"] {
            let mixed = grid(&["PLAfternoon123", stranger]).unwrap();
            assert!(mixed.complete && mixed.known == 1, "{stranger}");
            assert_eq!(grid(&[stranger]).unwrap().known, 0, "{stranger}");
        }
        // YouTube's own list, which opens the playlist its first video is from.
        let mut own = item("YS");
        own["lockupViewModel"]["rendererContext"] =
            json!({"watchEndpoint":{"videoId":"abc","playlistId":"PLEvening12345"}});
        let page = json!({"contents":{"gridRenderer":{"items":[item("PLAfternoon123"),own]}}});
        let page = web_lists(&page.to_string()).unwrap();
        assert!(page.complete && page.rows.len() == 1);
        // YouTube's own list, which opens the playlist its first video is from.
        let mut own = item("YS");
        own["lockupViewModel"]["rendererContext"] =
            json!({"watchEndpoint":{"videoId":"abc","playlistId":"PLEvening12345"}});
        let page = json!({"contents":{"gridRenderer":{"items":[item("PLAfternoon123"),own]}}});
        let page = web_lists(&page.to_string()).unwrap();
        assert!(page.complete && page.rows.len() == 1);
        let mut untitled = item("PLEvening12345");
        untitled["lockupViewModel"]["metadata"] = json!({});
        let opens = |to: &str| json!({"newRenderer":{"open":to}});
        for entry in [
            untitled,
            opens("VLPLEvening12345"),
            opens("MPSPPLEvening12345"),
            opens("/playlist?list=PLEvening12345&pp=1"),
        ] {
            let page =
                json!({"contents":{"gridRenderer":{"items":[item("PLAfternoon123"),entry]}}});
            let page = web_lists(&page.to_string()).unwrap();
            assert!(!page.complete && page.known == 1, "a list we couldn't read");
        }
    }

    #[test]
    fn ordinary_web_playlists_survive_alongside_marked_shows() {
        let item = |id: &str, kind: &str| {
            json!({"richItemRenderer":{"content":{"lockupViewModel":{
                "contentId":id, "contentType":format!("LOCKUP_CONTENT_TYPE_{kind}"),
                "metadata":{"lockupMetadataViewModel":{"title":{"content":"An afternoon of talks"}}}
            }}}})
        };
        let page = json!({"contents":{"richGridRenderer":{"contents":[
            item("WL","PLAYLIST"),item("LL","PLAYLIST"),
            item("PLAfternoon123","PLAYLIST"),item("PLSoundings123","PODCAST"),
            item("PLAfternoon123","VIDEO"),
        ]}}});
        let rows = web_lists(&page.to_string()).unwrap().rows;
        assert_eq!(
            rows.iter().map(|p| p.id.0.as_str()).collect::<Vec<_>>(),
            ["PLAfternoon123", "MPSPPLSoundings123"]
        );
        assert!(rows.iter().all(|p| !p.owned));
    }

    proptest! {
        #[test]
        fn only_bare_playlist_ids_enter_the_two_distinct_lists(
            suffix in "[a-zA-Z0-9_-]{11,62}", title in "[A-Za-z][A-Za-z ]{0,30}",
            other in ".{0,16}",
        ) {
            let bare = format!("PL{suffix}");
            let card = |id: &str, kind: &str| json!({"lockupViewModel":{
                "contentId":id, "contentType":format!("LOCKUP_CONTENT_TYPE_{kind}"),
                "metadata":{"lockupMetadataViewModel":{"title":{"content":title}}}
            }});
            let page = json!({"contents":{"gridRenderer":{"items":[
                card(&bare,"PLAYLIST"),card(&format!("VL{bare}"),"PODCAST"),
                card(&format!("{bare}/{other}"),"PODCAST"),card(&bare,"PODCAST"),
                card(&bare,"VIDEO")
            ]}}});
            let rows = web_lists(&page.to_string()).unwrap().rows;
            prop_assert_eq!(rows.len(), 2);
            prop_assert_eq!(&rows[0].id.0, &bare);
            prop_assert!(rows[0].web_only && !rows[1].web_only);
            prop_assert_eq!(&rows[1].id.0, &format!("MPSP{bare}"));
            prop_assert_eq!(&rows[1].title, title.trim());
        }
    }
}
