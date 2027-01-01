use super::{ApiError, PLAYLIST_HEADER_ITEM, PlaylistId, Value, checked_head, privacy};
use crate::PlaylistDetails;

pub(super) fn editor<'a>(page: &'a Value, id: &PlaylistId) -> Option<&'a Value> {
    let edit = page.pointer(PLAYLIST_HEADER_ITEM)?.pointer(
        "/musicEditablePlaylistDetailHeaderRenderer/editHeader/musicPlaylistEditHeaderRenderer",
    )?;
    (edit.get("playlistId")?.as_str()? == id.0).then_some(edit)
}

// Dropping a malformed run could overwrite part of the original on the next save.
pub(super) fn complete(value: &Value) -> Option<String> {
    if let Some(text) = value.get("simpleText") {
        return text.as_str().map(str::to_owned);
    }
    value
        .get("runs")?
        .as_array()?
        .iter()
        .map(|run| run.get("text")?.as_str())
        .collect()
}

pub fn playlist_details(raw: &str, id: &PlaylistId) -> Result<PlaylistDetails, ApiError> {
    let (summary, page) = checked_head(raw, id)?;
    let unknown = || ApiError::Parse("incomplete playlist editor".into());
    let privacy = privacy(&page, &summary.id);
    let mut description = String::new();
    if summary.owned {
        let edit = editor(&page, &summary.id).ok_or_else(unknown)?;
        if complete(&edit["title"]).as_ref() != Some(&summary.title) {
            return Err(unknown());
        }
        description = match edit.get("description") {
            Some(value) => complete(value).ok_or_else(unknown)?,
            // Empty playlists omit the value, but still have the field's label.
            None if edit.get("editDescription").is_some()
                && page.pointer(PLAYLIST_HEADER_ITEM).and_then(|item| item.pointer(
                    "/musicEditablePlaylistDetailHeaderRenderer/header/musicResponsiveHeaderRenderer/description"
                )).is_none() => String::new(),
            None => return Err(unknown()),
        };
    }
    Ok(PlaylistDetails {
        summary,
        description,
        privacy,
    })
}
