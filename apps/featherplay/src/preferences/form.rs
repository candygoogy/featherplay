//! What the rows are made with: a switch, a few answers side by side, a value
//! that opens a list, buttons and steps. The parts draw them, and here they
//! get their settings.

use std::rc::Rc;

use featherplay_controller::controller::Change;
use featherplay_store::Settings;
use rune::{Align, Cx, El, Key, ScrollSpec, Side, Tx, col, row};

use super::aside::Side as Beside;
use super::editor::{self, Field};
use super::table::{self, Entry};
use super::{Open, State, save};
use crate::ui::look::Look;
use crate::ui::motion;
use crate::ui::parts::button::{On, Spot, round, words};
use crate::ui::parts::choice::Turn;
use crate::ui::parts::menu::{self, Row as Item};
use crate::ui::parts::{self, Can, Glyph, Inks, Say, choice, setting};
use crate::ui::tokens::Type;

/// The list of values that is open.
pub(super) const LIST: &str = "preferences-options";

#[derive(Clone, Copy)]
pub(super) struct Form<'a> {
    pub s: &'a State,
    pub cx: &'a Cx<State>,
    pub look: &'a Look,
    /// The rows' own width, inside their panel.
    pub col: f32,
    pub still: bool,
    /// The page's width, which is that of Library too.
    pub page: f32,
    pub side: Beside,
    /// What has to be turned on before this row does anything.
    pub needs: Option<&'a str>,
    /// The setting that the row is about.
    pub of: &'static str,
    /// The search only reads what it says. It draws no pictures for that and
    /// asks for no frames.
    pub reads: bool,
}

/// What a row holds besides its name.
#[derive(Default)]
pub(super) struct Row {
    /// At the right, or under the words where they have no room.
    pub controls: Vec<El>,
    /// How much room all the answers need on one line, before going to a list.
    pub choice_width: Option<f32>,
    /// In place of what the table says.
    pub text: Option<String>,
    /// A platform or file-specific explanation beside the title.
    pub info: Option<Box<parts::info::Info>>,
    /// What hangs under it, as wide as the row.
    pub below: Vec<El>,
    /// What it says turns with something outside of the app.
    pub turns: bool,
    /// The answers, for the search.
    pub answers: String,
    /// What its controls say of themselves besides, for those who hear them.
    pub about: String,
    /// The part of the profile's picture it changes.
    pub part: Option<&'static str>,
    /// It can ask before a step that cannot be taken back, and whether it does.
    pub warns: Option<bool>,
    /// The control for somebody who is sent here. Where that would remove, reset,
    /// send or fetch something there is none, and the row itself takes the focus.
    pub safe: Option<String>,
}

impl Row {
    pub(super) fn new(controls: impl IntoIterator<Item = El>) -> Self {
        Self {
            controls: controls.into_iter().collect(),
            ..Self::default()
        }
    }

    pub(super) fn text(self, text: String) -> Self {
        Self {
            text: Some(text),
            ..self
        }
    }

    pub(super) fn under(mut self, el: impl IntoIterator<Item = El>) -> Self {
        self.below.extend(el);
        self
    }

    pub(super) fn safe(self, key: impl Into<String>) -> Self {
        Self {
            safe: Some(key.into()),
            ..self
        }
    }

    pub(super) fn turns(self) -> Self {
        Self {
            turns: true,
            ..self
        }
    }

    pub(super) fn part(self, part: &'static str) -> Self {
        Self {
            part: Some(part),
            ..self
        }
    }
}

/// One of the answers of a setting.
pub(super) struct Answer<T> {
    pub value: T,
    pub label: String,
    /// The name of the group that starts here.
    pub head: Option<String>,
    /// More about it, under its name.
    pub small: String,
}

impl<T> Answer<T> {
    pub(super) fn new(value: T, label: String) -> Self {
        Self {
            value,
            label,
            head: None,
            small: String::new(),
        }
    }
}

