//! Only shows from the signed-in playlist grid. A nested recommendation, menu
//! or single saved video is not a show in the library.
use featherplay_core::model::PlaylistId;
use serde_json::Value;

use super::playlists::find_first;
use super::{best_raw, check_error, json, logged_in_of};
use crate::{ApiError, PlaylistSummary};

pub(crate) fn web_podcasts(raw: &str) -> Result<(Vec<PlaylistSummary>, Option<String>), ApiError> {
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
        return Ok((Vec::new(), None));
    }
    let items = grid
        .or_else(|| find_first(&v, "appendContinuationItemsAction")?.get("continuationItems"))
        .and_then(Value::as_array)
        .ok_or_else(|| ApiError::Parse("missing saved playlist grid".into()))?;
    let mut rows = Vec::new();
    let mut next = None;
    let mut unknown = 0;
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
            Some("LOCKUP_CONTENT_TYPE_PODCAST") => match show(row) {
                Some(card) => rows.push(card),
                None => unknown += 1,
            },
            Some("LOCKUP_CONTENT_TYPE_PLAYLIST" | "LOCKUP_CONTENT_TYPE_VIDEO") => {}
            _ => unknown += 1,
        }
    }
    if unknown != 0 {
        log::warn!("ytm: {unknown} unrecognised web playlist entries");
        if unknown == items.len() {
            return Err(ApiError::Parse("unrecognised saved playlist grid".into()));
        }
    }
    Ok((rows, next))
}

fn show(row: &Value) -> Option<PlaylistSummary> {
    let id = format!("MPSP{}", row["contentId"].as_str()?);
    if !super::search::public_show(&id) {
        return None;
    }
    let about = row.pointer("/metadata/lockupMetadataViewModel")?;
    let text = |path| {
        let value = about.pointer(path)?.as_str()?.trim();
        (!value.is_empty()).then(|| value.to_owned())
    };
    Some(PlaylistSummary {
        id: PlaylistId(id),
        title: text("/title/content")?,
        author: text("/metadata/contentMetadataViewModel/metadataRows/0/metadataParts/0/text/content"),
        thumbnail: best_raw(row.pointer("/contentImage/collectionThumbnailViewModel/primaryThumbnail/thumbnailViewModel/image/sources")),
        count: None,
        views: None,
        avatar: None,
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
            assert_eq!(web_podcasts(&page.to_string()).unwrap(), (vec![], None));
        }
        let unknown = json!({"contents":{"messageRenderer":{"text":{"simpleText":"Try again"}}}});
        assert!(web_podcasts(&unknown.to_string()).is_err());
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
        let (rows, next) = web_podcasts(&page.to_string()).unwrap();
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

    proptest! {
        #[test]
        fn only_bare_playlist_ids_and_explicit_podcasts_enter_the_library(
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
            let (rows, _) = web_podcasts(&page.to_string()).unwrap();
            prop_assert_eq!(rows.len(), 1);
            prop_assert_eq!(super::super::saved_playlist_id(&rows[0].id.0), bare);
            prop_assert_eq!(&rows[0].title, title.trim());
        }
    }
}
