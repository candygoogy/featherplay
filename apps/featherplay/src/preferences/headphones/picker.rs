//! Only the open picker owns the list. Neither a posted load from a previous
//! opening nor a departing row may choose something on a different output.
use std::sync::Arc;

use featherplay_controller::headphones::{CurveInfo, HeadphoneCatalogue, ModelHit};
use featherplay_controller::task;
use featherplay_core::{tr, trn};
use rune::{Align, El, FocusGroupAxis, Key, KeyEvent, TextEdit, Tx, col, el, row, text};

use super::{
    BUTTON, Edit, Form, MODEL, State, close_dropdown, open_dropdown, panel, selected, send,
};
use crate::search::{SearchBox, search_box};
use crate::ui::motion;
use crate::ui::parts::pop::Aimed as _;
use crate::ui::parts::{self, Glyph, Say, felt, menu, target};
use crate::ui::tokens::Type;

const SEARCH: &str = "headphone-search";
const MATCHES: &str = "headphone-matches";
const CHANGE: &str = "headphone-change";
const CURVES: &str = "headphone-curves";
const OPRA: &str = "https://github.com/opra-project/OPRA";

#[derive(Default, PartialEq, Eq)]
enum Page {
    #[default]
    Search,
    Saved,
    Curves,
}

#[derive(Default)]
pub(in crate::preferences) struct Picker {
    opening: Arc<()>,
    page: Page,
    catalogue: Option<Arc<HeadphoneCatalogue>>,
    failed: bool,
    edit: TextEdit,
    hits: Vec<ModelHit>,
    capped: bool,
    at: usize,
    curves: Vec<CurveInfo>,
}

pub(super) fn show(s: &mut State, tx: &mut Tx) {
    if !s
        .preferences
        .sound
        .output
        .as_ref()
        .is_some_and(|o| o.output.local_key().is_some())
    {
        return;
    }
    let mut picker = Box::<Picker>::default();
    if selected(s).is_some() {
        picker.page = Page::Saved;
    }
    let opening = Arc::downgrade(&picker.opening);
    s.preferences.sound.picker = Some(picker);
    open_dropdown(s, MODEL, tx);
    let post = s.post();
    let rt = s.transport.runtime.clone();
    task::boxed_on(&s.transport.runtime, async move {
        let catalogue = HeadphoneCatalogue::open(&rt).await;
        if opening.strong_count() == 0 {
            return;
        }
        post.send(move |s: &mut State| {
            if opening.upgrade().is_none() || s.preferences.dropdown != Some(MODEL) {
                return;
            }
            let curves = selected(s)
                .zip(catalogue.as_ref())
                .map(|(choice, cat)| cat.curves_for_name(&choice.vendor, &choice.model));
            if let Some(picker) = &mut s.preferences.sound.picker {
                picker.curves = curves.unwrap_or_default();
                picker.failed = catalogue.is_none();
                picker.catalogue = catalogue;
                picker.search();
            }
        });
    });
}

fn choose(s: &mut State, edit: Edit) {
    if s.preferences.dropdown == Some(MODEL) && s.preferences.sound.picker.is_some() {
        if matches!(edit, Edit::Forget) && s.preferences.counts.get().is_some() {
            s.preferences.keep_model = true;
        }
        let open = s.preferences.sound.picker.as_ref();
        let catalogue = open.and_then(|p| p.catalogue.clone());
        send(s, edit);
        if let Some(catalogue) = catalogue {
            s.send(featherplay_controller::controller::Action::HeadphoneCatalogue(catalogue));
        }
        close_dropdown(s);
    }
}

fn result(s: &State, i: usize) -> Option<&ModelHit> {
    let picker = s.preferences.sound.picker.as_ref()?;
    picker.hits.get(i).filter(|_| picker.page == Page::Search)
}

fn pick(s: &mut State, i: usize) {
    if let Some(hit) = result(s, i) {
        choose(
            s,
            Edit::Choose {
                vendor: hit.vendor.clone(),
                model: hit.model.clone(),
                curve_id: None,
            },
        );
    }
}

