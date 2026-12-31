//! A card's square and the page's square are in different scroll views.
//! Read the painted positions, including any movement of their ancestors.
use rune::{El, Live, Tx, el};
use std::sync::Arc;
use std::time::Duration;

use super::{Detail, HomeItem, Page, Request, State, Visit, view::CardCover};
use crate::ui::motion::{self, Swell, speed};

type Rect = [f32; 4];

/// How long a cover waits for a page that is still being read, and for one
/// that was read to be drawn. In time, because polls come between frames too.
const WAIT: [f64; 2] = [0.12, 0.05];

pub(super) struct Flight {
    page: Page,
    route: Option<Request>,
    detail: Detail,
    key: String,
    picture: Option<Arc<CardCover>>,
    side: f32,
    card: Live<Rect>,
    head: Live<Rect>,
    pos: Live<[f32; 2]>,
    scale: Live<f32>,
    path: Swell,
    pub(super) back: bool,
    active: bool,
    /// Until when it waits for the square it goes to, and whether that page
    /// is still being read.
    waits: Option<(f64, bool)>,
    landed: f64,
    tools: Live<f32>,
}

fn visible([_, y, side, height]: Rect, bar_top: f32) -> bool {
    side > 0. && height >= side && y + side > crate::chrome::HEIGHT && y < bar_top
}

impl Flight {
    pub(super) fn restore(mut self, to: &Visit, bar_top: f32) -> Option<Self> {
        if self.page != to.page || self.route != to.route || self.back {
            return None;
        }
        let head = self.head.get();
        if !visible(head, bar_top) {
            return None;
        }
        // A settled head may have moved since landing. When reversing
        // mid-flight the live transform already holds the last drawn frame.
        if !self.active {
            self.pos.set([head[0], head[1]]);
            self.scale.set(head[2] / self.side);
        }
        self.back = true;
        self.active = true;
        self.waits = None;
        self.card = Live::new([0.; 4]);
        Some(self)
    }

    fn set(&self, from: Rect, to: Rect) {
        let at = |i: usize| from[i] + (to[i] - from[i]) * self.path.value();
        self.pos.set([at(0), at(1)]);
        self.scale.set(at(2) / self.side);
    }
}

pub(super) fn card(s: &State, tile: El, item: &HomeItem, detail: &Detail) -> El {
    let key = tile.key_ref().unwrap_or_default().to_owned();
    let returning = s
        .browse
        .flight
        .as_ref()
        .filter(|f| f.back && f.detail == *detail && f.key == key);
    let rect = returning.map_or_else(|| Live::new([0.; 4]), |f| f.card.clone());

    let url = crate::home::cover_url(item).map(|url| url.into_owned());
    let detail = detail.clone();
    let page = s.library();
    let route = s.browse.request(page);
    let visit = s.browse.visit;
    // The existing handler checks the source, generation and row revision.
    // Only attach a picture when it actually opened this detail.
    let mut tile = if s.wheel.reduced.get() {
        tile
    } else {
        tile.drawn_rect_into(&rect)
    };
    if let Some(f) = returning {
        // The text and the press target belong to the page from frame one.
        // Only the picture and its own controls travel.
        receive(&mut tile, f);
    }
    tile.chain_on_press(move |s: &mut State, tx: &mut Tx| {
        if s.page != Page::List
            || s.browse.visit == visit
            || s.browse.detail.as_ref() != Some(&detail)
        {
            return;
        }
        s.browse.card_cover = CardCover::from_card(s, &detail, url.as_deref()).map(Arc::new);
        if s.wheel.reduced.get() {
            return;
        }
        // A rebuild on release can give us a new tile before its first draw.
        // The press still knows the bounds of the tile under the pointer.
        if rect.get()[2] == 0.
            && let Some(p) = tx.press_point()
        {
            rect.set([p.window_x - p.x, p.window_y - p.y, p.w, p.h]);
        }
        let [x, y, side, height] = rect.get();
        if side <= 0. || height < side {
            return;
        }
        let mut path = Swell::default();
        path.step(true, speed::REVEAL, (&*tx).into(), true);
        s.browse.flight = Some(Flight {
            page,
            route: route.clone(),
            detail: detail.clone(),
            key: key.clone(),
            picture: s.browse.card_cover.clone(),
            side,
            card: rect.clone(),
            head: Live::new([0.; 4]),
            pos: Live::new([x, y]),
            scale: Live::new(1.),
            path,
            back: false,
            active: true,
            waits: None,
            landed: 0.,
            tools: Live::new(0.),
        });
        tx.wake_after(Duration::ZERO);
    })
}

