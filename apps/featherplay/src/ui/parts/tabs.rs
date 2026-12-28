//! A view changes in place. Only the chosen tab owns a line. Its size can
//! follow a count arriving, but it never travels from one tab to another.
use rune::{Anim, El, Spring, el, row};

use super::{Look, Type, motion, navigation};

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Kind {
    Tab,
    Compact,
    Filter,
}

impl Kind {
    fn style(self) -> Type {
        if self == Self::Compact {
            Type::Label
        } else {
            Type::RowTitle
        }
    }
}

/// A view has a line under its name. A filter has a rounded ground.
pub(crate) fn item(
    look: &Look,
    base: El,
    name: &str,
    selected: bool,
    kind: Kind,
    still: bool,
) -> El {
    let base = if kind == Kind::Filter {
        base.role("radio").checked(selected)
    } else {
        base.role("tab").a11y_selected(selected)
    };
    let ink = if selected && kind == Kind::Filter {
        look.ground
    } else {
        navigation::ink(look, selected)
    };
    let words = crate::ui::figures::label(name, kind.style(), ink)
        .group_color(if selected { ink } else { look.ink })
        .shrink()
        .min_w(0.)
        .help_when_truncated(name)
        .a11y_hidden();
    surface(
        look,
        base.focus_selected(selected),
        name,
        selected,
        kind,
        still,
        true,
    )
    .child(words)
}

/// Light just the chosen name. Sliding across the others would appear to
/// select them too. Keep the button mounted for keyboard focus.
pub(crate) fn filter(look: &Look, base: El, name: &str, selected: bool, still: bool) -> El {
    let item = item(look, base, name, false, Kind::Filter, still)
        .checked(selected)
        .focus_selected(selected);
    if !selected {
        return item;
    }
    let lit = row()
        .key("filter-chosen")
        .pin(Some(0.), Some(0.), Some(0.), Some(0.))
        .radius(16.)
        .fill(look.ink)
        .center()
        .inert()
        .a11y_hidden()
        .child(
            crate::ui::figures::label(name, Type::RowTitle, look.ground)
                .shrink()
                .min_w(0.),
        );
    item.child(motion::answers(lit, still))
}

/// The lyrics menu supplies a picture and its own caption.
pub(crate) fn surface(
    look: &Look,
    base: El,
    name: &str,
    selected: bool,
    kind: Kind,
    still: bool,
    live: bool,
) -> El {
    let filter = kind == Kind::Filter;
    let reverse = selected && (filter || look.edge.is_some());
    let round = if filter { 18. } else { 10. };
    let mut button = base.center().radius(round).motion(Spring::NONE);
    if reverse {
        button = button.fill(look.ink);
    } else if filter && look.edge.is_none() {
        button = button.fill(look.tone);
    }
    if live && !reverse {
        let hover = el()
            .pin(Some(0.), Some(0.), Some(0.), Some(0.))
            .radius(round)
            .fill(look.hover.alpha(look.hover.a * 0.5))
            .group_opacity(0., 1.)
            .group_press()
            .press_fill(look.hover)
            .a11y_hidden();
        button = button
            .hover_group_pointer()
            .hover_motion(motion::fade(motion::HOVER), Anim::INSTANT)
            .press_group()
            .press_motion(Anim::INSTANT, Anim::INSTANT)
            .child(hover);
    }
    if selected && !reverse {
        let pad = if kind == Kind::Compact { 4. } else { 8. };
        let width = crate::ui::figures::wide(name, kind.style()) + 2. * pad;
        let line = el()
            .key("tab-line")
            .size(width, 2.)
            .shrink()
            .min_w(0.)
            .radius(1.)
            .fill(look.ink);
        let mark = row()
            .pin(Some(0.), None, Some(0.), Some(1.))
            .h(2.)
            .center()
            .a11y_hidden()
            .child(motion::mark(line, still));
        button = button.child(mark);
    }
    button
}
