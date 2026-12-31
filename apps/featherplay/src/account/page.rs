//! The page on which a person signs in or chooses an account. It is told what
//! to show, so it can be looked at without one.

use featherplay_core::{text::plain, tr};
use rune::{Align, El, Tx, col, el, row};

use crate::State;
use crate::ui::motion;
use crate::ui::parts::{Glyph, Inks, Say, button, dropdown, felt, say, target, words};
use crate::ui::tokens::{Type, lifted, radius};

/// What a control of the page asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Act {
    Google,
    /// One of the browsers found.
    Browser(usize),
    /// The list of the others, open or closed.
    Which(bool),
    Paste,
    PasteNow,
    /// Out of a way that was begun, to all of them.
    Ways,
    Front,
    Guest,
    Keep,
    /// The account with this `Person::id`, wherever it is by now.
    Pick(String),
    Default,
    Refresh,
    Switch,
    Reconnect,
    AskOut,
    /// Whether signing out clears the queue, pins and stats as well.
    Clear(bool),
    /// The two answers to that.
    Stay,
    Out,
}

pub(crate) const INTRO: &str = /* tr */
    "Sign in to see your playlists and likes. You can search and listen to radio without an account.";
pub(crate) const CHECKING: &str = /* tr */ "Checking the session…";

pub(crate) struct Browser<'a> {
    pub name: &'a str,
    /// It keeps apps from reading its sign-in.
    pub blocked: bool,
}

pub(crate) struct Ways<'a> {
    pub intro: &'static str,
    /// Google's page can be opened from here.
    pub google: bool,
    /// None while they are looked for.
    pub browsers: Option<Vec<Browser<'a>>>,
    pub preferred: usize,
    pub default_unusable: bool,
    pub which: bool,
    /// Someone is signed in, and stays so until another one is.
    pub switching: bool,
}

pub(crate) struct Person {
    /// The account's own, so that a press ends when another comes to its place.
    pub id: String,
    pub name: String,
    pub detail: String,
    pub photo: Option<String>,
    pub active: bool,
}

pub(crate) enum Step<'a> {
    Ways(Ways<'a>),
    Browser(&'a str),
    #[cfg_attr(
        not(any(windows, feature = "probe")),
        allow(dead_code, reason = "the sign-in window is Windows-only")
    )]
    Window,
    Paste,
    Wait(&'static str, bool),
    /// After a sign-in, among several.
    Choose(People),
    /// Who is signed in.
    Account(People),
    Offline,
}

pub(crate) struct People {
    pub list: Vec<Person>,
    pub loading: bool,
    pub expired: bool,
}

pub(crate) struct Page<'a> {
    pub step: Step<'a>,
    /// What went wrong.
    pub message: Option<&'a str>,
    pub unsaved: bool,
    /// Where the session is kept. None until that is known.
    pub storage: Option<&'static str>,
    /// Presses made for an earlier one do nothing.
    pub revision: u64,
}

const ART: f32 = 220.;
/// The narrowest text column that sits beside the covers.
const BESIDE: f32 = 400. + GAP * 0.5 + ART;
const WORDS: f32 = 440.;
const GAP: f32 = 56.;
/// The key of the words, beside which Google's window opens.
pub(crate) const PLACE: &str = "account-words";

pub(super) fn on(control: El, revision: u64, act: Act) -> El {
    control.on_press(move |s: &mut State, tx: &mut Tx| super::act(s, tx, revision, act.clone()))
}

struct Draw<'a> {
    s: &'a State,
    revision: u64,
}