fn turn(s: &mut State, tx: &mut Tx, page: Page) {
    let active = s
        .preferences
        .sound
        .output
        .as_ref()
        .and_then(|o| o.selection.as_ref());
    let Some(picker) = &mut s.preferences.sound.picker else {
        return;
    };
    let to = match page {
        Page::Search => {
            picker.search();
            SEARCH
        }
        Page::Saved => CURVES,
        Page::Curves => {
            let at = active
                .and_then(|choice| {
                    picker
                        .curves
                        .iter()
                        .position(|c| c.curve_id == choice.curve_id)
                })
                .unwrap_or_default();
            tx.focus_when_shown(format!("headphone-curve-{at}"), true);
            picker.page = page;
            return;
        }
    };
    picker.page = page;
    tx.focus_when_shown(to, tx.focus_visible());
}

fn clear(s: &mut State, tx: &mut Tx) {
    if let Some(picker) = &mut s.preferences.sound.picker {
        picker.edit = TextEdit::default();
        picker.search();
        tx.focus(SEARCH, false);
        tx.scroll_to_instant(MATCHES, 0., 0.);
    }
}

fn typed(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(picker) = &mut s.preferences.sound.picker else {
        return false;
    };
    if picker.edit.is_composing() || !event.mods.is_empty() {
        return false;
    }
    let len = picker.hits.len();
    match event.key {
        Key::Up | Key::Down if len != 0 => {
            let step = if event.key == Key::Down { 1 } else { len - 1 };
            picker.at = (picker.at + step) % len;
            tx.scroll_into_view(picker.active());
        }
        Key::Enter => {
            let at = picker.at;
            pick(s, at);
        }
        Key::Escape => close_dropdown(s),
        _ => return false,
    }
    true
}

impl Picker {
    fn search(&mut self) {
        self.at = 0;
        if let Some(cat) = &self.catalogue {
            (self.hits, self.capped) = cat.search_with_limit(&self.edit.text);
        }
    }

    fn active(&self) -> String {
        if self.hits.is_empty() {
            String::new()
        } else {
            format!("headphone-hit-{}", self.at)
        }
    }

    pub(super) fn view(&self, f: &Form<'_>) -> El {
        let wide = f.page.clamp(220., 396.);
        let label = f.tr("Headphones");
        let body = panel("headphone-picker", &label, BUTTON, wide, f.s);
        let (key, page) = match (&self.page, selected(f.s)) {
            (Page::Saved, Some(choice)) => ("headphone-summary", self.saved(f, choice)),
            (Page::Curves, Some(choice)) => ("headphone-options", self.alternatives(f, choice)),
            _ => ("headphone-results", self.find(f, wide)),
        };
        let link = felt(
            target(f.look, Say::new("headphone-opra", "OPRA"), true),
            0.97,
        )
        .role("link")
        .radius(5.)
        .px(4.)
        .h(26.)
        .hover_fill(f.look.hover)
        .child(
            parts::say("OPRA", Type::SecondLine, f.look.ink2)
                .text_decoration(
                    rune::TextDecoration::underline(0..4)
                        .color(f.look.ink2)
                        .thickness(1.)
                        .offset(2.),
                )
                .group_color(f.look.ink),
        )
        .help(OPRA)
        .on_press(|s: &mut State| super::super::open_link(s, OPRA));
        let note = self
            .catalogue
            .as_ref()
            .filter(|_| self.page == Page::Search)
            .and_then(|cat| {
                let text = if self.edit.text.trim().is_empty() {
                    tr!("{} models", crate::stats::count(cat.model_count() as u64))
                } else if self.capped {
                    tr!("Top 5 matches · Add a model number").to_owned()
                } else {
                    return None;
                };
                Some(
                    parts::words(&text, Type::SecondLine, f.look.ink2)
                        .align(Align::End)
                        .grow(1.)
                        .flex_basis(0.)
                        .shrink()
                        .min_w(0.),
                )
            });
        let source = if note.is_some() && (self.capped || wide < 340.) {
            link
        } else {
            row()
                .center_y()
                .min_w(0.)
                .shrink()
                .child(
                    parts::say(
                        &format!("{} ·", tr!("Headphone data")),
                        Type::SecondLine,
                        f.look.ink2,
                    )
                    .shrink()
                    .min_w(0.),
                )
                .child(link)
        };
        let footer = row()
            .w_full()
            .px(6.)
            .gap(6.)
            .center_y()
            .child(source)
            .children(note);
        // The footer belongs to the new list. If it travels independently
        // from the old height, the credit crosses the incoming rows.
        let contents = col()
            .key(key)
            .w_full()
            .shrink()
            .min_h(0.)
            .child(page.shrink().min_h(0.))
            .child(el().h(1.).mx(6.).my(5.).fill(f.look.hair))
            .child(footer);
        body.child(motion::answers(contents, f.still))
    }

