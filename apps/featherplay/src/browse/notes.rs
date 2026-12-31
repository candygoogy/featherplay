//! Shared formatted episode notes text with inline verified web links.
use featherplay_ytm::convert::{NoteStyle, Notes};
use rune::{Color, El, Link, LinkPaint, Span, SpanStyle};

use crate::State;
use crate::ui::parts;
use crate::ui::tokens::Type;

/// Renders formatted episode notes with inline bold, italic, calm subheadings
/// and keyboard-reachable links that open their full verified target.
pub(crate) fn text(
    notes: &Notes,
    key: &str,
    ink: Color,
    body: Color,
    ring: Color,
    open: impl Fn(&mut State, usize) + 'static,
) -> El {
    let head = Type::PanelHead.style();
    let mut el = parts::words(&notes.text, Type::Text, body)
        .key(key)
        .wrap_anywhere()
        .link_menu(false)
        .key_context(crate::ui::SPACE_PRESSES);
    let mut spans = Vec::with_capacity(notes.styles.len() + notes.links.len());
    let mut styles = Vec::new();
    let headings: Vec<_> = notes
        .styles
        .iter()
        .filter(|s| s.style == NoteStyle::Heading)
        .map(|s| &s.range)
        .collect();
    let in_heading = |r: &std::ops::Range<usize>| {
        headings
            .iter()
            .any(|h| h.start <= r.start && r.end <= h.end)
    };
    for s in &notes.styles {
        let span = match s.style {
            NoteStyle::Heading => {
                styles.push(
                    SpanStyle::new(s.range.start, s.range.end)
                        .family("Manrope")
                        .letter_spacing(head.tracking),
                );
                Span::new(s.range.start, s.range.end)
                    .size(head.size)
                    .weight(head.weight)
                    .color(ink)
            }
            NoteStyle::Bold => {
                if in_heading(&s.range) {
                    continue;
                }
                Span::new(s.range.start, s.range.end)
                    .weight(600.)
                    .color(ink)
            }
            NoteStyle::Italic => Span::new(s.range.start, s.range.end).italic(),
        };
        spans.push(span);
    }
    let prefix = format!("{key}-link-");
    let underline = ink.alpha(0.4);
    let hover = LinkPaint::new().underline(ink);
    let focused = hover.ring(ring, 2.);
    for (i, link) in notes.links.iter().enumerate() {
        spans.push(
            Span::new(link.range.start, link.range.end)
                .color(ink)
                .underline(underline),
        );
        let mut item = Link::new(link.range.clone(), format!("{prefix}{i}"))
            .href(&link.url)
            .hover(hover)
            .focused(focused);
        if notes.text[link.range.clone()] != link.url {
            item = item.help(&link.url);
        }
        el = el.link(item);
    }
    if !styles.is_empty() {
        el = el.span_styles(styles);
    }
    if !spans.is_empty() {
        el = el.spans(spans);
    }
    if !notes.links.is_empty() {
        el = el.on_link(move |s: &mut State, id, _| {
            if let Some(rest) = id.strip_prefix(&prefix)
                && let Ok(i) = rest.parse::<usize>()
            {
                open(s, i);
            }
        });
    }
    el
}