/// The answers without their values, which only `act` knows. So the rows are
/// compiled once, not once for each type of setting.
struct Answers {
    all: Vec<Answer<()>>,
    /// The one that is chosen.
    at: Option<usize>,
    act: Act,
}

/// Choose the answer at this place.
type Act = Rc<dyn Fn(&mut State, usize)>;

impl Answers {
    fn new<T: Clone + PartialEq + 'static>(
        now: Option<&T>,
        answers: Vec<Answer<T>>,
        act: impl Fn(&mut State, T) + 'static,
    ) -> Self {
        let at = answers.iter().position(|a| now == Some(&a.value));
        let (values, all): (Vec<T>, _) = answers
            .into_iter()
            .map(|a| {
                let named = Answer {
                    value: (),
                    label: a.label,
                    head: a.head,
                    small: a.small,
                };
                (a.value, named)
            })
            .unzip();
        let act = Rc::new(move |s: &mut State, i: usize| act(s, values[i].clone()));
        Self { all, at, act }
    }
}

pub(crate) fn close_list(s: &mut State) {
    s.preferences.dropdown = None;
    s.preferences.sound.picker = None;
}

impl<'a> Form<'a> {
    pub(super) fn tr(&self, name: &'static str) -> String {
        self.s.tr(name)
    }