    fn find(&self, f: &Form<'_>, wide: f32) -> El {
        let output = match f
            .s
            .preferences
            .sound
            .output
            .as_deref()
            .map(|state| &state.output)
        {
            Some(super::ActiveOutput::Local { name, .. }) => super::output_name(name),
            _ => tr!("Output device"),
        };
        let label = tr!("Search by brand or model");
        let keys = SearchBox {
            bar: "headphone-field",
            input: SEARCH,
            clear: "headphone-clear",
            shortcut: None,
            hint: label,
            open: false,
        };
        let field = search_box(f.s, wide - 24., &self.edit, keys, clear, |input| {
            input
                .label(label)
                .autofocus()
                .active_descendant(self.active())
                .on_edit_opt(|s: &mut State| Some(&mut s.preferences.sound.picker.as_mut()?.edit))
                .on_input_change(|s: &mut State, tx| {
                    if let Some(picker) = &mut s.preferences.sound.picker {
                        picker.search();
                        tx.scroll_to_instant(MATCHES, 0., 0.);
                    }
                })
                .on_input_key(typed)
        });
        let mut rows = list(MATCHES).role("listbox").label(f.tr("Headphones"));
        if self.hits.is_empty() {
            let status = if self.failed {
                f.note(&f.tr("The headphone list is unavailable."))
            } else if self.catalogue.is_none() {
                motion::waiting(f.note(&f.tr("Loading…")).key("headphone-loading"))
            } else {
                col()
                    .gap(2.)
                    .child(parts::words(
                        tr!("No matching model"),
                        Type::RowTitle,
                        f.look.ink,
                    ))
                    .child(f.note(tr!("Try the model number or a shorter name.")))
            };
            rows = rows.child(status.role("status").px(10.).py(12.));
        }
        for (i, hit) in self.hits.iter().enumerate() {
            let key = format!("headphone-hit-{i}");
            let current = selected(f.s).is_some_and(|p| p.display_name() == hit.display_name);
            let mut item = entry(f, &key, &hit.display_name)
                .role("option")
                .a11y_selected(i == self.at)
                .tab_index(-1)
                .keyboard_focus_only()
                .preserve_focus_on_press(true)
                .child(Glyph::Headphones.el(18., f.look.ink2))
                .child(title(f, &hit.display_name))
                .children(current.then(|| Glyph::Check.el(18., f.look.ink)))
                .on_aimed_press(
                    move |s| result(s, i).map(|hit| hit.id),
                    move |s, _| pick(s, i),
                );
            if i == self.at {
                item = item.fill(f.look.tone_hover);
                if let Some(edge) = f.look.edge {
                    item = item.border(1., edge);
                }
            }
            rows = rows.child(item);
        }
        col()
            .key("headphone-find")
            .w_full()
            .gap(6.)
            .child(col().px(8.).pt(6.).child(title(f, output)))
            .child(field.mx(4.))
            .child(rows)
    }