fn receive(tile: &mut El, f: &Flight) {
    // On the top result the cover itself is the button focus must return to.
    let cover = tile.key_ref() == Some("search-open");
    for part in &mut tile.children {
        let key = part.key_ref().unwrap_or_default();
        let tools = key == "card-tools" || key.starts_with("home-play-");
        if tools {
            let item = std::mem::replace(part, el());
            *part = if f.active {
                el()
            } else {
                el().absolute(0., 0.)
                    .w_full()
                    .h_full()
                    .live_opacity(&f.tools)
                    .child(item)
            };
        } else if f.active && (cover || matches!(key, "card-cover" | "card-avatar")) {
            let item = std::mem::replace(part, el());
            *part = item.opacity(0.).inert();
            receive(part, f);
        } else {
            receive(part, f);
        }
    }
}

/// The travelling square is still laid out at the size of the card. Show
/// the header's pixels as soon as they're there, even before it lands.
pub(crate) fn enlarging(s: &State, url: &str, side: f32) -> bool {
    s.browse.flight.as_ref().is_some_and(|f| {
        f.active && !f.back && f.side == side && f.picture.as_ref().is_some_and(|card| card.is(url))
    })
}

pub(super) fn head(s: &State, cover: El, side: f32) -> El {
    let Some(f) = s.browse.flight.as_ref().filter(|f| !f.back) else {
        return cover;
    };
    let cover = if f.active { cover.opacity(0.) } else { cover };
    el().size(side, side).drawn_rect_into(&f.head).child(cover)
}

pub(crate) fn overlay(s: &State) -> Option<El> {
    let f = s.browse.flight.as_ref().filter(|f| f.active)?;
    let corner = super::view::Layout::cover_corner(f.side, Some(&f.detail));
    let picture = match &f.picture {
        Some(card) => card.draw(s, f.side, corner),
        None => s.image_in(None, f.side, corner),
    };
    Some(
        picture
            .key("page-flight")
            .absolute(0., 0.)
            .origin(0., 0.)
            .live_offset(&f.pos)
            .live_scale(&f.scale)
            .inert()
            .a11y_hidden(),
    )
}

pub(crate) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    let Some(f) = &s.browse.flight else {
        return false;
    };
    if f.back && !f.active {
        // The group hover itself may be fully on under the returning
        // cover. Fade its controls independently once it has landed.
        let elapsed = (tx.clock() - f.landed) as f32;
        let progress = elapsed / motion::HOVER.logical_duration();
        if progress < 1. && !s.hidden && !s.wheel.reduced.get() && s.page == f.page {
            f.tools.set(progress.max(0.));
            tx.wake_after(Duration::ZERO);
        } else {
            f.tools.set(1.);
            s.browse.flight = None;
        }
        return false;
    }
    let current = if f.back {
        s.page == f.page && s.browse.request(s.page) == f.route
    } else {
        s.page == Page::List
    };
    if !current || s.hidden || s.wheel.reduced.get() || s.browse.error.is_some() {
        return s.browse.flight.take().is_some_and(|f| f.active);
    }
    let Some(f) = s.browse.flight.as_mut().filter(|f| f.active) else {
        return false;
    };
    let card = f.card.get();
    let head = f.head.get();
    // The page it goes to is drawn after this, and one that is entered again
    // reads its lists first. Until then the cover stays where it was left.
    if (if f.back { card } else { head })[2] <= 0. {
        let now = tx.clock();
        let reads = s.browse.task.is_some();
        let (until, read) = f.waits.get_or_insert((now + WAIT[0], true));
        if std::mem::replace(read, reads) && !reads {
            *until = until.min(now + WAIT[1]);
        }
        if now < *until {
            tx.wake_after(Duration::ZERO);
            return false;
        }
    }
    let bar_top = s.wheel.bar_top.get();
    if !visible(head, bar_top) || !visible(card, bar_top) {
        s.browse.flight = None;
        return true;
    }
    let pace = if f.back { speed::CLOSE } else { speed::REVEAL };
    f.path.step(!f.back, pace, (&*tx).into(), true);
    f.set(card, head);
    if f.path.moving() {
        tx.wake_after(Duration::ZERO);
        return false;
    }
    // Keep the landing through the commit that mounts the tools again.
    f.active = false;
    if f.back {
        f.landed = tx.clock();
        tx.wake_after(Duration::ZERO);
    }
    true
}