impl Draw<'_> {
    fn pill(&self, key: &str, label: &'static str, solid: bool, act: Act) -> El {
        let label = self.s.tr(label);
        let pill = button::pill(&self.s.look, Say::new(key, &label), solid, None);
        on(pill.h(36.).radius(18.), self.revision, act)
    }

    /// A button without a ground, whose word stands in line with the text.
    fn plain(&self, key: &str, label: &'static str, act: Act) -> El {
        let look = &self.s.look;
        let label = self.s.tr(label);
        let base = target(look, Say::new(key, &label), false)
            .h(36.)
            .px(14.)
            .radius(18.)
            .hover_fill(look.hover)
            .child(say(&label, Type::Button, look.ink2).group_color(look.ink));
        on(felt(base, 1.), self.revision, act)
    }

    fn title(&self, name: &str) -> El {
        words(name, Type::PageTitle, self.s.look.ink)
            .role("heading")
            .label(name)
    }

    fn sub(&self, line: &str) -> El {
        words(line, Type::Text, self.s.look.ink2).pt(crate::ui::tokens::space::PAGE_GAP)
    }

    /// What becomes of the password and the session, beside a lock.
    fn promise(&self, storage: Option<&'static str>) -> Option<El> {
        let look = &self.s.look;
        let line = words(&self.s.tr(storage?), Type::SecondLine, look.ink2)
            .grow(1.)
            .min_w(0.);
        Some(
            row()
                .w_full()
                .gap(10.)
                .items_start()
                .child(Glyph::Lock.el(16., look.ink2))
                .child(line),
        )
    }

    fn trouble(&self, message: &str) -> El {
        let look = &self.s.look;
        row()
            .w_full()
            .mt(18.)
            .px(14.)
            .py(12.)
            .gap(12.)
            .items_start()
            .radius(radius::SURFACE)
            .fill(look.raised)
            .role("alert")
            .label(message)
            .child(Glyph::Info.el(20., look.ink2))
            .child(words(message, Type::Text, look.ink).grow(1.).min_w(0.))
    }

    fn panel(&self) -> El {
        col()
            .w_full()
            .radius(radius::SURFACE)
            .fill(self.s.look.raised)
    }

    /// Numbered steps. The numbers are read with their words.
    fn steps(&self, list: &[(String, String)]) -> El {
        let look = &self.s.look;
        let mut steps = col().w_full().pt(22.).pb(20.).gap(18.).role("list");
        for (i, (name, line)) in list.iter().enumerate() {
            let number = (i + 1).to_string();
            let place = row()
                .size(24., 24.)
                .radius(12.)
                .center()
                .fill(look.tone)
                .child(say(&number, Type::Label, look.ink));
            let text = col()
                .grow(1.)
                .min_w(0.)
                .child(words(name, Type::RowTitle, look.ink))
                .child(words(line, Type::Text, look.ink2));
            steps = steps.child(
                row()
                    .w_full()
                    .gap(16.)
                    .items_start()
                    .role("listitem")
                    .label(format!("{number}. {name}. {line}"))
                    .child(place)
                    .child(text),
            );
        }
        steps
    }

    fn row(&self, picture: El, name: &str, line: &str) -> El {
        let look = &self.s.look;
        // What it says can change by itself.
        let said = (!line.is_empty()).then(|| {
            let said = words(line, Type::SecondLine, look.ink2).wrap_anywhere();
            motion::answers(said.key(line), self.s.wheel.reduced.get())
        });
        let lines = col()
            .grow(1.)
            .min_w(0.)
            .mount_whole()
            .child(words(name, Type::RowTitle, look.ink).wrap_anywhere())
            .children(said);
        row()
            .w_full()
            .min_h(58.)
            .px(14.)
            .py(10.)
            .gap(14.)
            .center_y()
            .child(row().w(24.).center().child(picture))
            .child(lines)
    }

    fn ways(&self, of: &Ways<'_>, page: &Page<'_>) -> El {
        let s = self.s;
        let base = col()
            .w_full()
            .child(self.title(&s.tr(/* tr */ "Bring your library")))
            .child(self.sub(&s.tr(of.intro)))
            .children(page.message.map(|m| self.trouble(m)));
        let last = if of.switching {
            self.plain("account-cancel-switch", "Cancel", Act::Keep)
        } else {
            self.plain("account-guest", "Continue without signing in", Act::Guest)
        };
        let choices = self.browsers(of).key("account-methods");
        let promise = self
            .promise(page.storage)
            .map(|p| p.key("account-privacy").pt(12.));
        if of.google {
            let google = self.window_action("account-window", "Sign in with Google", Act::Google);
            base.child(
                row()
                    .w_full()
                    .flex_wrap()
                    .center_y()
                    .gap(4.)
                    .pt(20.)
                    .child(google)
                    .child(last),
            )
            .children(promise)
            .child(choices.mt(24.))
        } else {
            base.child(choices.mt(20.))
                .children(promise)
                .child(row().pt(12.).ml(-14.).child(last))
        }
    }

    fn window_action(&self, key: &str, name: &'static str, action: Act) -> El {
        let label = self.s.tr(name);
        let button = button::pill(
            &self.s.look,
            Say::new(key, &label),
            true,
            Some(Glyph::Window),
        );
        on(button.h(44.).px(20.).radius(22.), self.revision, action)
    }

    fn browsers(&self, of: &Ways<'_>) -> El {
        let s = self.s;
        let look = &s.look;
        let globe = || Glyph::Globe.el(20., look.ink2);
        let mut panel = self.panel();
        let paste = s.tr(/* tr */ "Use a copied request or cookies");
        if let Some(list) = &of.browsers {
            let blocked = || {
                let names = list
                    .iter()
                    .filter(|b| b.blocked)
                    .map(|b| b.name)
                    .collect::<Vec<_>>()
                    .join(", ");
                tr!("A policy blocks sign-in through {}.", names)
            };
            let mut available = list.iter().enumerate().filter(|(_, b)| !b.blocked);
            let Some((fallback, _)) = available.next() else {
                let why = if list.is_empty() {
                    s.tr(/* tr */ "No supported browser found")
                } else {
                    blocked()
                };
                return panel.child(self.paste_row(&why));
            };
            // Keep the index in the original list. The launcher checks the same offer.
            let first = if list.get(of.preferred).is_some_and(|b| !b.blocked) {
                of.preferred
            } else {
                fallback
            };
            let name = tr!("Use {}", list[first].name);
            let mut line = s.tr(/* tr */ "Opens a temporary profile");
            if of.default_unusable {
                line = format!(
                    "{line}. {}",
                    s.tr("Your default browser can't be used to sign in")
                );
            }
            let more = available.next().is_some();
            let open = self.route(
                "account-browser",
                &name,
                &line,
                globe(),
                Act::Browser(first),
                !more,
            );
            let mut end = row().key("account-end").w_full().center_y().child(open);
            if more {
                let other = s.tr(/* tr */ "Another browser");
                let (say, revision) = (Say::new("account-which", &other), self.revision);
                let which = dropdown::compact(s, say, Glyph::Down, of.which);
                let mut which = dropdown::opens(which, move |s, tx| {
                    super::act(s, tx, revision, Act::Which(true));
                });
                if of.which {
                    which = which.portal("home-popup", self.which(list, first));
                }
                end = end
                    .child(el().w(1.).h(26.).fill(look.rail))
                    .child(row().px(8.).child(which));
            }
            panel = panel.child(motion::answers(end, s.wheel.reduced.get()));
            if list.iter().any(|b| b.blocked) {
                panel = panel.child(
                    words(&blocked(), Type::SecondLine, look.ink2)
                        .wrap_anywhere()
                        .ml(52.)
                        .mr(14.)
                        .pb(12.),
                );
            }
        } else {
            panel = panel.child(
                self.row(
                    globe(),
                    &s.tr("Use your browser"),
                    &s.tr("Looking for browsers…"),
                )
                .role("status"),
            );
        }
        panel
            .child(el().h(1.).ml(52.).mr(14.).fill(look.hair))
            .child(self.paste_row(&paste))
    }

    fn which(&self, list: &[Browser<'_>], first: usize) -> El {
        let s = self.s;
        let revision = self.revision;
        let label = s.tr("Another browser");
        let mut names = dropdown::List::new(
            "account-browsers-rows",
            dropdown::MAX_WIDTH,
            "menuitemradio",
        );
        for (i, browser) in list.iter().enumerate().filter(|(_, b)| !b.blocked) {
            let key = format!("account-browser-{i}");
            let say = Say::new(&key, browser.name);
            names.add(&s.look, say, browser.name, "", i == first, move |s, tx| {
                super::act(s, tx, revision, Act::Browser(i));
            });
        }
        names.show(
            s,
            "account-browsers",
            &label,
            Align::End,
            "menu",
            super::close_menu,
        )
    }

    fn route(&self, key: &str, name: &str, detail: &str, glyph: El, act: Act, arrow: bool) -> El {
        let look = &self.s.look;
        let body = self
            .row(glyph, name, detail)
            .grow(1.)
            .min_w(0.)
            .a11y_hidden();
        let mut base = target(look, Say::new(key, name), true)
            .grow(1.)
            .min_w(0.)
            .justify_start()
            .description(detail)
            .radius(radius::SURFACE)
            .hover_fill(look.hover)
            .child(body);
        if arrow {
            base = base.child(row().pr(14.).child(Glyph::Right.el(16., look.ink2)));
        }
        on(felt(base, 1.), self.revision, act)
    }

    fn paste_row(&self, detail: &str) -> El {
        let glyph = Glyph::Pen.el(20., self.s.look.ink2);
        self.route(
            "account-paste",
            &self.s.tr("Paste from any browser"),
            detail,
            glyph,
            Act::Paste,
            true,
        )
        .w_full()
    }

    fn paste(&self, page: &Page<'_>) -> El {
        let s = self.s;
        let keys = if cfg!(target_os = "macos") {
            "⌥⌘I"
        } else {
            "F12"
        };
        let list = [
            (
                s.tr(/* tr */ "Sign in at music.youtube.com"),
                s.tr(/* tr */ "Open a private window first"),
            ),
            (
                tr!("Press {} and open Network", keys),
                s.tr(/* tr */ "Filter for “browse”, then reload the page"),
            ),
            (
                s.tr(/* tr */ "Right-click the browse request"),
                s.tr(/* tr */ "Choose Copy as cURL"),
            ),
        ];
        let now = self.pill(
            "account-submit-paste",
            "Paste and sign in",
            true,
            Act::PasteNow,
        );
        let back = self.plain(
            "account-ways",
            /* tr */ "Back to the other ways",
            Act::Ways,
        );
        let note = s.tr("You can also paste a cookie header or cookies.txt.");
        col()
            .w_full()
            .child(self.title(&s.tr("Paste from any browser")))
            .child(self.sub(&s.tr(
                /* tr */ "Keep what you copy private. Clear your clipboard afterwards.",
            )))
            .children(page.message.map(|m| self.trouble(m)))
            .child(self.steps(&list))
            .child(row().flex_wrap().gap(8.).child(now).child(back))
            .child(words(&note, Type::SecondLine, s.look.ink2).pt(12.))
    }

    fn browser(&self, name: &str, page: &Page<'_>) -> El {
        let s = self.s;
        let list = [
            (
                s.tr(/* tr */ "Sign in on Google's page"),
                s.tr(/* tr */ "Use the account with your music"),
            ),
            (
                s.tr(/* tr */ "Close the browser window"),
                s.tr(/* tr */ "featherplay then checks your session"),
            ),
        ];
        col()
            .w_full()
            .child(self.title(&tr!("Finish in {}", name)))
            .child(self.sub(&tr!("This {} window uses a temporary profile.", name)))
            .child(self.steps(&list))
            .child(row().child(self.pill("account-cancel-browser", "Cancel", false, Act::Ways)))
            .children(self.promise(page.storage).map(|p| p.pt(16.)))
    }

    fn window(&self, page: &Page<'_>) -> El {
        let s = self.s;
        let front = self.window_action(
            "account-front",
            /* tr */ "Bring it to the front",
            Act::Front,
        );
        let cancel = self.plain("account-window-cancel", "Cancel", Act::Ways);
        col()
            .w_full()
            .child(self.title(&s.tr(/* tr */ "Finish in the sign-in window")))
            .child(self.sub(&s.tr(
                /* tr */ "Sign in on Google's page. The window closes automatically.",
            )))
            .child(
                row()
                    .flex_wrap()
                    .center_y()
                    .pt(20.)
                    .gap(4.)
                    .child(front)
                    .child(cancel),
            )
            .children(self.promise(page.storage).map(|p| p.pt(16.)))
    }

    fn people(&self, of: &People, choose: bool) -> Option<El> {
        let s = self.s;
        let look = &s.look;
        if of.loading {
            let line = words(&s.tr("Loading accounts…"), Type::Text, look.ink2);
            return Some(crate::ui::motion::waiting(
                line.pt(crate::ui::tokens::space::PAGE_GAP)
                    .role("status")
                    .key("account-loading"),
            ));
        }
        if of.list.is_empty() {
            return None;
        }
        let mut panel = self.panel().mt(crate::ui::tokens::space::PAGE_GAP);
        for (i, person) in of.list.iter().enumerate() {
            if i > 0 {
                panel = panel.child(el().h(1.).mx(14.).fill(look.hair));
            }
            let name = plain(person.name.trim());
            let end = if !person.active {
                None
            } else if choose {
                Some(say(&s.tr("Default"), Type::SecondLine, look.ink2))
            } else {
                Some(Glyph::Check.el(20., look.ink))
            };
            let mut label = name.to_string();
            let told = match (person.active, choose) {
                (true, true) => s.tr("Default"),
                (true, false) => s.tr("Current account"),
                _ => String::new(),
            };
            for part in [&person.detail, &told] {
                if !part.is_empty() {
                    label = format!("{label} · {part}");
                }
            }
            let key = format!("account-pick-{}", person.id);
            let lines = col()
                .grow(1.)
                .min_w(0.)
                .child(say(&name, Type::RowTitle, look.ink).help_when_truncated(name.as_ref()))
                .children((!person.detail.is_empty()).then(|| {
                    say(&person.detail, Type::SecondLine, look.ink2)
                        .help_when_truncated(&person.detail)
                }));
            let fill = |base: El| {
                base.w_full()
                    .min_h(60.)
                    .px(14.)
                    .py(10.)
                    .gap(14.)
                    .justify_start()
                    .center_y()
                    .radius(radius::SURFACE)
                    .child(face(s, &name, person.photo.as_deref(), 40.))
                    .child(lines)
                    .children(end)
            };
            panel = panel.child(if person.active && !choose {
                fill(row().key(key.as_str()).label(&label))
            } else {
                let base = target(look, Say::new(&key, &label), true).hover_fill(look.hover);
                on(fill(base), self.revision, Act::Pick(person.id.clone()))
            });
        }
        Some(panel)
    }

    // Keep commands that work during the lookup above the incoming accounts.
    // They are two points higher than the title, which begins as on every page.
    fn account_heading(&self, title: &str, switch: bool) -> El {
        row()
            .flex_wrap()
            .center_y()
            .gap(8.)
            .child(self.title(title).grow(1.))
            .children(switch.then(|| {
                self.pill(
                    "account-switch",
                    "Switch Google account",
                    false,
                    Act::Switch,
                )
                .mt(-1.)
                .mb(-1.)
            }))
            .child(
                self.plain("account-out", "Sign out", Act::AskOut)
                    .mt(-1.)
                    .mb(-1.),
            )
    }

    fn choose(&self, of: &People, page: &Page<'_>) -> El {
        let s = self.s;
        let line = if of.loading || of.list.is_empty() {
            String::new()
        } else {
            tr!(
                "There are {} accounts here. Each has its own library.",
                of.list.len()
            )
        };
        let mut acts = row().flex_wrap().pt(16.).gap(8.);
        if !of.loading {
            if of.expired {
                acts = acts.child(self.pill("account-switch", "Sign in", true, Act::Switch));
            }
            if of.list.is_empty() {
                acts = acts.child(self.pill(
                    "account-refresh",
                    "Try again",
                    !of.expired,
                    Act::Refresh,
                ));
            }
            if !of.expired {
                acts = acts.child(self.pill(
                    "account-default",
                    "Use default account",
                    false,
                    Act::Default,
                ));
            }
        }
        let later = s.tr(
            /* tr */ "You can change it later, from your name in the sidebar.",
        );
        col()
            .w_full()
            .child(self.account_heading(&s.tr("Choose an account"), false))
            .children((!line.is_empty()).then(|| self.sub(&line)))
            .children(page.message.map(|m| self.trouble(m)))
            .children(self.people(of, true))
            .children((!of.loading).then_some(acts))
            .child(words(&later, Type::SecondLine, s.look.ink2).pt(16.))
    }

    fn account(&self, of: &People, page: &Page<'_>) -> El {
        let s = self.s;
        let refresh = if of.list.is_empty() {
            "Try again"
        } else {
            "Refresh accounts"
        };
        col()
            .w_full()
            .child(self.account_heading(&s.tr("Account"), true))
            .children(page.message.map(|m| self.trouble(m)))
            .children(self.people(of, false))
            .children((!of.loading).then(|| {
                row()
                    .pt(16.)
                    .child(self.pill("account-refresh", refresh, false, Act::Refresh))
            }))
    }

    fn offline(&self, page: &Page<'_>) -> El {
        let s = self.s;
        let line = s.tr("Can't reach the music service. Your sign-in is still saved.");
        let again = self.pill("account-reconnect", "Try again", true, Act::Reconnect);
        let out = self.plain("account-out", "Sign out", Act::AskOut);
        col()
            .w_full()
            .child(self.title(&s.tr("Account")))
            .child(self.sub(&line))
            .children(page.message.map(|m| self.trouble(m)))
            .child(row().flex_wrap().pt(22.).gap(8.).child(again).child(out))
    }

    fn wait(&self, line: &'static str, cancel: bool, room: f32) -> El {
        let s = self.s;
        let cancel = cancel.then(|| {
            row()
                .pt(20.)
                .child(self.pill("account-cancel-paste", "Cancel", false, Act::Ways))
        });
        col()
            .w_full()
            .role("status")
            .child(self.title(&s.tr(line)))
            .children((line == CHECKING).then(|| {
                crate::ui::parts::slide::loading(
                    Inks::plain(&s.look),
                    room.min(WORDS),
                    s.wheel.reduced.get(),
                )
                .key("account-checking")
                .mt(crate::ui::tokens::space::PAGE_GAP)
            }))
            .children(cancel)
    }
}