    fn saved(&self, f: &Form<'_>, choice: &super::HeadphoneSelection) -> El {
        let name = choice.display_name();
        let mut rows = list("headphone-saved-rows")
            .focus_group()
            .focus_group_axis(FocusGroupAxis::Vertical)
            .focus_group_wrap(true);
        let curve = self
            .curves
            .iter()
            .position(|c| c.curve_id == choice.curve_id);
        let detail = curve
            .map(|i| variant(&self.curves, i))
            .unwrap_or_else(|| details(&choice.details));
        let credit = join(&choice.author, &detail);
        let loading = self.catalogue.is_none() && !self.failed;
        if self.curves.len() > 1
            || curve.is_none() && !self.curves.is_empty()
            || loading && choice.curve_count > 1
        {
            let label = tr!("Change curve");
            let action = entry(f, CURVES, label)
                .description(&credit)
                .child(two_lines(f, label, &credit))
                .child(Glyph::Right.el(18., f.look.ink2));
            rows = rows.child(if loading {
                action
                    .key("headphone-loading-curve")
                    .disabled(true)
                    .busy(true)
            } else {
                action.on_press(|s: &mut State, tx: &mut Tx| turn(s, tx, Page::Curves))
            });
        } else {
            rows = rows.child(f.note(&credit).px(10.).py(6.));
        }
        if self.failed {
            rows = rows.child(
                f.note(tr!("The headphone list is unavailable."))
                    .px(10.)
                    .py(6.),
            );
        } else {
            rows = rows.child(
                menu::item(
                    f.look,
                    Say::new(CHANGE, tr!("Change model")),
                    menu::Row {
                        glyph: Some(Glyph::Search),
                        ..Default::default()
                    },
                )
                .on_press(|s: &mut State, tx: &mut Tx| turn(s, tx, Page::Search)),
            );
        }
        rows = rows.child(
            menu::item(
                f.look,
                Say::new("headphone-forget", tr!("Forget this model")),
                menu::Row {
                    glyph: Some(Glyph::Close),
                    ..Default::default()
                },
            )
            .on_press(|s: &mut State| choose(s, Edit::Forget)),
        );
        col()
            .key("headphone-saved")
            .w_full()
            .child(col().padding(8.).child(title(f, &name)))
            .child(menu::guarded(rows))
    }

    fn alternatives(&self, f: &Form<'_>, choice: &super::HeadphoneSelection) -> El {
        let back = felt(
            target(f.look, Say::new("headphone-back", tr!("Back")), true),
            0.96,
        )
        .size(32., 32.)
        .radius(16.)
        .hover_fill(f.look.hover)
        .child(Glyph::Left.el(18., f.look.ink))
        .on_press(|s: &mut State, tx: &mut Tx| turn(s, tx, Page::Saved));
        let head = row()
            .center_y()
            .gap(6.)
            .py(4.)
            .child(back)
            .child(title(f, &choice.display_name()));
        let mut rows = list("headphone-alternatives")
            .role("listbox")
            .label(tr!("Other curves"))
            .focus_group()
            .focus_group_axis(FocusGroupAxis::Vertical)
            .focus_group_wrap(true);
        for (i, curve) in self.curves.iter().enumerate() {
            let key = format!("headphone-curve-{i}");
            let on = curve.curve_id == choice.curve_id;
            let credit = if curve.recommended {
                join(&curve.author, tr!("Recommended"))
            } else {
                curve.author.clone()
            };
            let measurement = variant(&self.curves, i);
            let (name, details) = if measurement.is_empty() {
                (credit, measurement)
            } else {
                (measurement, credit)
            };
            let mut item = entry(f, &key, &name)
                .description(&details)
                .role("option")
                .a11y_selected(on)
                .child(two_lines(f, &name, &details))
                .on_press(move |s: &mut State| {
                    if let Some(choice) = selected(s)
                        && let Some(picker) = &s.preferences.sound.picker
                        && picker.page == Page::Curves
                        && let Some(curve) = picker.curves.get(i)
                    {
                        choose(
                            s,
                            Edit::Choose {
                                vendor: choice.vendor.clone(),
                                model: choice.model.clone(),
                                curve_id: Some(curve.curve_id.clone()),
                            },
                        );
                    }
                });
            if on {
                rows = rows.focus_group_active(&key);
                item = item
                    .fill(f.look.hover)
                    .child(Glyph::Check.el(18., f.look.ink));
            }
            rows = rows.child(item);
        }
        col()
            .key("headphone-other")
            .w_full()
            .gap(4.)
            .child(head)
            .child(menu::guarded(rows))
    }
}

