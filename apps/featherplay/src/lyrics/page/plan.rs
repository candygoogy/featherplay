//! When the page travels: times in, a list of stops out.
//!
//! All times are milliseconds of listening: the song's own, divided by its speed.

/// A usual travel, and one after two lines that were read together.
pub(in crate::lyrics) const TRAVEL: f64 = 440.;
const PAIR: f64 = 540.;
pub(in crate::lyrics) const LEAST: f64 = 300.;
/// How much of the line before may still be sung as the page leaves it.
const TAIL: f64 = 160.;
/// How long before its stamp a line without timed words is reached for.
const AHEAD: f64 = 200.;
/// A line this soon after the page arrived is read where it stands.
const CALM: f64 = 900.;
/// And so is one that starts this long before the line before it has ended.
const OVER: f64 = 400.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::lyrics) enum What {
    Line(usize),
    Gap(usize),
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Item {
    pub what: What,
    pub start: f64,
    /// The end of the voice, when the lyrics tell it.
    pub end: Option<f64>,
}

#[derive(Clone, Copy, Debug)]
pub(in crate::lyrics) struct Stop {
    pub what: What,
    /// When it lights up and when it stops being the one that is sung.
    pub enter: f64,
    pub leave: f64,
    /// The page sets off and arrives.
    pub go: f64,
    pub by: f64,
    /// Read where it stands, one place lower. The page doesn't move for it.
    pub stay: bool,
}

/// The page arrives as the voice begins. It never travels twice within 0.9 s:
/// a line that starts sooner, or while another is still sung, stays where it is.
/// Never two in a row, or the reader would lose the place.
pub(super) fn plan(items: &[Item], by_word: bool) -> Vec<Stop> {
    let mut stops: Vec<Stop> = Vec::with_capacity(items.len());
    let (mut voice, mut arrived, mut went) = (None::<f64>, f64::MIN, f64::MIN);
    let mut stayed = false;
    for item in items {
        let s = item.start;
        let line = matches!(item.what, What::Line(_));
        let mut stop = Stop {
            what: item.what,
            enter: s,
            leave: f64::INFINITY,
            go: 0.,
            by: 0.,
            stay: false,
        };
        let known = voice.filter(|_| by_word);
        if let Some(last) = stops.last() {
            let sooner = s - arrived < CALM || known.is_some_and(|v| v - s > OVER);
            if line && matches!(last.what, What::Line(_)) && !stayed && sooner {
                stop.stay = true;
                stop.enter = s - if by_word { TAIL } else { AHEAD };
                stayed = true;
            } else {
                let (go, by) = if !line {
                    (s, s + TRAVEL)
                } else if !by_word {
                    (s - AHEAD, s - AHEAD + TRAVEL)
                } else {
                    let first = s - if stayed { PAIR } else { TRAVEL };
                    let go = first.max(known.map_or(first, |v| v.min(s)) - TAIL);
                    (go, s.max(go + LEAST))
                };
                stop.go = go.max(went + 200.);
                stop.by = by.max(stop.go + 200.);
                stop.enter = stop.go;
                (went, arrived) = (stop.go, stop.by);
                stayed = false;
            }
        } else if line {
            stop.enter = (s - TRAVEL).max(0.);
        }
        if line && let Some(end) = item.end {
            voice = Some(voice.map_or(end, |v| v.max(end)));
        }
        stops.push(stop);
    }
    for i in 0..stops.len() {
        let next = stops.get(i + 1).map(|s| s.enter);
        let sung = items[i]
            .end
            .filter(|_| by_word && matches!(items[i].what, What::Line(_)));
        stops[i].leave = match sung {
            Some(end) => end.max(next.unwrap_or(end + 800.)),
            None => next.unwrap_or(f64::INFINITY),
        };
    }
    stops
}