    /// For a control. One that cannot be used says what it needs.
    pub(super) fn can(&self) -> Can<'a> {
        self.needs.map_or(Can::Yes, Can::No)
    }

    /// Let a control do something, if it can be used. That is looked at again as
    /// it is pressed.
    pub(super) fn acts(&self, el: El, act: impl Fn(&mut State, &mut Tx) + 'static) -> El {
        if self.needs.is_some() {
            return el;
        }
        let of = self.of;
        el.on_press(move |s: &mut State, tx: &mut Tx| {
            if table::usable(s, of) {
                act(s, tx);
            }
        })
    }

    pub(super) fn does(&self, el: El, act: impl Fn(&mut State) + 'static) -> El {
        self.acts(el, move |s, _| act(s))
    }

    pub(super) fn quiet(&self, word: &str) -> Row {
        Row::new([setting::quiet(self.look, word)])
    }

    /// A sentence under a row, in the second ink.
    pub(super) fn note(&self, text: &str) -> El {
        parts::words(text, Type::SecondLine, self.look.ink2)
    }

    /// How it goes at the moment, after a dot.
    pub(super) fn status(&self, text: &str, well: bool) -> El {
        let theme = &self.s.theme;
        let ink = if well { theme.ok } else { theme.danger };
        let dot = rune::el().size(6., 6.).radius(3.).fill(ink);
        let halo = rune::el().size(10., 10.).radius(5.).fill(ink.alpha(0.26));
        let dot = rune::el()
            .size(10., 18.)
            .a11y_hidden()
            .child(halo.absolute(0., 4.))
            .child(dot.absolute(2., 6.));
        let words = self.note(text).grow(1.).flex_basis(0.).min_w(0.);
        let line = rune::row().w_full().gap(8.).items_start();
        line.child(dot).child(words)
    }

    pub(super) fn wrong(&self, text: &str) -> El {
        setting::wrong(self.look, text).key("pref-wrong")
    }

    pub(super) fn switch(&self, e: &Entry, on: bool, act: impl Fn(&mut State) + 'static) -> Row {
        self.turns(e, on, Box::new(act))
    }

    fn turns(&self, e: &Entry, on: bool, act: Box<dyn Fn(&mut State)>) -> Row {
        if self.reads {
            return Row::default();
        }
        let label = e.label(self.s);
        let key = format!("pref-{}", e.name);
        let say = Say::new(&key, &label).can(self.can());
        let switch = choice::switch(self.look, say, Turn::of(self.s, &key, on));
        // The switch it explains is the only control outside the card
        // that can take the same press. Never replay a dismissal on the page.
        let switch = switch.modal_exempt(self.s.info == Some(e.name) && self.needs.is_none());
        Row::new([self.does(switch, move |s| {
            s.info = None;
            act(s);
        })])
        .safe(key)
    }

    pub(super) fn toggle(
        &self,
        e: &Entry,
        read: fn(&Settings) -> bool,
        apply: fn(bool) -> Change,
    ) -> Row {
        self.switch(e, read(&self.s.settings), move |s: &mut State| {
            let change = apply(!read(&s.settings));
            save(s, change);
        })
    }

    pub(super) fn pill(&self, key: &str, label: &str, act: impl Fn(&mut State) + 'static) -> El {
        let say = Say::new(key, label).can(self.can());
        self.does(setting::act(self.look, say, false), act)
    }

    /// The way to a page of its own.
    pub(super) fn way(
        &self,
        key: &str,
        label: &'static str,
        act: impl Fn(&mut State) + 'static,
    ) -> Row {
        let label = self.tr(label);
        let say = Say::new(key, &label).can(self.can());
        let way = setting::way(self.look, say).mr(-6.);
        Row::new([self.does(way, act)]).safe(key)
    }

    /// Opens fields under the row, with the first of them ready to type in.
    pub(super) fn opens(&self, key: &str, label: &str, open: Open, first: Field) -> El {
        let say = Say::new(key, label).can(self.can());
        let button = setting::act(self.look, say, false);
        self.acts(button, move |s, tx| editor::begin(s, open, first, tx))
    }

    /// A word that does something, for what is rarer than the pill beside it.
    pub(super) fn word(&self, key: &str, label: &str, act: impl Fn(&mut State) + 'static) -> El {
        let say = Say::new(key, label).can(self.can());
        self.does(words(Inks::plain(self.look), self.look, say, false), act)
    }

    pub(super) fn press(
        &self,
        key: &str,
        label: &'static str,
        act: impl Fn(&mut State) + 'static,
    ) -> Row {
        Row::new([self.pill(key, &self.tr(label), act)])
    }

    fn named<T>(&self, answers: impl IntoIterator<Item = (T, &'static str)>) -> Vec<Answer<T>> {
        let answers = answers.into_iter();
        answers
            .map(|(value, label)| Answer::new(value, self.tr(label)))
            .collect()
    }

    /// Fixed answers that are saved as they are.
    pub(super) fn pick<T: Copy + PartialEq + 'static>(
        &self,
        e: &Entry,
        now: T,
        answers: impl IntoIterator<Item = (T, &'static str)>,
        change: fn(&Settings, T) -> Change,
    ) -> Row {
        self.answers(e, Some(now), None, self.named(answers), move |s, value| {
            let change = change(&s.settings, value);
            save(s, change);
        })
    }

    /// Show all the answers together if they fit.
    pub(super) fn side_by_side<T: Copy + PartialEq + 'static>(
        &self,
        e: &Entry,
        now: T,
        answers: impl IntoIterator<Item = (T, &'static str)>,
        change: fn(&Settings, T) -> Change,
    ) -> Row {
        let answers = self.named(answers);
        let all = answers.iter().map(|a| a.label.as_str()).collect::<Vec<_>>();
        let all = all.join(" ");
        if self.reads {
            return Row {
                answers: all,
                ..Row::default()
            };
        }
        let answers = Answers::new(Some(&now), answers, move |s: &mut State, value| {
            let change = change(&s.settings, value);
            save(s, change);
        });
        let mut row = self.chips(e, answers);
        row.answers = all;
        row
    }

    /// Up to three short answers stand side by side, more are in a list.
    pub(super) fn answers<T: Clone + PartialEq + 'static>(
        &self,
        e: &Entry,
        now: Option<T>,
        said: Option<String>,
        answers: Vec<Answer<T>>,
        act: impl Fn(&mut State, T) + 'static,
    ) -> Row {
        self.offers(e, said, Answers::new(now.as_ref(), answers, act))
    }

    fn offers(&self, e: &Entry, said: Option<String>, answers: Answers) -> Row {
        let letters: usize = answers.all.iter().map(|a| a.label.chars().count()).sum();
        let all = answers
            .all
            .iter()
            .fold(String::new(), |all, a| all + " " + &a.label);
        if self.reads {
            return Row {
                answers: all,
                ..Row::default()
            };
        }
        let few = answers.all.len() <= 3 && letters <= 24 && said.is_none();
        let mut row = if few {
            self.chips(e, answers)
        } else {
            let list = self.list(e, said, answers);
            Row::new([list]).safe(format!("pref-{}", e.name))
        };
        row.answers = all;
        row
    }

    /// The answers, and the key of the one that has the focus first.
    fn chips(&self, e: &Entry, answers: Answers) -> Row {
        let name = e.label(self.s);
        let names: Vec<_> = answers.all.iter().map(|a| a.label.as_str()).collect();
        let at = answers.at;
        let key = format!("pref-{}", e.name);
        let least = choice::answer_width(&names);
        let choices = format!("{key}-choices");
        if least > self.col {
            let list = self.list(e, None, answers).focus_return(choices);
            return Row::new([list]).safe(key);
        }
        let room = choice::Room::UpTo(self.col);
        let of = choice::Answers {
            label: &name,
            key: &key,
            names: &names,
            keys: &|i| format!("{key}-{i}"),
            chosen: at,
            room,
            can: self.can(),
        };
        let (act, row) = (answers.act, self.of);
        let group = choice::answers(self.s, &of, move |s, _, i| {
            if table::usable(s, row) {
                act(s, i);
            }
        });
        let mut group = group.key(choices).focus_return(&key).shrink().center_y();
        if let Some(why) = self.needs {
            group = group.aria_disabled(true).description(why);
        }
        let safe = format!("{key}-{}", at.unwrap_or(0));
        let name = e.name;
        if self.s.preferences.dropdown == Some(name) {
            let to = safe.clone();
            group = group.on_mount(move |s: &mut State, tx| {
                if s.preferences.dropdown == Some(name) {
                    close_list(s);
                }
                tx.focus_when_shown(&to, tx.focus_visible());
            });
        }
        let mut row = Row::new([group]).safe(safe);
        row.choice_width = Some(room.wide(&names));
        row
    }

    fn list(&self, e: &Entry, said: Option<String>, answers: Answers) -> El {
        let Answers {
            all: answers,
            at,
            act,
        } = answers;
        let (s, look, name) = (self.s, self.look, e.name);
        let label = e.label(s);
        let key = format!("pref-{name}");
        let said = said
            .or_else(|| at.map(|i| answers[i].label.clone()))
            .unwrap_or_default();
        let open = s.preferences.dropdown == Some(name);
        let show = move |s: &mut State, tx: &mut Tx| super::open_dropdown(s, name, tx);
        let say = Say::new(&key, &label).can(self.can());
        let value = choice::value(look, say, &said, open, self.still)
            .shrink()
            .fill(look.tone)
            .hover_fill(if say.live() {
                look.tone_hover
            } else {
                look.tone
            });
        if self.needs.is_some() {
            return value;
        }
        let value = value.on_key(move |s: &mut State, event, tx| {
            let down = event.key == Key::Down && event.mods == rune::Mods::ALT;
            if down {
                show(s, tx);
            }
            down
        });
        let value = self.acts(value, show);
        if !open {
            return value;
        }
        let longest = answers
            .iter()
            .map(|a| a.label.chars().count())
            .max()
            .unwrap_or_default();
        let wide = (longest as f32 * 7.5 + 84.).clamp(200., 330.);
        let mut list = menu::menu(look, LIST, &label, &key, wide)
            .role("listbox")
            .modal(true, |s: &mut State| s.post().send(close_list))
            .modal_wheel_outside(true)
            .anchored_fit(&key, Side::Bottom, Align::End, 4.);
        let mut rows = col()
            .key("preferences-options-rows")
            .w_full()
            .max_h(menu::LIST - 16.)
            .shrink()
            .min_h(0.)
            .scroll(ScrollSpec {
                stick_bottom: false,
            });
        for (i, answer) in answers.into_iter().enumerate() {
            if let Some(head) = &answer.head {
                rows = rows.child(menu::sub(look, head));
            }
            let chosen = at == Some(i);
            let key = format!("pref-{name}-{i}");
            if chosen {
                list = list.focus_group_active(&key);
            }
            let of = Item {
                chosen: Some(chosen),
                small: &answer.small,
                ..Item::default()
            };
            let item = menu::item(look, Say::new(&key, &answer.label), of)
                .role("option")
                .a11y_selected(chosen);
            let act = act.clone();
            rows = rows.child(item.on_press(move |s: &mut State| {
                if s.preferences.dropdown == Some(name) {
                    close_list(s);
                    if !chosen && table::usable(s, name) {
                        act(s, i);
                    }
                }
            }));
        }
        let still = self.still || s.preferences.by_keys;
        let list = list.child(menu::guarded(rows));
        let list = crate::frosted::Surface::Menu.apply(s, list);
        value.portal("home-popup", motion::pop(list, still))
    }

    /// Less, the value, more. `ends` says whether each of the two still goes on.
    pub(super) fn steps(
        &self,
        e: &Entry,
        said: &str,
        value: El,
        names: [&'static str; 2],
        goes: [bool; 2],
        act: fn(&mut State, i32),
    ) -> El {
        let step = |i: usize| {
            let key = format!("pref-{}-{}", e.name, if i == 0 { "less" } else { "more" });
            let label = self.tr(names[i]);
            let goes = goes[i] && self.needs.is_none();
            let can = match self.needs {
                Some(needs) => Can::No(needs),
                None if goes => Can::Yes,
                None => Can::No(said),
            };
            let glyph = if i == 0 { Glyph::Minus } else { Glyph::Plus };
            let by = if i == 0 { -1 } else { 1 };
            let say = Say::new(&key, &label).can(can);
            let button = round(
                self.look,
                Inks::plain(self.look),
                Spot::Row,
                say,
                glyph,
                On::Never,
            );
            if goes {
                self.does(button, move |s| act(s, by))
            } else {
                button
            }
        };
        row()
            .role("group")
            .label(e.label(self.s))
            .gap(2.)
            .center_y()
            .child(step(0))
            .child(value)
            .child(step(1))
    }

    /// Out of the fields or the question under a row, whatever became of what it
    /// needs. It is at least this wide.
    pub(super) fn cancel(&self, key: &str, wide: f32) -> El {
        setting::act(self.look, Say::new(key, &self.tr("Cancel")), false)
            .min_w(wide)
            .on_press(editor::shut)
    }

    /// Fields that open under a row, each with its name, and what ends them.
    /// `first` is what has to be done before they can be saved.
    pub(super) fn stack(
        &self,
        fields: impl IntoIterator<Item = (String, El)>,
        save: fn(&mut State, &mut Tx),
        first: Option<&str>,
    ) -> El {
        let look = self.look;
        let named = fields.into_iter().map(|(name, field)| {
            col()
                .w_full()
                .gap(5.)
                .child(parts::say(&name, Type::SecondLine, look.ink2))
                .child(field.w_full().max_w(420.))
        });
        let label = self.tr("Save");
        let say = Say::new("pref-save", &label).can(first.map_or(Can::Yes, Can::No));
        let mut done = setting::act(look, say, true);
        if first.is_none() {
            done = done.on_press(move |s: &mut State, tx: &mut Tx| save(s, tx));
        }
        let ends = row()
            .gap(12.)
            .center_y()
            .child(done)
            .child(self.cancel("pref-cancel", 0.));
        let fields = col()
            .key("pref-fields")
            .w_full()
            .gap(12.)
            .children(named)
            .child(ends);
        if self.s.preferences.opening_fields {
            fields.on_mount(super::frame::show_fields)
        } else {
            fields
        }
    }
}