fn list(key: &str) -> El {
    crate::ui::low_scroll(key).w_full().max_h(296.)
}

fn entry(f: &Form<'_>, key: &str, name: &str) -> El {
    felt(target(f.look, Say::new(key, name), true), 0.99)
        .w_full()
        .min_h(42.)
        .px(10.)
        .py(6.)
        .gap(10.)
        .radius(8.)
        .hover_fill(f.look.hover)
}

fn title(f: &Form<'_>, name: &str) -> El {
    text(name)
        .font(Type::RowTitle.style())
        .color(f.look.ink)
        .wrap()
        .wrap_anywhere()
        .shrink()
        .min_w(0.)
        .grow(1.)
}

fn two_lines(f: &Form<'_>, name: &str, detail: &str) -> El {
    col()
        .grow(1.)
        .min_w(0.)
        .flex_basis(0.)
        .gap(2.)
        .child(parts::words(name, Type::RowTitle, f.look.ink).wrap_anywhere())
        .children((!detail.is_empty()).then(|| f.note(detail).wrap_anywhere()))
}

fn join(a: &str, b: &str) -> String {
    if a.is_empty() {
        b.to_owned()
    } else if b.is_empty() {
        a.to_owned()
    } else {
        format!("{a} · {b}")
    }
}

fn details(text: &str) -> String {
    match text.strip_prefix("Measured by ") {
        Some(author) => tr!("Measured by {}", author),
        None => text.to_owned(),
    }
}

fn variant(curves: &[CurveInfo], index: usize) -> String {
    let curve = &curves[index];
    let same = |c: &CurveInfo| c.author == curve.author && c.details == curve.details;
    if !curves
        .iter()
        .enumerate()
        .any(|(i, c)| i != index && same(c))
    {
        return details(&curve.details);
    }
    let bands = curve.band_count;
    let count = trn!("{} band" | "{} bands" % bands, bands);
    let label = join(&details(&curve.details), &count);
    if curves
        .iter()
        .enumerate()
        .any(|(i, c)| i != index && same(c) && c.band_count == bands)
    {
        format!(
            "{label} · {} · #{}",
            super::path::db(curve.preamp_db),
            index + 1
        )
    } else {
        label
    }
}

#[cfg(all(test, feature = "probe"))]
mod tests {
    use super::*;
    use featherplay_audio::ActiveOutput;
    use featherplay_controller::controller::{HeadphoneState, UiEvent};

    #[test]
    fn choosing_a_model_keeps_the_catalogue_loaded_until_the_action_is_consumed() {
        let mut s = crate::probe::start("still-settings", true).unwrap();
        let mut rx = s.transport.capture_actions();
        s.event(UiEvent::Headphones(Box::new(HeadphoneState {
            output: ActiveOutput::Local {
                key: "usb".into(),
                name: "USB DAC".into(),
                sample_rate: 48000,
                fallback: false,
            },
            selection: None,
            at_limit: false,
            newer_file: false,
        })));
        let cat = HeadphoneCatalogue::open_blocking().unwrap();
        let mut picker = Box::<Picker>::default();
        picker.catalogue = Some(cat);
        picker.search();
        s.preferences.dropdown = Some(MODEL);
        s.preferences.sound.picker = Some(picker);
        assert!(HeadphoneCatalogue::is_loaded());

        pick(&mut s, 0);
        assert!(s.preferences.sound.picker.is_none());
        assert!(
            HeadphoneCatalogue::is_loaded(),
            "catalogue dropped before the queued Choose action reached the controller"
        );

        while rx.try_recv().is_ok() {}
        assert!(
            !HeadphoneCatalogue::is_loaded(),
            "catalogue must be released once the queued actions are consumed"
        );
    }
}