/// Somebody's photo. The first letters of the name stand there until it comes, and where
/// there is none.
pub(crate) fn face(s: &State, name: &str, photo: Option<&str>, side: f32) -> El {
    let mut parts = name
        .split_whitespace()
        .filter_map(|w| w.chars().find(|c| c.is_alphanumeric()));
    let first = parts.next().unwrap_or('?');
    let last = parts.next_back().filter(|_| side >= 32.);
    let letters = [Some(first), last];
    let letters: String = letters
        .into_iter()
        .flatten()
        .flat_map(char::to_uppercase)
        .collect();
    let style = match side {
        ..32. => Type::Label,
        32. ..48. => Type::Button,
        _ => Type::Section,
    };
    let letters = row()
        .size(side, side)
        .radius(side * 0.5)
        .center()
        .fill(s.look.tone)
        .a11y_hidden()
        .child(say(&letters, style, s.look.ink));
    match photo {
        Some(photo) => row()
            .size(side, side)
            .a11y_hidden()
            // Whoever places the face gives it a key of its own.
            .child(s.portrait(photo, side, letters).key("account-photo")),
        None => letters,
    }
}

/// The sleeve of a kind that is still to come.
#[derive(Clone, Copy)]
pub(crate) enum Kind {
    Liked,
    Playlists,
    Albums,
    Artists,
}

