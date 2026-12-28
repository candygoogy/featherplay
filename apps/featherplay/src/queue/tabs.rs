//! Each tab keeps its share of the panel, including the space round its name.
use rune::{El, FocusGroupAxis, row};

use super::{Tab, tab};
use crate::State;
use crate::ui::parts::{Say, tabs, target};

const HIGH: f32 = 36.;

pub(super) fn view(s: &State, span: f32) -> El {
    let lyrics = s.settings.lyrics && !crate::lyrics::showing(s);
    let items = [
        (Tab::UpNext, "queue-tab-up-next", "Up next"),
        (Tab::Related, "queue-tab-related", /* tr */ "Related"),
        (Tab::Lyrics, "queue-tab-lyrics", "Lyrics"),
        (
            Tab::Comments,
            "queue-tab-comments",
            /* tr */ "Comments",
        ),
    ]
    .into_iter()
    .filter(|(choice, _, _)| lyrics || *choice != Tab::Lyrics)
    .map(|(choice, key, label)| (choice, key, s.tr(label)))
    .collect::<Vec<_>>();
    let count = items.len();
    let mut look = s.look;
    look.ink = look.light.ink;
    look.ink2 = look.light.ink2;
    let group = row()
        .key("queue-tabs")
        .role("tablist")
        .label(s.tr("Up next"))
        .focus_group()
        .focus_group_axis(FocusGroupAxis::Horizontal)
        .size(span, HIGH)
        .gap(4.);
    let width = (span - (count - 1) as f32 * 4.) / count as f32;
    let items = items.into_iter().map(|(choice, key, label)| {
        let minimum =
            crate::ui::parts::slots::wide(&label, crate::ui::tokens::Type::RowTitle.style(), 8.);
        let item = target(&look, Say::new(key, &label), false)
            .size(width.max(minimum), HIGH)
            .shrink_by(0.)
            .px(4.);
        tabs::item(
            &look,
            item,
            &label,
            tab(s) == choice,
            tabs::Kind::Tab,
            s.wheel.reduced.get(),
        )
        .on_press(move |s: &mut State| super::select(s, choice))
    });
    group.scroll_x().scroll_x_wheel(true).children(items)
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn the_line_name_and_pane_change_on_the_first_frame() {
    use featherplay_store::ReduceMotion;
    use rune::{Env, Key, tooling::HeadlessScopeGuard};

    let _scope = HeadlessScopeGuard::enter();
    for motion in [ReduceMotion::Off, ReduceMotion::On] {
        let mut s = crate::probe::start("still-queue", true).unwrap();
        s.settings.reduce_motion = motion;
        let mut rt = crate::shell::app(s).headless_runtime((1280., 800.), Env::new(true, 1.));
        rt.frame(0.);
        for (i, (key, pane)) in [
            ("queue-tab-up-next", "up-next-pane"),
            ("queue-tab-related", "related-pane"),
            ("queue-tab-up-next", "up-next-pane"),
        ]
        .into_iter()
        .enumerate()
        {
            let [x, y, w, h] = rt.presented(key).unwrap().0;
            if i == 1 {
                rt.update(|_, tx| tx.focus("queue-tab-up-next", true));
                rt.key(Key::Right.into());
            } else if i == 2 {
                rt.pointer_down(x + 5., y + h * 0.5);
                rt.pointer_up(x + 5., y + h * 0.5);
            }
            rt.frame(1. / 60.);
            assert!(rt.presented(pane).is_some(), "{pane}");
            let elements = rt.elements();
            let mut lines = elements
                .iter()
                .filter(|e| e.key.as_deref() == Some("tab-line") && e.path.contains("queue-tabs"));
            let line = lines.next().unwrap();
            assert!(lines.next().is_none());
            assert!(line.path.contains(key));
            let [left, _, width, _] = line.rect;
            let name = elements
                .iter()
                .find(|e| e.path.contains(key) && e.text.is_some())
                .unwrap();
            assert_eq!(name.text_color, Some(rt.state.look.light.ink));
            assert!((left + width * 0.5 - x - w * 0.5).abs() <= 1.);
            assert!(left >= x && left + width <= x + w);
            assert!((width - name.rect[2] - 16.).abs() <= 2.);
        }
    }
}
