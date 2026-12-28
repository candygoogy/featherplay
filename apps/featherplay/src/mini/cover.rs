//! The cover: the next song's sleeve slides in over the last one, from the
//! side the song came from and by the big player's own rules.

use std::sync::Arc;

use rune::{El, Live, Pixels, Tx, WakeKey, el};

use crate::controls::{BARE, Slip};
use crate::ui::look::Look;
use crate::ui::parts::Glyph;

pub(super) const SIDE: f32 = 122.;

const WAKE: WakeKey = WakeKey::new(u64::from_be_bytes(*b"mini-art"));

/// What a sleeve shows, by the address of its cover.
#[derive(Clone, Default)]
pub(super) enum Picture {
    #[default]
    None,
    /// It is on its way.
    Waits,
    #[cfg_attr(feature = "probe", allow(dead_code, reason = "for the window itself"))]
    Pixels(Arc<str>, Pixels),
    /// The probe looks up the cover by its address.
    #[cfg(feature = "probe")]
    Song(Arc<str>),
}

impl Picture {
    pub(super) fn url(&self) -> Option<&Arc<str>> {
        match self {
            Self::None | Self::Waits => None,
            Self::Pixels(url, _) => Some(url),
            #[cfg(feature = "probe")]
            Self::Song(url) => Some(url),
        }
    }

    #[cfg_attr(feature = "probe", allow(dead_code, reason = "for the window itself"))]
    pub(super) fn same(&self, other: &Self) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
            && self.url() == other.url()
            && match (self, other) {
                (Self::Pixels(_, a), Self::Pixels(_, b)) => a.signature() == b.signature(),
                _ => true,
            }
    }
}

struct Sleeve {
    id: u32,
    /// Never one that is on its way.
    picture: Picture,
    slip: Slip,
    at: Live<[f32; 2]>,
    inside: Live<[f32; 2]>,
    seen: Live<f32>,
}

impl Sleeve {
    fn set(&self, over: Option<&Self>, side: f32) {
        let [sleeve, picture, seen] = self.slip.at(over.map(|over| &over.slip));
        self.at.set([sleeve * side, 0.]);
        self.inside.set([picture * side, 0.]);
        self.seen.set(seen);
    }
}

#[derive(Default)]
pub(super) struct Sleeves {
    all: Vec<Sleeve>,
    count: u32,
    pub side: f32,
    /// Since when the next picture is awaited.
    waits: Option<f64>,
}

impl Sleeves {
    /// Show this one from now on, sliding in from a side, or fading in where it
    /// lies. Whether the view changed.
    pub(super) fn show(&mut self, picture: &Picture, from: f32, tx: &mut Tx) -> bool {
        let now = tx.clock();
        let bare = matches!(
            self.all.last(),
            None | Some(Sleeve {
                picture: Picture::None,
                ..
            })
        );
        let picture = match picture {
            // The last one stays for a moment, then an empty one lies there.
            Picture::Waits if !bare => {
                let due = *self.waits.get_or_insert(now) + BARE;
                if now < due {
                    tx.wake_at_key(WAKE, due);
                    return false;
                }
                &Picture::None
            }
            Picture::Waits => &Picture::None,
            there => {
                if self.waits.take().is_some() {
                    tx.cancel_wake(WAKE);
                }
                there
            }
        };
        if let Some(last) = self.all.last_mut()
            && last.picture.url() == picture.url()
        {
            // The same cover, which may be sharper now.
            let same = last.picture.same(picture);
            last.picture = picture.clone();
            return !same;
        }
        // Only pictures slide.
        let from = if picture.url().is_some() { from } else { 0. };
        let first = self.all.is_empty();
        self.count = self.count.wrapping_add(1);
        self.all.push(Sleeve {
            id: self.count,
            picture: picture.clone(),
            slip: Slip::new((!first).then_some(from), now),
            at: Live::new([0.; 2]),
            inside: Live::new([0.; 2]),
            seen: Live::new(1.),
        });
        self.set();
        true
    }

    fn set(&self) {
        for (i, sleeve) in self.all.iter().enumerate() {
            sleeve.set(self.all.get(i + 1), self.side);
        }
    }

    /// Move on. Whether a sleeve is covered whole and can go.
    pub(super) fn step(&mut self, now: f64) -> bool {
        if self.all.len() < 2 {
            return false;
        }
        for sleeve in &mut self.all {
            sleeve.slip.step(now);
        }
        let whole = self.all.iter().rposition(|s| !s.slip.moving()).unwrap_or(0);
        self.all.drain(..whole);
        self.set();
        whole > 0
    }

    pub(super) fn moving(&self) -> bool {
        self.all.iter().any(|s| s.slip.moving())
    }

    /// `draw` makes the picture of one, as large as the cover.
    pub(super) fn view(
        &self,
        look: &Look,
        layout: super::Layout,
        draw: &dyn Fn(&Picture) -> El,
    ) -> El {
        let side = layout.cover;
        let corner = 6. + layout.fraction * 3.;
        let all = |base: El| base.absolute(0., 0.).size(side, side);
        let empty = || {
            all(el())
                .fill(look.tone)
                .center()
                .child(Glyph::Note.el(28., look.ink3))
        };
        let mut stack = all(el()).clip_rounded(corner);
        if self.all.is_empty() {
            stack = stack.child(empty());
        }
        for sleeve in &self.all {
            let picture = match &sleeve.picture {
                Picture::None | Picture::Waits => empty(),
                some => all(draw(some)),
            };
            // An empty one is not seen through.
            stack = stack.child(
                all(el())
                    .key(format!("mini-sleeve-{}", sleeve.id))
                    .fill(look.ground)
                    .clip_soft(0.)
                    .live_offset(&sleeve.at)
                    .live_opacity(&sleeve.seen)
                    .child(all(el()).live_offset(&sleeve.inside).child(picture)),
            );
        }
        let frame = el().size(side, side).radius(corner).a11y_hidden();
        let depth = look.low();
        depth
            .cast(frame)
            .child(stack)
            .child(depth.rim(all(el()).radius(corner).inert()))
    }
}
