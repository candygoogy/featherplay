//! Only the open picker owns the list. Neither a posted load from a previous
//! opening nor a departing row may choose something on a different output.
use std::sync::Arc;

use featherplay_controller::headphones::{CurveInfo, HeadphoneCatalogue, ModelHit};
use featherplay_controller::task;
use featherplay_core::{tr, trn};
use rune::{Align, El, FocusGroupAxis, Key, KeyEvent, TextEdit, Tx, col, el, row, text};

use super::{Edit, Form, MODEL, State, close_dropdown, open_dropdown, selected, send};
use crate::search::{SearchBox, search_box};
use crate::ui::motion;
use crate::ui::parts::dropdown::{self, INSET, Lines, PAD};
use crate::ui::parts::pop::Aimed as _;
use crate::ui::parts::{self, Glyph, Say, felt, menu, target};
use crate::ui::tokens::Type;

const SEARCH: &str = "headphone-search";
const MATCHES: &str = "headphone-matches";
const CHOSEN: &str = "headphone-model";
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
        tx.focus_when_shown(CHOSEN, tx.focus_visible());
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
            tx.focus_when_shown(format!("headphone-curve-{at}"), tx.focus_visible());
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
        let (page, mut inside, lines) = match (&self.page, selected(f.s)) {
            (Page::Saved, Some(choice)) => self.saved(f, choice),
            (Page::Curves, Some(choice)) => self.alternatives(f, choice),
            _ => self.find(f, wide),
        };
        inside.push(
            el().key("headphone-line")
                .h(1.)
                .mx(PAD)
                .my(5.)
                .fill(f.look.hair),
        );
        inside.push(self.source(f, wide));
        let label = f.tr("Headphones");
        let sheet = dropdown::Sheet {
            key: "headphone-picker",
            label: &label,
            role: "dialog",
            side: Align::End,
            wide,
            page,
            close: close_dropdown,
            inside,
            lines,
        };
        sheet.show(f.s, false)
    }

    /// Where the list comes from, and how much of it there is.
    fn source(&self, f: &Form<'_>, wide: f32) -> El {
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
        .on_press(pressed(|s, _| super::super::open_link(s, OPRA)));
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
            // Its own inset lies outside the edge of the rows.
            link.ml(-4.)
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
        row()
            .key("headphone-source")
            .w_full()
            .px(PAD)
            .gap(6.)
            .center_y()
            .child(source)
            .children(note)
    }

    fn find(&self, f: &Form<'_>, wide: f32) -> Held {
        let label = tr!("Search by brand or model");
        let keys = SearchBox {
            bar: "headphone-field",
            input: SEARCH,
            clear: "headphone-clear",
            shortcut: None,
            hint: label,
            open: false,
        };
        let mut field = search_box(f.s, wide - 2. * INSET, &self.edit, keys, clear, |input| {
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
        let mut rows = dropdown::rows(MATCHES)
            .min_h(dropdown::held(f.s, "search"))
            .role("listbox")
            .label(f.tr("Headphones"));
        if self.hits.is_empty() {
            let status = if self.failed {
                f.note(&f.tr("The headphone list is unavailable."))
            } else if self.catalogue.is_none() {
                // The first five come into the room they have already.
                rows = rows.min_h(5. * 36. + 4. * 3.);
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
            rows = rows.child(status.role("status").px(PAD).py(9.));
        }
        for (i, hit) in self.hits.iter().enumerate() {
            let key = format!("headphone-hit-{i}");
            let current = selected(f.s).is_some_and(|p| p.display_name() == hit.display_name);
            let mut item = dropdown::row(f.look, Say::new(&key, &hit.display_name))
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
                    pressed(move |s, _| pick(s, i)),
                );
            if current {
                item = item.description(f.tr("In use"));
            }
            if i == self.at {
                item = item.fill(f.look.tone_hover);
                if let Some(edge) = f.look.edge {
                    item = item.border(1., edge);
                }
            }
            rows = rows.child(item);
        }
        let mut lines = Lines::default();
        for child in &mut field.children {
            if child.key_ref() == Some("search-rim") {
                *child = lines.fit(std::mem::replace(child, el()));
            }
        }
        let field = col()
            .key("headphone-find")
            .mb(INSET)
            .child(lines.field(field.clip_rounded(11.)));
        ("search", vec![field, rows], lines)
    }

    fn saved(&self, f: &Form<'_>, choice: &super::HeadphoneSelection) -> Held {
        let name = choice.display_name();
        let mut list = dropdown::List::new("headphone-saved-rows", room(f), "menuitemradio");
        list.add(f.look, Say::new(CHOSEN, &name), CHOSEN, "", true, |s, _| {
            close_dropdown(s)
        });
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
            let words = col()
                .grow(1.)
                .min_w(0.)
                .flex_basis(0.)
                .child(parts::words(label, Type::Text, f.look.ink))
                .children((!credit.is_empty()).then(|| f.note(&credit).wrap_anywhere()));
            let action = dropdown::row(f.look, Say::new(CURVES, label))
                .role("menuitem")
                .description(&credit)
                .child(words)
                .child(list.end(Glyph::Right.el(18., f.look.ink2)));
            list.push(if loading {
                action
                    .key("headphone-loading-curve")
                    .disabled(true)
                    .busy(true)
            } else {
                action.on_press(pressed(|s, tx| turn(s, tx, Page::Curves)))
            });
        } else {
            list.push(f.note(&credit).px(PAD).py(6.));
        }
        if self.failed {
            let why = tr!("The headphone list is unavailable.");
            list.push(f.note(why).px(PAD).py(6.));
        } else {
            let change = action(f, CHANGE, tr!("Change model"), Glyph::Search);
            list.push(change.on_press(pressed(|s, tx| turn(s, tx, Page::Search))));
        }
        let forget = action(
            f,
            "headphone-forget",
            tr!("Forget this model"),
            Glyph::Close,
        );
        list.push(forget.on_press(pressed(|s, _| choose(s, Edit::Forget))));
        let (rows, lines) = list.parts(true);
        let rows = grouped(rows.role("menu").label(f.tr("Headphones")));
        ("saved", vec![rows], lines)
    }

    fn alternatives(&self, f: &Form<'_>, choice: &super::HeadphoneSelection) -> Held {
        let back = felt(
            target(f.look, Say::new("headphone-back", tr!("Back")), true),
            0.96,
        )
        .size(32., 32.)
        .radius(16.)
        .hover_fill(f.look.hover)
        .child(Glyph::Left.el(18., f.look.ink))
        .on_press(pressed(|s, tx| turn(s, tx, Page::Saved)));
        let head = row()
            .key("headphone-head")
            .center_y()
            .gap(4.)
            .pl(5.)
            .pr(PAD)
            .pb(4.)
            .child(back)
            .child(title(f, &choice.display_name()));
        let mut list = dropdown::List::new("headphone-alternatives", f.page, "option");
        let mut chosen = None;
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
            let say = Say::new(&key, &name);
            list.add(f.look, say, &curve.curve_id, &details, on, move |s, _| {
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
                chosen = Some(key);
            }
        }
        // The button goes on saying the model, whichever curve it has.
        let (mut rows, lines) = list.parts(false);
        if let Some(key) = chosen {
            rows = rows.focus_group_active(key);
        }
        let rows = grouped(rows.role("listbox").label(tr!("Other curves")));
        ("curves", vec![head, rows], lines)
    }
}

/// A page: its name, what is on it, and its answers.
type Held = (&'static str, Vec<El>, Lines);

/// As much as the name has on the button.
pub(super) fn room(f: &Form<'_>) -> f32 {
    f.col.min(340.)
}

fn grouped(rows: El) -> El {
    menu::guarded(
        rows.focus_group()
            .focus_group_axis(FocusGroupAxis::Vertical)
            .focus_group_wrap(true),
    )
}

fn pressed(act: impl Fn(&mut State, &mut Tx) + 'static) -> impl Fn(&mut State, &mut Tx) + 'static {
    move |s, tx| {
        if !dropdown::again(s, tx) {
            act(s, tx);
        }
    }
}

fn action(f: &Form<'_>, key: &str, name: &str, glyph: Glyph) -> El {
    dropdown::row(f.look, Say::new(key, name))
        .role("menuitem")
        .child(glyph.el(18., f.look.ink2))
        .child(
            parts::words(name, Type::Text, f.look.ink)
                .min_w(0.)
                .grow(1.),
        )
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
