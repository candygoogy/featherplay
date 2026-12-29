//! YouTube Music has the automatic feeds and the authoritative show order.
//! youtube.com can list a saved show that Music does not offer.
use std::collections::HashSet;

use featherplay_core::model::PlaylistId;
use serde_json::{Value, json};

use super::{ApiError, LibraryRead, PlaylistSummary, convert};

type Shows = LibraryRead<Vec<PlaylistSummary>>;

impl Shows {
    pub fn with_web_shows(mut self, web: Self) -> Self {
        self.complete &= web.complete;
        self.rows.extend(web.rows);
        let mut ids = HashSet::new();
        self.rows
            .retain(|p| ids.insert(convert::saved_playlist_id(&p.id.0).to_owned()));
        self
    }
}

// One deadline for the whole grid, including continuations. Keep every
// successful page even if the next one times out or changes shape.
pub(super) async fn web<F: Future<Output = Result<String, ApiError>>>(
    budget: std::time::Duration,
    mut ask: impl FnMut(Value) -> F,
) -> Shows {
    let deadline = tokio::time::Instant::now() + budget;
    let mut result = LibraryRead::partial(Vec::new());
    let mut tokens = HashSet::new();
    let mut body = json!({"browseId":"FEplaylist_aggregation"});
    for _ in 0..12 {
        let page = tokio::time::timeout_at(deadline, ask(body)).await;
        let Ok(Ok(raw)) = page else {
            log::warn!("ytm: could not read a page of saved web podcasts");
            return result;
        };
        let Ok((rows, next)) = convert::web_podcasts(&raw) else {
            log::warn!("ytm: unrecognised web playlist page");
            return result;
        };
        result.rows.extend(rows);
        let Some(token) = next else {
            result.complete = true;
            return result;
        };
        if !tokens.insert(token.clone()) {
            break;
        }
        body = json!({"continuation":token});
    }
    log::warn!("ytm: stopped paging saved web podcasts at a repeated token or page limit");
    result
}

/// Only a missing or unreadable show calls for the backing playlist.
/// Never retry a session error, consent request or network failure here.
pub(super) async fn open<F: Future<Output = Result<String, ApiError>>>(
    id: &PlaylistId,
    card: Option<&PlaylistSummary>,
    lookup: impl Future<Output = Shows>,
    mut read: impl FnMut(PlaylistId) -> F,
) -> Result<(crate::Playlist, Option<crate::PlaylistRest>), ApiError> {
    let answer = read(id.clone())
        .await
        .and_then(|raw| convert::playlist_first(&raw, id));
    match answer {
        Err(ApiError::NotFound | ApiError::Parse(_)) => {}
        Ok((ref page, _)) if page.missing_shelf => {}
        _ => return answer,
    }
    let saved;
    let card = if let Some(card) = card.filter(|card| card.id == *id) {
        card
    } else {
        saved = lookup.await;
        saved
            .rows
            .iter()
            .find(|card| card.id == *id)
            .ok_or(ApiError::NotFound)?
    };
    let backing = PlaylistId(convert::saved_playlist_id(&id.0).into());
    convert::saved_show(&read(backing).await?, card)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::ready;

    async fn supplement<F: Future<Output = Result<String, ApiError>>>(
        music: Shows,
        ask: impl FnMut(Value) -> F,
    ) -> Shows {
        music.with_web_shows(web(std::time::Duration::from_secs(1), ask).await)
    }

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
    async fn saved_podcast_stalled_web_list_has_one_deadline_and_keeps_music() {
        let read = music(&["MPSPPLSoundings123"]);
        let work = async {
            let web = web(std::time::Duration::from_millis(10), |_| {
                std::future::pending()
            })
            .await;
            assert!(!web.complete);
            read.with_web_shows(web)
        };
        let music = tokio::time::timeout(std::time::Duration::from_secs(2), work)
            .await
            .expect("Music waited for the web list");
        assert_eq!(music.rows[0].id.0, "MPSPPLSoundings123");
    }

    #[tokio::test]
    async fn a_missing_saved_podcast_opens_the_backing_playlist_once() {
        let card = music(&["MPSPPLSoundings123"]).rows.pop().unwrap();
        for header in [Some(&card), None] {
            let mut asked = vec![];
            let lookup = async {
                assert!(header.is_none(), "looked up a show we already have");
                music(&["MPSPPLSoundings123"])
            };
            let (page, _) = open(&card.id, header, lookup, |id| {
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
