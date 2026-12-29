//! YouTube Music has the automatic feeds and the authoritative show order.
//! youtube.com can list a saved show that Music does not offer.
use std::collections::HashSet;

use featherplay_core::model::PlaylistId;
use serde_json::{Value, json};

use super::{ApiError, LibraryRead, MAX_PAGES, PlaylistSummary, convert};

pub(super) async fn supplement<F: Future<Output = Result<String, ApiError>>>(
    mut music: LibraryRead<Vec<PlaylistSummary>>,
    mut ask: impl FnMut(Value) -> F,
) -> LibraryRead<Vec<PlaylistSummary>> {
    let mut ids = HashSet::new();
    let mut new = |p: &PlaylistSummary| ids.insert(convert::saved_playlist_id(&p.id.0).to_owned());
    music.rows.retain(&mut new);
    let mut tokens = HashSet::new();
    let mut body = json!({"browseId":"FEplaylist_aggregation"});
    for _ in 0..MAX_PAGES {
        let page = ask(body).await.and_then(|raw| convert::web_podcasts(&raw));
        let Ok((rows, next)) = page else {
            // Even a refusal here says nothing about the Music session.
            log::warn!("ytm: could not read a page of saved web podcasts");
            music.complete = false;
            return music;
        };
        music.rows.extend(rows.into_iter().filter(&mut new));
        let Some(token) = next else { return music };
        if !tokens.insert(token.clone()) {
            break;
        }
        body = json!({"continuation":token});
    }
    log::warn!("ytm: stopped paging saved web podcasts at a repeated token or page limit");
    music.complete = false;
    music
}

/// Only a missing or unreadable show calls for the backing playlist.
/// Never retry a session error, consent request or network failure here.
pub(super) async fn open<F: Future<Output = Result<String, ApiError>>>(
    card: &PlaylistSummary,
    mut read: impl FnMut(PlaylistId) -> F,
) -> Result<(crate::Playlist, Option<crate::PlaylistRest>), ApiError> {
    let answer = read(card.id.clone())
        .await
        .and_then(|raw| convert::playlist_first(&raw, &card.id));
    match answer {
        Err(ApiError::NotFound | ApiError::Parse(_)) => {}
        Ok((ref page, _)) if page.missing_shelf => {}
        _ => return answer,
    }
    let id = PlaylistId(convert::saved_playlist_id(&card.id.0).into());
    convert::saved_show(&read(id).await?, card)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::ready;

    fn music(ids: &[&str]) -> LibraryRead<Vec<PlaylistSummary>> {
        LibraryRead::complete(
            ids.iter()
                .map(|id| PlaylistSummary {
                    id: PlaylistId((*id).into()),
                    title: "Music".into(),
                    author: None,
                    count: None,
                    views: None,
                    avatar: None,
                    thumbnail: None,
                    owned: false,
                })
                .collect(),
        )
    }

    fn card(id: &str) -> Value {
        json!({"lockupViewModel":{"contentType":"LOCKUP_CONTENT_TYPE_PODCAST",
            "contentId":id, "metadata":{"lockupMetadataViewModel":{"title":{"content":"Web"}}}}})
    }

    #[tokio::test]
    async fn a_missing_saved_podcast_opens_the_backing_playlist_once() {
        let card = music(&["MPSPPLSoundings123"]).rows.pop().unwrap();
        let mut asked = vec![];
        let (page, _) = open(&card, |id| {
            asked.push(id.0);
            ready(if asked.len() == 1 {
                Err(ApiError::NotFound)
            } else {
                Ok(include_str!("../../tests/fixtures/podcast_show_vl.json").into())
            })
        })
        .await
        .unwrap();
        assert_eq!(asked, ["MPSPPLSoundings123", "PLSoundings123"]);
        assert_eq!(page.summary, card);
        assert!(!page.tracks.is_empty());
        assert!(
            page.tracks
                .iter()
                .all(|t| t.video_type == featherplay_core::model::VideoType::Episode)
        );
    }

    #[tokio::test]
    async fn saved_podcasts_follow_pages_and_keep_the_first_card_in_service_order() {
        let first = json!({"contents":{"richGridRenderer":{"contents":[
            card("PLSoundings123"),card("PLHarbourDays1"),
            {"continuationItemRenderer":{"continuationEndpoint":{"continuationCommand":{"token":"next"}}}}
        ]}}});
        let more = json!({"onResponseReceivedActions":[{"appendContinuationItemsAction":{
            "continuationItems":[card("PLHarbourDays1"),card("PLAnotherShow1")]
        }}]});
        for ids in [&["SE", "MPSPPLSoundings123", "MPSPPLSoundings123"][..], &[]] {
            let mut replies = [
                (json!({"browseId":"FEplaylist_aggregation"}), &first),
                (json!({"continuation":"next"}), &more),
            ]
            .into_iter();
            let merged = supplement(music(ids), |body| {
                let (expected, page) = replies.next().unwrap();
                assert_eq!(body, expected);
                ready(Ok(page.to_string()))
            })
            .await;
            assert!(merged.complete && replies.next().is_none());
            let mut rows = merged.rows.as_slice();
            if !ids.is_empty() {
                assert_eq!(rows[0].id.0, "SE");
                rows = &rows[1..];
            }
            assert_eq!(rows[0].title, if ids.is_empty() { "Web" } else { "Music" });
            assert_eq!(
                rows.iter().map(|p| p.id.0.as_str()).collect::<Vec<_>>(),
                [
                    "MPSPPLSoundings123",
                    "MPSPPLHarbourDays1",
                    "MPSPPLAnotherShow1"
                ]
            );
        }
    }

    #[tokio::test]
    async fn failed_or_changed_web_podcasts_never_discard_music_or_expire_its_login() {
        for answer in [
            Err(ApiError::AuthExpired),
            Ok("{}".into()),
            Ok("bad json".into()),
        ] {
            let original = music(&["MPSPPLSoundings123"]);
            let result =
                supplement(music(&["MPSPPLSoundings123"]), |_| ready(answer.clone())).await;
            assert_eq!(result.rows, original.rows);
            assert!(!result.complete && result.error.is_none());
        }
    }
}
