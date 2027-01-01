//! Both answers to a search for videos: YouTube Music's own and YouTube's.

use featherplay_core::model::Track;
use featherplay_ytm::ApiError;

use super::State;
use super::data::{Content, VideoSource};

pub(super) fn receive(
    s: &mut State,
    part: VideoSource,
    result: Result<Vec<Track>, ApiError>,
    spelling: Option<String>,
) {
    let still = s.wheel.reduced.get();
    let playing = s.player.as_ref().and_then(|p| p.current.as_ref());
    let b = &mut s.browse;
    match part {
        VideoSource::Music => {
            b.task = None;
            b.content.spelling = spelling;
        }
        VideoSource::YouTube => b.videos_task = None,
    }
    if part == VideoSource::Music
        && let Err(error @ (ApiError::AuthExpired | ApiError::SignInRequired)) = result
    {
        if let Some(task) = b.videos_task.take() {
            task.abort();
        }
        b.tried = None;
        b.error = Some(error);
        b.content = Content::default();
        return;
    }
    if let Ok(ref tracks) = result {
        s.menus.received(tracks, b.asked, playing);
    }
    let had_rows = !b.content.groups.is_empty();
    let settled = !b.loading();
    if let Some(videos) = b.content.videos.as_mut() {
        b.content.groups = videos.answer(part, result);
        if !had_rows && !b.content.groups.is_empty() {
            b.shelf.coming.here(0, b.tried.is_some() && !still);
        }
        if settled {
            b.tried = None;
            b.error = videos.both_failed();
        }
        b.reorder();
    }
}
