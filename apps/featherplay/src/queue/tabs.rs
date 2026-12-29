//! Each tab keeps its share of the panel, including the space round its name.
use rune::{El, FocusGroupAxis, row};

use super::{Tab, tab};
use crate::State;
use crate::ui::parts::{Say, tabs, target};

const HIGH: f32 = 36.;

pub(super) fn view(s: &State, span: f32) -> El {
    let items = [
        Some((Tab::UpNext, "queue-tab-up-next", "Up next")),
        super::details(s).map(|(key, name)| (Tab::Details, key, name)),
        Some((
            Tab::Comments,
            "queue-tab-comments",
            /* tr */ "Comments",
        )),
        Some((Tab::Related, "queue-tab-related", /* tr */ "Related")),
    ]
    .into_iter()
    .flatten()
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
    let space = span - (count - 1) as f32 * 4.;
    let width = space / count as f32;
    let mut widths = items
        .iter()
        .map(|(_, _, label)| {
            crate::ui::parts::slots::wide(label, crate::ui::tokens::Type::RowTitle.style(), 8.)
        })
        .collect::<Vec<_>>();
    let kind = if widths.iter().sum::<f32>() > space {
        for ((_, _, label), w) in items.iter().zip(&mut widths) {
            *w = crate::ui::parts::slots::wide(label, crate::ui::tokens::Type::Label.style(), 4.);
        }
        tabs::Kind::Compact
    } else {
        tabs::Kind::Tab
    };
    // Inside a horizontal scroller the short tabs won't shrink to make
    // room for a long neighbour. Share only the space left after each
    // label fits. Keep equal tabs whenever that already works.
    let spare = (space - widths.iter().sum::<f32>()).max(0.) / count as f32;
    let uneven = widths.iter().any(|&min| min > width);
    let active = items
        .iter()
        .find(|(choice, _, _)| tab(s) == *choice)
        .map(|(_, key, _)| *key);
    let items = items
        .into_iter()
        .zip(widths)
        .map(|((choice, key, label), minimum)| {
            let width = if uneven { minimum + spare } else { width };
            let item = target(&look, Say::new(key, &label), true)
                .size(width, HIGH)
                .min_w(minimum)
                .shrink()
                .px(4.);
            let tab_item = tabs::item(
                &look,
                item,
                &label,
                tab(s) == choice,
                kind,
                s.wheel.reduced.get(),
            )
            .on_press(move |s: &mut State, tx: &mut rune::Tx| {
                super::select(s, choice);
                tx.scroll_into_view_in("queue-tabs", key);
            });
            if choice == Tab::Details {
                crate::ui::motion::answers(tab_item, s.wheel.reduced.get())
            } else {
                tab_item
            }
        });
    group
        .scroll_x()
        .scroll_x_wheel(true)
        .children(items)
        .child(crate::ui::parts::reveal_on_width(
            "queue-tabs",
            span,
            active.map(str::to_owned),
        ))
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn the_keyboard_outline_fits_inside_the_tab_strip() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let s = crate::probe::start("still-queue", true).unwrap();
    let tabs = view(&s, 288.);
    let last = tabs
        .children
        .iter()
        .find(|e| e.key_ref() == Some("queue-tab-comments"))
        .unwrap();
    let ring = last.cold.get().unwrap().focus.ring.unwrap();
    assert!(ring.width > 0. && ring.width + ring.offset <= 0.);
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn zooming_an_open_queue_keeps_the_selected_tab_in_view() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-comments", true).unwrap();
    s.settings.language = "pt-BR".into();
    crate::i18n::Language::new(&s.settings);
    let mut rt = crate::probe::reduced(s, (480., 600.));
    for zoom in [100, 150, 100, 150] {
        rt.update(move |s, _| s.settings.zoom = zoom);
        rt.step_headless(0.1);
        let [x, _, width, _] = rt.presented("queue-tabs").unwrap().0;
        let [first, _, _, _] = rt.presented("queue-tab-up-next").unwrap().0;
        assert!(
            first >= x - 1.,
            "Up next starts at {first}, before {x} at {zoom}%"
        );
        let [left, _, w, _] = rt.presented("queue-tab-comments").unwrap().0;
        assert!(
            left >= x - 1. && left + w <= x + width + 1.,
            "Comments at {left} + {w} in {x} + {width} at {zoom}%"
        );
    }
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
            ("queue-tab-lyrics", "lyrics-pane"),
            ("queue-tab-comments", "comments-pane"),
            ("queue-tab-related", "related-pane"),
            ("queue-tab-up-next", "up-next-pane"),
        ]
        .into_iter()
        .enumerate()
        {
            let [x, y, w, h] = rt.presented(key).unwrap().0;
            if i == 0 {
                rt.update(|_, tx| tx.focus(key, true));
            } else if i < 4 {
                rt.key(Key::Right.into());
                rt.key_up(Key::Right.into());
            } else {
                rt.pointer_down(x + 5., y + h * 0.5);
                rt.pointer_up(x + 5., y + h * 0.5);
            }
            rt.frame(1. / 60.);
            assert!(rt.presented(pane).is_some(), "{pane}");
            if (1..4).contains(&i) {
                assert_eq!(rt.presented_focus_key(), Some(key));
            }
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

#[cfg(all(test, feature = "probe"))]
#[test]
fn reopening_the_panel_after_the_mini_player_preserves_each_named_tab() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for size in [(480., 600.), (1280., 800.)] {
        let s = crate::probe::start("still-queue", true).unwrap();
        let mut rt = crate::probe::reduced(s, size);
        for (choice, key, pane) in [
            (Tab::Details, "queue-tab-lyrics", "lyrics-pane"),
            (Tab::Comments, "queue-tab-comments", "comments-pane"),
            (Tab::Related, "queue-tab-related", "related-pane"),
            (Tab::UpNext, "queue-tab-up-next", "up-next-pane"),
        ] {
            rt.click(key);
            rt.step_headless(0.1);
            assert!(tab(&rt.state) == choice);
            rt.update(|s, _| s.toggle_queue());
            rt.step_headless(0.1);
            assert!(!rt.state.queue_visible());
            rt.update(|s, _| crate::mini::toggle(s));
            rt.frame(0.);
            assert!(crate::mini::is_open(&rt.state));
            rt.update(|s, _| {
                crate::mini::toggle(s);
                s.toggle_queue();
            });
            rt.step_headless(0.1);
            assert!(rt.presented(pane).is_some(), "{size:?} {pane}");
        }
    }
}
