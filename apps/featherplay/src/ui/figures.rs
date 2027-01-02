//! Stable figures only where a number changes or lines up with its neighbours.
use rune::{Color, El, Family, SpanStyle, TextStyle, text};

use super::{USE_INTER, tokens::Type};

/// A clock or number with no words. A live clock needs just one style even
/// when a new digit arrives between views.
pub(crate) fn style(style: TextStyle) -> TextStyle {
    let style = style.features("'tnum' 1");
    // The bundled Inter subset has proportional figures only. Manrope already
    // ships for titles and has a tabular set at the same weights.
    if USE_INTER {
        style.family(Family::Named("Manrope"))
    } else {
        style
    }
}

/// In a translated label keep the unit, direction marks and words exactly as
/// they were. Rune takes byte offsets here, including for non-ASCII digits.
fn spans(value: &str) -> Vec<SpanStyle> {
    let mut spans = Vec::new();
    let mut start = None;
    for (i, c) in value.char_indices().chain([(value.len(), ' ')]) {
        if c.is_numeric() {
            start.get_or_insert(i);
        } else if let Some(from) = start.take() {
            let span = SpanStyle::new(from, i).feature(*b"tnum", 1);
            spans.push(if USE_INTER {
                span.family("Manrope")
            } else {
                span
            });
        }
    }
    spans
}

/// A number as the interface's language writes it.
pub(crate) fn decimal(number: &str) -> String {
    number
        .replace('.', featherplay_core::tr!("decimal separator" => "."))
        .replace('-', "−")
}

pub(crate) fn label(value: &str, role: Type, ink: Color) -> El {
    text(value)
        .font(role.style())
        .span_styles(spans(value))
        .color(ink)
        .truncate()
}

pub(crate) fn wide(value: &str, role: Type) -> f32 {
    rune::text::measure_styled(
        value,
        &[],
        &spans(value),
        role.style(),
        None,
        Default::default(),
    )
    .0
    .ceil()
}

/// A rank or total drawn by an existing title or body helper.
pub(crate) fn in_line(line: El, value: &str) -> El {
    line.span_styles(spans(value))
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn the_clock_and_count_columns_hold_their_places() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let _window = crate::probe::reduced(
        crate::probe::start("still-queue", true).unwrap(),
        (1100., 760.),
    );
    let clock = |s| rune::text::measure(s, &[], Type::Clock.style(), None).0;
    for (early, late) in [("1:11", "8:08"), ("11:11:11", "88:08:08")] {
        assert_eq!(clock(early), clock(late));
    }
    for role in [Type::RowTitle, Type::Text, Type::Button, Type::SecondLine] {
        assert_eq!(wide("111 %", role), wide("888 %", role));
    }
    let names = spans("Série 13 de 21");
    assert_eq!(names.len(), 2);
    assert!(spans("Preço por mês").is_empty());
}