pub(crate) fn sleeve(s: &State, kind: Kind, side: f32) -> El {
    let look = &s.look;
    let corner = match kind {
        Kind::Artists => side * 0.5,
        _ => radius::cover(side),
    };
    let base = el().size(side, side).radius(corner).center();
    let edge = look.edge.unwrap_or(look.hair);
    let glyph = match kind {
        Kind::Liked => Glyph::Heart,
        Kind::Albums => Glyph::Disc,
        Kind::Artists => Glyph::Artist,
        Kind::Playlists => {
            let half = (side - 3.) * 0.5;
            let part = || el().size(half, half).fill(look.no_cover);
            let line = || row().gap(3.).child(part()).child(part());
            let parts = col().gap(3.).child(line()).child(line());
            return base.clip_rounded(corner).border(1., edge).child(parts);
        }
    };
    let jacket = base
        .fill(look.no_cover)
        .border(1., edge)
        .child(glyph.el((side * 0.25).clamp(22., 34.), look.ink2));
    lifted(look, jacket)
}

/// Three sample sleeves from Home. This never reads the listener's library.
fn samples() -> [rune::Shape; 3] {
    use rune::{Color, LineCap, Shape};
    let ink = Color::srgb;
    let paper = ink(0xf8ecd6);
    let sun = ink(0xe98b46);
    let night = ink(0x39212c);
    let canvas = || Shape::new().view_box(240., 232.);
    let blue = canvas()
        .fill_svg(
            "M95 6 Q96 0 102 1 L235 25 Q241 26 239 33 L214 171 Q213 178 206 176 L67 152 Z",
            ink(0x4052a8),
        )
        .fill_svg(
            "M100 75 Q151 57 170 137 Q194 126 222 130 L214 171 Q213 178 206 176 L90 156 Z",
            ink(0x2d3b82),
        )
        .stroke_svg(
            "M98 11 L131 55 M114 5 L134 55 M132 8 L140 55 M157 13 L144 55 M186 18 L155 55 \
                     M210 23 L160 58 M235 48 L163 62 M228 84 L164 68 M221 119 L165 74",
            2.,
            LineCap::Round,
            ink(0x5767b8),
        )
        .stroke_svg("M95 14h1 M116 19h1 M172 28h1 M190 50h1 M208 43h1 M226 37h1 M202 77h1 M187 96h1 M196 102h1", 1.5, LineCap::Round, paper);
    let sea = canvas()
        .fill_svg(
            "M6 60 L143 35 Q151 33 152 41 L177 179 L26 207 L0 68 Q-1 61 6 60 Z",
            ink(0x4ca3a3),
        )
        .fill_svg("M14 141 L45 135 L43 211 L26 207 Z", ink(0x317d81))
        .stroke_svg(
            "M90 76 Q96 68 111 73 M100 66 Q106 60 114 63 M120 60 Q127 56 135 59",
            2.,
            LineCap::Round,
            paper,
        );
    let sun = canvas()
        .rounded_rect([25., 77., 154., 154.], 6., night)
        .fill_svg("M57 167 A45 46 0 0 1 147 167 Z", sun)
        .fill_svg("M146 93 A11 11 0 0 0 156 113 A14 14 0 0 1 146 93 Z", paper)
        .stroke_svg(
            "M25 169h154 M25 176h154 M25 183h154 M25 190h154 M25 197h154 \
                     M25 204h154 M25 211h154 M25 218h154 M26 225h152",
            4.,
            LineCap::Butt,
            ink(0x291a23),
        )
        .stroke_svg(
            "M74 170h16 m4 0h16 m4 0h16 M77 177h14 m4 0h14 m4 0h14 \
                     M79 184h14 m2 0h14 m2 0h14 M80 191h12 m4 0h12 m4 0h12 \
                     M81 198h12 m3 0h12 m3 0h12 M83 205h10 m4 0h10 m4 0h10 \
                     M85 212h10 m2 0h10 m2 0h10 M86 219h8 m4 0h8 m4 0h8 \
                     M88 226h8 m2 0h8 m2 0h8",
            2.,
            LineCap::Butt,
            sun,
        );
    [blue, sea, sun]
}

