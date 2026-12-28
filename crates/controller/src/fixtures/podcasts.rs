//! A short public show for the offline player and the probe.
use super::*;
use featherplay_core::model::{EpisodeRef, ShowRef};
use featherplay_ytm::ShowOrder;
use std::sync::Arc;

pub(in crate::fixtures) const SHOW: &str = "MPSPPLSoundings";
const NAMES: [&str; 6] = [
    "The last lightship",
    "Why the foghorn went quiet",
    "The tide tables",
    "A lighthouse keeper’s winter",
    "How ships find their way home",
    "The secret lives of seabirds",
];

impl Demo {
    pub(crate) fn show(&self, oldest: bool) -> Playlist {
        let mut p = self.playlist(&PlaylistId("LM".into()));
        let show = Arc::new(ShowRef {
            id: PlaylistId(SHOW.into()),
            title: "Soundings".into(),
            thumbnail: Some("demo://watching-seabirds-soar".into()),
        });
        p.summary.id = show.id.clone();
        p.summary.title = show.title.clone();
        p.summary.author = Some("Harbour Radio".into());
        p.summary.thumbnail.clone_from(&show.thumbnail);
        p.summary.count = Some(6);
        p.tracks = self
            .radio()
            .into_iter()
            .zip(NAMES)
            .enumerate()
            .map(|(i, (mut t, title))| {
                t.title = title.into();
                t.artists = vec![ArtistRef {
                    id: None,
                    name: "Harbour Radio".into(),
                }];
                t.id = TrackId(format!("soundings{i:02}"));
                t.episode = Some(Arc::new(EpisodeRef {
                    show: Some(show.clone()),
                    date: Some(
                        ["Dec 21", "Dec 14", "Dec 7", "Nov 30", "Nov 23", "Nov 16"][i].into(),
                    ),
                }));
                t.video_type = VideoType::Episode;
                t.album = None;
                t.duration = Some(Duration::from_secs([2538, 3451, 4002, 2179, 3251, 1683][i]));
                t.like = LikeStatus::Indifferent;
                t
            })
            .collect();
        if oldest {
            p.tracks.reverse();
        }
        p.show_order = Some(Box::new(ShowOrder {
            oldest_first: oldest,
            newest: "latest".into(),
            oldest: "oldest".into(),
        }));
        p.saved = Some(false);
        p
    }
}
