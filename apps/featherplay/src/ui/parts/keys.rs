//! Key hints. Inline boxes keep the whole binding as one text run for
//! selection, translation and assistive technology.
use super::{Look, Type};
use rune::{Color, El, Span, SpanBox, text};
use std::ops::Range;

pub(super) const HEIGHT: f32 = 22.;
pub(super) const PAD: f32 = 6.;
pub(super) const RADIUS: f32 = 6.;

/// A slash between spaces separates alternatives. A slash or plus on its
/// own is a physical key. Translated names like “Space bar” stay together.
fn ranges(keys: &str) -> impl Iterator<Item = Range<usize>> {
    let mut keys_at = Vec::new();
    let mut start = 0;
    for alternative in keys.split(" / ") {
        let mut at = start;
        for word in alternative.split(" – ") {
            let end = at + word.len();
            while let Some((modifier, key)) = keys[at..end].split_once(['+', ' ']) {
                if modifier.is_empty()
                    || key.is_empty()
                    || !matches!(
                        modifier.trim_start_matches('['),
                        "Ctrl" | "Alt" | "Shift" | "Super" | "Meta" | "Win" | "Command" | "⌘"
                    )
                {
                    break;
                }
                keys_at.push(at..at + modifier.len());
                at += modifier.len() + 1;
            }
            if at < end {
                keys_at.push(at..end);
            }
            at = end + " – ".len();
        }
        start += alternative.len() + " / ".len();
    }
    keys_at.into_iter()
}

pub(crate) fn help(base: El, keys: &str) -> El {
    base.help_keys(ranges(keys).map(|range| &keys[range]))
}

/// Keep the typed binding intact for accessibility and copying. Only the
/// separator after a modifier becomes a gap. A plus key keeps its ink.
fn gaps(keys: &str) -> Vec<Span> {
    ranges(keys)
        .filter(|r| keys.as_bytes().get(r.end) == Some(&b'+'))
        .map(|r| {
            Span::new(r.end, r.end + 1)
                .color(Color::TRANSPARENT)
                .size(6.)
        })
        .collect()
}

fn padding(key: &str, role: Type) -> f32 {
    let width = rune::text::measure(key, &[], role.style(), None).0;
    PAD.max((HEIGHT - width) * 0.5)
}

pub(crate) fn width(keys: &str, role: Type) -> f32 {
    let pad: f32 = ranges(keys).map(|r| 2. * padding(&keys[r], role)).sum();
    (rune::text::measure(keys, &gaps(keys), role.style(), None).0 + pad).ceil()
}

pub(crate) fn caps(look: &Look, keys: &str, role: Type, ink: Color) -> El {
    let style = role.style();
    let cap = SpanBox::new()
        .radius(RADIUS)
        .bg(look.tone)
        .border(look.edge.unwrap_or(look.hair), 1.)
        .vpad((HEIGHT - style.line_height) * 0.5);
    text(keys)
        .font(style.lh(HEIGHT))
        .color(ink)
        .spans(gaps(keys))
        .span_boxes(ranges(keys).map(|r| {
            let pad = padding(&keys[r.clone()], role);
            (r, cap.pad(pad))
        }))
        .shrink_by(0.)
}

/// The selected action keeps a solid Enter key.
pub(crate) fn enter(look: &Look, child: El, active: bool) -> El {
    let base = rune::row()
        .center()
        .h(HEIGHT)
        .min_w(HEIGHT)
        .px(PAD)
        .radius(RADIUS)
        .child(child);
    if active {
        let base = base.fill(look.solid);
        match look.edge {
            Some(edge) => base.border(1., edge),
            None => base,
        }
    } else {
        base.fill(look.tone)
            .border(1., look.edge.unwrap_or(look.hair))
    }
}

/// Keep room for the translated action. First drop the boxes, then the
/// visible hint. The item still announces the shortcut in both cases.
pub(super) fn end(look: &Look, keys: &str, room: f32) -> Option<El> {
    let role = Type::SecondLine;
    if width(keys, role) <= room {
        Some(caps(look, keys, role, look.ink2))
    } else if rune::text::measure(keys, &[], role.style(), None).0.ceil() <= room {
        Some(super::say(keys, role, look.ink2))
    } else {
        None
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn a_key_can_be_plus_or_slash_and_a_long_hint_gives_way() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let window = crate::probe::reduced(
        crate::probe::start("still-queue", true).unwrap(),
        (720., 760.),
    );
    let parts = |keys: &'static str| ranges(keys).map(|r| &keys[r]).collect::<Vec<_>>();
    assert_eq!(parts("Ctrl+= / + / - / 0"), ["Ctrl", "=", "+", "-", "0"]);
    assert_eq!(gaps("Ctrl+= / + / - / 0").len(), 1);
    assert_eq!(gaps("Ctrl+Shift++").len(), 2);
    assert_eq!(parts("Alt+1 – 0 / -"), ["Alt", "1", "0", "-"]);
    assert_eq!(parts("Ctrl+/"), ["Ctrl", "/"]);
    assert_eq!(parts("Ctrl K"), ["Ctrl", "K"]);
    assert_eq!(parts("⌘ F"), ["⌘", "F"]);
    assert_eq!(parts("Barra de espaço"), ["Barra de espaço"]);
    let look = &window.state.look;
    assert!(end(look, "Ctrl M", 118.).is_some());
    let keys = "Ctrl+Shift+Enter";
    let narrow = rune::text::measure(keys, &[], Type::SecondLine.style(), None)
        .0
        .ceil();
    assert!(width(keys, Type::SecondLine) > narrow);
    assert!(end(look, keys, narrow).is_some());
    assert!(end(look, keys, narrow - 1.).is_none());
    assert!(end(look, "Ctrl+Alt+Shift+Backspace", 118.).is_none());
}