fn library(s: &State, room: f32, beside: bool, waiting: bool) -> El {
    /// The room between the two columns of names.
    const BETWEEN: f32 = 28.;
    let width = room.min(240.);
    let label = |name| {
        words(&s.tr(name), Type::Label, s.look.ink2)
            .max_w((room.min(292.) - BETWEEN) * 0.5)
            .wrap_anywhere()
    };
    let column = |names: [&'static str; 3]| col().gap(12.).children(names.map(label));
    let reduced = s.wheel.reduced.get();
    // The sleeves come together as the next step opens. Keep the same three
    // elements so a quick Back reverses the movement wherever it has got to.
    let height = width * 232. / 240.;
    let mut stack = el().size(width, height).mb(18.);
    let tuck = if waiting { width / 10. } else { 0. };
    for (shape, (x, y)) in samples()
        .into_iter()
        .zip([(-tuck, tuck), (tuck, 0.), (0., -tuck)])
    {
        let cover = rune::canvas(shape)
            .absolute(0., 0.)
            .size(width, height)
            .offset(x, y);
        let cover = if reduced {
            cover
        } else {
            motion::moves("sleeve", cover.offset_motion(motion::TURN))
        };
        stack = stack.child(cover);
    }
    let names = row()
        .gap(BETWEEN)
        .items_start()
        .child(column(["Liked songs", "Albums", "Podcasts"]))
        .child(column(["Playlists", "Artists", "History"]));
    let art = col()
        .key("account-sleeves")
        .w(if beside { room.min(292.) } else { room })
        .items_center()
        .pt(if beside { 50. } else { 0. })
        .gap(12.)
        .a11y_hidden()
        .inert()
        .child(stack)
        .children((!waiting).then(|| motion::rise(names.key("account-library-names"), reduced)));
    motion::rise(art, reduced)
}

pub(crate) fn view(s: &State, page: &Page<'_>, width: f32, gutter: f32) -> El {
    let draw = Draw {
        s,
        revision: page.revision,
    };
    let beside = width >= BESIDE;
    let gap = (width - WORDS - ART).clamp(GAP * 0.5, GAP);
    let room = if beside {
        WORDS.min(width - gap - ART)
    } else {
        width
    };
    let (key, words) = match &page.step {
        Step::Ways(of) => ("ways", draw.ways(of, page)),
        Step::Browser(name) => ("browser", draw.browser(name, page)),
        Step::Window => ("window", draw.window(page)),
        Step::Paste => ("paste", draw.paste(page)),
        Step::Wait(line, cancel) => ("wait", draw.wait(line, *cancel, room)),
        Step::Choose(of) => ("choose", draw.choose(of, page)),
        Step::Account(of) => ("account", draw.account(of, page)),
        Step::Offline => ("offline", draw.offline(page)),
    };
    let unsaved = page.unsaved.then(|| {
        draw.trouble(
            &s.tr("featherplay couldn't save your sign-in. It lasts until featherplay closes."),
        )
    });
    let bare = matches!(page.step, Step::Account(_) | Step::Offline);
    let waiting = matches!(
        page.step,
        Step::Window | Step::Browser(_) | Step::Paste | Step::Wait(..)
    );
    let words = col()
        .key(format!("account-{key}"))
        // A choice can be below the fold. Start its instructions at the first step.
        .on_mount(|_: &mut State, tx| tx.scroll_to_instant("account-page", 0., 0.))
        .w_full()
        .child(words)
        .children(unsaved);
    let words = col()
        .key(PLACE)
        .w(room)
        .max_w(WORDS.max(if beside { 0. } else { width.min(560.) }))
        .child(motion::answers(words, s.wheel.reduced.get()));
    let mut base = if beside {
        row().gap(gap).items_start()
    } else {
        col().gap(50.)
    };
    base = base.w_full().child(words);
    if !bare {
        let space = if beside { width - room - gap } else { width };
        base = base.child(library(s, space, beside, waiting));
    }
    crate::ui::scroll("account-page")
        .ml(-gutter)
        .w(width + 2. * gutter)
        .px(gutter)
        .pb(32.)
        .child(base)
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn the_picker_grows_below_the_account_commands() {
    let _scope = rune::tooling::HeadlessScopeGuard::enter();
    for step in ["choose", "account"] {
        let mut s = crate::probe::start("still-home", true).unwrap();
        super::preview(&mut s, step);
        s.account.unnamed = true;
        let draw = |s: &State, _: &mut rune::Cx<State>| {
            let mut of = super::people(s);
            of.loading = s.account.unnamed;
            let choose = s.account.shown.as_deref() == Some("choose");
            let page = Page {
                step: if choose {
                    Step::Choose(of)
                } else {
                    Step::Account(of)
                },
                message: None,
                unsaved: false,
                storage: None,
                revision: 0,
            };
            view(s, &page, 440., 0.)
        };
        let mut rt = rune::Runtime::new(s, draw, (440., 600.), rune::Env::new(true, 1.));
        rt.set_system_reduced_motion(true);
        rt.frame(0.);
        let (x, y) = rt.find("account-out").unwrap();
        rt.pointer_move(x, y);
        rt.update(|s, _| s.account.unnamed = false);
        rt.frame(0.);
        let first = rt.presented("account-pick-maren-holt").unwrap().0;
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.);
        assert!(
            super::asks_out(&rt.state),
            "Sign out at {x}, {y}, first account at {first:?}"
        );
    }
}

#[cfg(all(test, feature = "probe"))]
#[test]
fn the_library_labels_fit_beside_sign_in_above_the_bar() {
    use rune::tooling::HeadlessScopeGuard;
    let _scope = HeadlessScopeGuard::enter();
    let mut s = crate::probe::start("still-home", true).unwrap();
    super::preview(&mut s, "ways");
    let mut rt = crate::browse::tests::still(s, (1100., 600.));
    rt.frame(0.25);
    let [x, _, w, _] = rt.presented(PLACE).unwrap().0;
    let mut labels = rt
        .elements()
        .into_iter()
        .filter(|e| e.path.contains("account-page") && e.rect[0] >= x + w && e.text.is_some())
        .peekable();
    assert!(labels.peek().is_some());
    for label in labels {
        assert!(
            !label.text_cut && label.rect[1] + label.rect[3] <= rt.state.wheel.bar_top.get(),
            "{:?} at {:?}",
            label.text,
            label.rect
        );
    }
}
