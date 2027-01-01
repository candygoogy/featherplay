use super::*;
use crate::PlaylistDetails;

/// Only edited fields are sent. An empty description clears it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlaylistChange {
    pub title: Option<String>,
    pub description: Option<String>,
}

impl PlaylistChange {
    pub(super) fn query<'a>(&'a self, id: &'a PlaylistId) -> Option<EditPlaylistQuery<'a>> {
        let id = PlaylistID::from_raw(convert::bare_playlist_id(&id.0));
        match (self.title.as_deref(), self.description.as_deref()) {
            (Some(title), Some(text)) => {
                Some(EditPlaylistQuery::new_title(id, title).with_new_description(text))
            }
            (Some(title), None) => Some(EditPlaylistQuery::new_title(id, title)),
            (None, Some(text)) => Some(EditPlaylistQuery::new_description(id, text)),
            (None, None) => None,
        }
    }
}

impl YtMusic {
    pub async fn playlist_details(&self, id: &PlaylistId) -> Result<PlaylistDetails, ApiError> {
        let raw = self.send_once(&playlist_query(id)).await?;
        convert::playlist_details(&raw, id)
    }

    pub async fn update_playlist(
        &self,
        id: &PlaylistId,
        change: &PlaylistChange,
    ) -> Result<(), ApiError> {
        if let Some(query) = change.query(id) {
            self.edit_playlist(&query, "edit").await?;
        }
        Ok(())
    }
}
