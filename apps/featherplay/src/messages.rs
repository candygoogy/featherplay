//! What the app says by itself: one small card on the bar's upper edge, over its middle.
//! What was done is said for a few seconds, with at most one thing to do about it. What
//! failed, or needs an answer, stays until it has one, and lets what was done go first.
//! Then comes what can be mended (`preferences::recovery`), and an update last.

mod card;
mod moves;
#[cfg(all(test, feature = "probe"))]
mod tests;
mod words;

use std::cell::Cell;
use std::rc::Rc;

use featherplay_core::model::Track;
use rune::{LiveRegion, Pixels, Tx, WakeKey};

pub(crate) use card::view;
use card::{KEY, Lay};
use moves::{Scene, Stage};
pub(crate) use words::{card as of_card, queue, songs as of_songs};

use crate::ui::parts::Glyph;
use crate::{State, art, preferences};

const LEAVES: WakeKey = WakeKey::new(u64::from_be_bytes(*b"msg-ends"));
const RESTS: WakeKey = WakeKey::new(u64::from_be_bytes(*b"msg-rest"));
const TURNS: WakeKey = WakeKey::new(u64::from_be_bytes(*b"msg-turn"));
/// How long the buttons of a card that took another's place do nothing. A press
/// that was meant for the last one still comes in this time.
const TURN: f64 = 0.6;
/// How long one stays, and how long with something to do.
pub(crate) const STAYS: [f64; 2] = [4., 6.];
/// The longest one waits for a pointer to leave its place.
const WAITS: f64 = 3.;

type Do = Rc<dyn Fn(&mut State)>;

/// A thing to do about a message.
#[derive(Clone)]
pub(crate) struct Act {
    pub key: &'static str,
    pub name: String,
    /// The answer the app needs.
    pub strong: bool,
    /// The message stays when this is pressed.
    pub aside: bool,
    /// Without a ground, and at the left when the buttons have their own row.
    pub plain: bool,
    act: Do,
}

/// What the message's cover shows of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Mark {
    Nothing,
    Done,
    /// It is not there any more.
    Gone,
    /// So many of so many.
    Part(usize, usize),
    Failed,
    /// A new version of the app.
    Update,
}

/// What a message belongs to, for one that is no longer true.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Topic {
    SettingsFile,
    Folders,
    Speaker,
    Room,
    Translation,
    Romanization,
    #[cfg_attr(feature = "probe", allow(dead_code))]
    Session,
}

#[derive(Clone)]
struct Cover {
    url: String,
    pixels: Pixels,
    round: bool,
}

#[derive(Clone)]
pub(crate) struct Message {
    /// What it is about, or all of it.
    thing: String,
    /// What happened to that.
    event: Option<String>,
    covers: Vec<Cover>,
    /// Where there is no cover.
    glyph: Glyph,
    mark: Mark,
    acts: Vec<Act>,
    /// The name of its close button.
    close: Option<&'static str>,
    on_close: Option<Do>,
    /// The edit of Up next it tells of, which its button undoes.
    edit: Option<u64>,
    /// It comes back after what is only mentioned.
    lasts: bool,
    /// None of its words are cut.
    whole: bool,
    topic: Option<Topic>,
}

impl Message {
    /// Something in one line, or in a line and what follows from it. A name with a full
    /// stop in it can only be in the first.
    pub(crate) fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        match text.rsplit_once(". ") {
            Some((thing, event)) => Self::of(thing, event),
            None => Self::line(whole(&text)),
        }
    }

    pub(crate) fn line(thing: impl Into<String>) -> Self {
        Self {
            thing: thing.into(),
            event: None,
            covers: Vec::new(),
            glyph: Glyph::Info,
            mark: Mark::Nothing,
            acts: Vec::new(),
            close: None,
            on_close: None,
            edit: None,
            lasts: false,
            whole: false,
            topic: None,
        }
    }

    pub(crate) fn of(thing: impl Into<String>, event: impl Into<String>) -> Self {
        Self {
            thing: thing.into(),
            event: Some(event.into()),
            ..Self::line("")
        }
    }

    /// It stays until it is answered.
    pub(crate) fn failed(self) -> Self {
        Self {
            mark: Mark::Failed,
            close: Some("dismiss-notice"),
            ..self
        }
    }

    pub(crate) fn done(self) -> Self {
        Self {
            mark: Mark::Done,
            glyph: Glyph::Check,
            ..self
        }
    }

    /// Of covers that it has already.
    pub(crate) fn gone(mut self) -> Self {
        for cover in &mut self.covers {
            if let Some(pale) = card::pale(&cover.pixels) {
                cover.pixels = pale;
            }
        }
        self.mark = Mark::Gone;
        self
    }

    pub(crate) fn part(self, done: usize, of: usize) -> Self {
        Self {
            mark: Mark::Part(done, of),
            ..self
        }
    }

    pub(crate) fn update(self) -> Self {
        Self {
            mark: Mark::Update,
            ..self
        }
    }

    pub(crate) fn glyph(self, glyph: Glyph) -> Self {
        Self { glyph, ..self }
    }

    /// The first three of these that the app has by now. It asks for none.
    pub(crate) fn covers<'a>(
        mut self,
        s: &State,
        urls: impl IntoIterator<Item = Option<&'a str>>,
    ) -> Self {
        for url in urls.into_iter().flatten() {
            if self.covers.len() == 3 {
                break;
            }
            if self.covers.iter().all(|cover| cover.url != url)
                && let Some(pixels) = art::held(s, url, card::COVER)
            {
                let (url, round) = (url.to_owned(), false);
                self.covers.push(Cover { url, pixels, round });
            }
        }
        if self.covers.is_empty() && self.event.is_some() && self.mark != Mark::Failed {
            self.glyph = Glyph::Note;
        }
        self
    }

    pub(crate) fn songs<'a>(self, s: &State, songs: impl IntoIterator<Item = &'a Track>) -> Self {
        let urls: Vec<_> = songs.into_iter().take(40).map(art::track_url).collect();
        self.covers(s, urls.iter().map(|url| url.as_deref()))
    }

    /// The pictures of artists.
    pub(crate) fn round(mut self) -> Self {
        for cover in &mut self.covers {
            cover.round = true;
        }
        self
    }

    pub(crate) fn act(self, name: impl Into<String>, act: impl Fn(&mut State) + 'static) -> Self {
        let strong = self.mark == Mark::Failed;
        self.button("notice-act", name, strong, act)
    }

    /// Opening a copy or import leaves the other action available.
    pub(crate) fn open(self, name: String, act: impl Fn(&mut State) + 'static) -> Self {
        if self.acts.is_empty() {
            self.act(name, act)
        } else {
            let first = !self.acts[0].plain;
            let mut message = self.button("notice-open", name, false, act).aside();
            // Secondary actions sit at the left when the buttons have their own row.
            if first {
                message.acts.rotate_right(1);
            } else if let Some(open) = message.acts.last_mut() {
                open.plain = false;
            }
            message
        }
    }

    /// Also available by Ctrl+Z without moving focus to the card.
    pub(crate) fn undo(self, name: String, act: impl Fn(&mut State) + 'static) -> Self {
        self.button("notice-undo", name, false, act).lasts()
    }

    pub(crate) fn button(
        mut self,
        key: &'static str,
        name: impl Into<String>,
        strong: bool,
        act: impl Fn(&mut State) + 'static,
    ) -> Self {
        self.close.get_or_insert("dismiss-notice");
        self.acts.push(Act {
            key,
            name: name.into(),
            strong,
            aside: false,
            plain: false,
            act: Rc::new(act),
        });
        self
    }

    /// The action checks or withdraws its own message.
    pub(crate) fn keep_on_press(mut self) -> Self {
        if let Some(act) = self.acts.last_mut() {
            act.aside = true;
        }
        self
    }

    /// The button it has last leaves the message where it is.
    pub(crate) fn aside(self) -> Self {
        self.keep_on_press().plain()
    }

    /// The button it has last gives way to the one that follows.
    pub(crate) fn plain(mut self) -> Self {
        if let Some(act) = self.acts.last_mut() {
            act.plain = true;
        }
        self
    }

    pub(crate) fn close(self, key: &'static str, act: impl Fn(&mut State) + 'static) -> Self {
        Self {
            close: Some(key),
            on_close: Some(Rc::new(act)),
            ..self
        }
    }

    /// It goes once this edit is not the one that can be undone (`outdated`).
    pub(crate) fn of_edit(self, number: u64) -> Self {
        Self {
            edit: Some(number),
            ..self
        }
    }

    /// What it has a button for can still be done after other news that changed
    /// nothing. Whoever says it has to withdraw it once that is not so.
    pub(crate) fn lasts(self) -> Self {
        Self {
            lasts: true,
            ..self
        }
    }

    /// A rare warning that has to be read to its end.
    pub(crate) fn whole(self) -> Self {
        Self {
            whole: true,
            ..self
        }
    }

    pub(crate) fn topic(self, topic: Topic) -> Self {
        Self {
            topic: Some(topic),
            ..self
        }
    }

    /// All of it in one sentence, as a screen reader has it.
    fn sentence(&self) -> String {
        let Some(event) = &self.event else {
            return self.thing.clone();
        };
        let dot = match self.mark {
            Mark::Done | Mark::Gone | Mark::Part(..) => ":",
            _ if self.thing.ends_with(['.', '?', '!', '…']) => "",
            _ => ".",
        };
        format!("{}{dot} {event}", self.thing)
    }

    /// One line, with nothing beside it.
    fn small(&self) -> bool {
        self.event.is_none() && self.covers.is_empty() && self.acts.is_empty() && !self.stays()
    }

    fn stays(&self) -> bool {
        matches!(self.mark, Mark::Failed | Mark::Update)
    }

    /// A short notice with artwork keeps one line for each part.
    fn wraps(&self) -> bool {
        self.stays() || self.covers.is_empty() && self.glyph != Glyph::Note
    }

    fn share(&self) -> Option<f32> {
        match self.mark {
            Mark::Part(done, of) => Some(done as f32 / of.max(1) as f32),
            _ => None,
        }
    }

    /// What of this looks as it did on the last one, by `moves::Part`.
    fn keeps(&self, last: &Self) -> [bool; 5] {
        let form = self.small() == last.small()
            && self.stays() == last.stays()
            && self.covers.len() == last.covers.len();
        let mut both = self.covers.iter().zip(&last.covers);
        let faded = |m: &Self| m.mark == Mark::Gone;
        let cover = form
            && faded(self) == faded(last)
            && match self.covers.is_empty() {
                true => self.glyph == last.glyph,
                false => both.all(|(a, b)| a.url == b.url),
            };
        let mut names = self.acts.iter().zip(&last.acts);
        let acts = self.acts.len() == last.acts.len()
            && self.close.is_some() == last.close.is_some()
            && names.all(|(a, b)| a.name == b.name && a.strong == b.strong);
        [
            cover,
            form && self.thing == last.thing && self.event.is_some() == last.event.is_some(),
            form && self.event == last.event,
            acts,
            cover && self.mark == last.mark,
        ]
    }

    fn has(&self, key: &str) -> bool {
        self.close == Some(key) || self.acts.iter().any(|act| act.key == key)
    }
}

impl<T: Into<String>> From<T> for Message {
    fn from(text: T) -> Self {
        Self::new(text)
    }
}

/// Without its full stop.
fn whole(text: &str) -> &str {
    text.strip_suffix('.')
        .filter(|t| !t.ends_with('.'))
        .unwrap_or(text)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Id {
    /// No other message has this number.
    Own(u64),
    Problem(usize),
    Update(u64),
}

struct Told {
    id: u64,
    message: Rc<Message>,
}

/// Where a card can stand, from the last view.
#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) struct Room {
    /// The middle it stands on, and its lower edge.
    pub middle: f32,
    pub foot: f32,
    /// The most it may be wide.
    pub most: f32,
}

impl Room {
    /// Over the middle of the bar, or at the foot of a window without one. `panel` is how
    /// much Up next takes on the right. The card gets narrower beside it, and where that
    /// leaves too little it stands in front of it.
    pub(crate) fn new(window: (f32, f32), bar: Option<[f32; 4]>, panel: f32) -> Self {
        let (width, height) = window;
        let ([x, y, wide, _], above) = match bar {
            Some(bar) => (bar, card::ABOVE),
            None => ([0., height, width, 0.], 12.),
        };
        let middle = x + wide * 0.5;
        let beside = if panel > 0. {
            2. * (width - panel - 12. - middle)
        } else {
            card::WIDEST
        };
        Self {
            middle,
            foot: y - above,
            most: beside.clamp(card::LEAST, card::WIDEST).min(wide - 24.),
        }
    }
}

/// Input queued during a slow frame still belongs to the last picture.
/// Wait until the frame that reaches the deadline has been shown.
#[derive(Clone, Copy)]
enum Turn {
    Until(f64),
    Through(u64),
}

#[derive(Default)]
pub(crate) struct Messages {
    number: u64,
    short: Option<Told>,
    /// One whose Undo can still be had. It comes back after the short one.
    kept: Option<Told>,
    /// What takes a while.
    work: Option<Told>,
    /// The last one is the newest, and is shown first.
    failed: Vec<Told>,
    /// When the short one has been there for long enough.
    until: Option<f64>,
    /// The pointer is over the card, or the keyboard in it.
    held: [bool; 2],
    said: Option<Id>,
    /// A card waits for the pointer until then.
    rests: Option<f64>,
    /// Where the pointer asked for a card or pressed one of its buttons.
    pressed: Option<[f32; 2]>,
    /// Its buttons took the place of others.
    turns: Option<Turn>,
    /// What had the focus before the card, and whether the card has it.
    from: Option<String>,
    inside: bool,
    stage: Stage,
    room: Cell<Room>,
}

impl Messages {
    fn own(&mut self) -> impl Iterator<Item = &mut Option<Told>> {
        [&mut self.short, &mut self.kept, &mut self.work].into_iter()
    }

    fn remove(&mut self, gone: impl Fn(&Told) -> bool) -> bool {
        let mut any = false;
        for place in self.own() {
            any |= place.take_if(|told| gone(told)).is_some();
        }
        let was = self.failed.len();
        self.failed.retain(|told| !gone(told));
        any || self.failed.len() != was
    }

    fn all(&self) -> impl Iterator<Item = &Told> {
        let first = self.short.iter().chain(&self.work);
        first.chain(self.failed.iter().rev())
    }

    #[cfg(all(test, feature = "probe"))]
    pub(crate) fn any(&self) -> bool {
        self.all().next().is_some()
    }

    /// It ends with the account that it is of, and is not seen going.
    pub(crate) fn hush(&mut self) {
        self.remove(|_| true);
        self.stage = Stage::default();
        (self.until, self.said, self.rests) = (None, None, None);
        (self.held, self.inside) = ([false; 2], false);
        self.turns = None;
    }

    /// The keyboard is in the card.
    pub(crate) fn inside(&self) -> bool {
        self.held[1]
    }

    /// A confirmation must have reached the front and still be the latest message.
    pub(crate) fn current(&self, number: u64) -> bool {
        self.number == number
            && self.said == Some(Id::Own(number))
            && self.all().next().is_some_and(|told| told.id == number)
    }

    /// The number of the last one.
    pub(crate) fn last(&self) -> u64 {
        self.number
    }

    pub(crate) fn undo_number(&self) -> Option<u64> {
        let told = self.kept.as_ref().or(self.short.as_ref())?;
        (told.message.edit.is_some() || told.message.has("notice-undo")).then_some(told.id)
    }
}

impl State {
    /// A card the listener asked for can appear under the pointer at once.
    pub(crate) fn requested_card(&mut self) {
        self.messages.pressed = Some(self.wheel.at.get());
    }

    /// Says it on the card, now or once what is there has gone.
    pub(crate) fn tell(&mut self, message: impl Into<Message>) {
        let message = Rc::new(message.into());
        if message.topic != Some(Topic::Folders)
            && (message.edit.is_some() || message.has("notice-undo"))
        {
            crate::folders::drop_quiet_undo(self);
        }
        let m = &mut self.messages;
        m.number += 1;
        let told = Told {
            id: m.number,
            message,
        };
        match told.message.mark {
            Mark::Part(..) => {
                // It goes on in its place.
                let id = m.work.as_ref().map_or(told.id, |work| work.id);
                m.work = Some(Told { id, ..told });
            }
            Mark::Failed => {
                let said = told.message.sentence();
                m.failed.retain(|old| old.message.sentence() != said);
                m.failed.push(told);
                // Newer news than what has nothing to do about it.
                m.short.take_if(|short| short.message.acts.is_empty());
            }
            _ => {
                (m.short, m.kept, m.until) = (Some(told), None, None);
            }
        }
        (self.wake())();
    }

    /// The same for what changed nothing. If an edit of Up next or of the library can be
    /// undone, it still can, and the message that offers it comes back after this one.
    pub(crate) fn mention(&mut self, message: impl Into<Message>) {
        let m = &mut self.messages;
        let offers = |told: &mut Told| told.message.edit.is_some() || told.message.lasts;
        let kept = m.kept.take().or_else(|| m.short.take_if(offers));
        self.tell(message);
        self.messages.kept = kept;
    }

    /// It failed, or needs an answer.
    pub fn notice(&mut self, message: impl Into<String>) {
        self.tell(Message::new(message).failed());
    }

    /// What took a while is over.
    pub(crate) fn worked(&mut self) {
        self.messages.work = None;
        (self.wake())();
    }

    /// Something was copied, or it was not.
    pub(crate) fn copied(&mut self, ok: bool, done: &'static str, failed: &'static str) {
        if ok {
            let link = done == "Link copied";
            let glyph = if link { Glyph::Link } else { Glyph::Check };
            self.tell(Message::new(self.tr(done)).glyph(glyph));
        } else {
            self.notice(self.tr(failed));
        }
    }

    /// Whether this message still waits or can be read.
    pub(crate) fn tells(&self, number: u64) -> bool {
        self.messages.all().any(|told| told.id == number)
    }

    pub(crate) fn tells_of(&self, topic: Topic) -> bool {
        self.messages
            .all()
            .any(|told| told.message.topic == Some(topic))
    }

    /// What it told of has changed.
    pub(crate) fn withdraw(&mut self, number: u64) {
        if self.messages.remove(|told| told.id == number) {
            (self.wake())();
        }
    }

    pub(crate) fn withdraw_of(&mut self, topic: Topic) {
        if self
            .messages
            .remove(|told| told.message.topic == Some(topic))
        {
            (self.wake())();
        }
    }

    /// What it says, or is about to.
    #[cfg(test)]
    pub(crate) fn said(&self) -> Option<String> {
        let told = self.messages.all().next()?;
        Some(told.message.sentence())
    }

    #[cfg(all(test, feature = "probe"))]
    pub(crate) fn dismiss_notice(&mut self) {
        self.messages.remove(|_| true);
    }
}

/// What the card that is there says, as a person has it.
#[cfg(all(test, feature = "probe"))]
pub(crate) fn read(rt: &rune::Runtime<State>) -> Option<String> {
    let shown = rt.state.messages.stage.open && rt.find(KEY).is_some();
    let mut all = rt.elements().into_iter();
    let card = all.find(|e| shown && e.key.as_deref() == Some(KEY))?;
    card.label.map(|label| label.to_string())
}

/// The edit of Up next it tells of, while it can be pressed.
pub(crate) fn undoes(s: &State) -> Option<u64> {
    let told = s.messages.kept.as_ref().or(s.messages.short.as_ref())?;
    told.message.edit
}

/// Only this edit of Up next can be undone now, or none. Whether it told of another.
pub(crate) fn outdated(s: &mut State, undo: Option<u64>) -> bool {
    let gone = undoes(s).is_some_and(|edit| Some(edit) != undo);
    if gone {
        if s.messages.kept.take().is_none() {
            s.messages.short = None;
        }
        (s.wake())();
    }
    gone
}

/// Undo the edit or action that the current card offers.
pub(crate) fn undo(s: &mut State, tx: &Tx) -> bool {
    let does = s.messages.undo_number().is_some();
    if does
        && !tx.key_repeat()
        && let Some(told) = s.messages.kept.take().or_else(|| s.messages.short.take())
        && let Some(act) = told.message.acts.first()
    {
        (act.act)(s);
        (s.wake())();
    }
    does
}

/// What a press on the card is for.
pub(crate) fn aim(s: &State) -> Option<Id> {
    s.messages.stage.shows()
}

/// What is on the card, if it still is this.
fn on(s: &State, id: Id) -> Option<Rc<Message>> {
    let now = s.messages.stage.now.as_ref()?;
    (aim(s) == Some(id)).then(|| now.message.clone())
}

/// What a button of the card would act on. One press has to begin and end on it.
fn target(s: &State) -> Option<Id> {
    s.messages.turns.is_none().then(|| aim(s)).flatten()
}

fn press(s: &mut State, id: Id, which: usize) {
    if target(s) != Some(id) {
        return;
    }
    let Some(message) = on(s, id) else { return };
    let Some(act) = message.acts.get(which) else {
        return;
    };
    s.requested_card();
    if let (Id::Own(number), false) = (id, act.aside) {
        s.messages.remove(|told| told.id == number);
    }
    (act.act)(s);
}

fn close(s: &mut State, id: Id) {
    if target(s) != Some(id) {
        return;
    }
    let Some(message) = on(s, id) else { return };
    s.requested_card();
    match (id, &message.on_close) {
        (Id::Own(number), _) => drop(s.messages.remove(|told| told.id == number)),
        (_, Some(act)) => act(s),
        _ => {}
    }
}

/// The drawer of a narrow window has its place.
fn away(s: &State) -> bool {
    s.hidden || s.desktop.hidden || s.sidebar.open
}

/// It stands on the tools for the picked songs while they are there.
fn lift(s: &State) -> f32 {
    if crate::playlists::selection_visible(s) {
        crate::playlists::TOOLS
    } else {
        0.
    }
}

/// It lies under something, so its time does not run.
fn covered(s: &State) -> bool {
    s.confirm_close || crate::menus::visible(s) || crate::search::visible(s)
}

/// What the card should say now.
fn wanted(s: &State) -> Option<Id> {
    if away(s) {
        return None;
    }
    let own = s.messages.all().next().map(|told| Id::Own(told.id));
    own.or_else(|| preferences::recovery::waits(s).map(Id::Problem))
        .or_else(|| preferences::announcement::waits(s).map(Id::Update))
}

fn message(s: &State, id: Id) -> Option<Rc<Message>> {
    match id {
        Id::Own(number) => {
            let told = s.messages.all().find(|told| told.id == number)?;
            Some(told.message.clone())
        }
        _ if let Some(shown) = on(s, id) => Some(shown),
        Id::Problem(_) => preferences::recovery::message(s).map(Rc::new),
        Id::Update(_) => preferences::announcement::message(s).map(Rc::new),
    }
}

/// The short one goes after its time, which only runs while it can be read.
fn ends(s: &mut State, tx: &mut Tx) {
    let shown = s.messages.stage.shows();
    let still = !covered(s) && s.messages.held == [false; 2];
    let m = &mut s.messages;
    if m.short.is_none() && m.kept.is_some() {
        (m.short, m.until) = (m.kept.take(), None);
    }
    let until = match &m.short {
        Some(told) if shown == Some(Id::Own(told.id)) && still => {
            let stays = STAYS[usize::from(!told.message.acts.is_empty())];
            *m.until.get_or_insert(tx.clock() + stays)
        }
        _ => {
            m.until = None;
            tx.cancel_wake(LEAVES);
            return;
        }
    };
    if tx.clock() < until {
        tx.wake_at_key(LEAVES, until);
    } else {
        (m.short, m.until) = (m.kept.take(), None);
        tx.cancel_wake(LEAVES);
    }
}

/// Whether the pointer rests where a card is about to come. It has a while to go away.
fn rests(s: &mut State, tx: &mut Tx, lay: &Lay) -> bool {
    let room = s.messages.room.get();
    let foot = room.foot - lift(s);
    let [x, y] = s.wheel.at.get();
    let under = s.messages.pressed != Some([x, y])
        && (x - room.middle).abs() <= lay.size[0] * 0.5
        && y <= foot
        && y >= foot - lay.size[1];
    let until = s.messages.rests.unwrap_or(tx.clock() + WAITS);
    if under && tx.clock() < until {
        s.messages.rests = Some(until);
        tx.wake_at_key(RESTS, until);
        return true;
    }
    false
}

/// The keyboard goes back to where it was once the button it is on has gone.
fn focus(s: &mut State, tx: &mut Tx) {
    let within = tx.focus_within(KEY);
    let focused = tx.focused();
    let m = &mut s.messages;
    let now = m.stage.now.as_ref().filter(|_| m.stage.open);
    let lost = match focused {
        None => m.inside,
        Some(key) => within && !now.is_some_and(|now| now.message.has(key)),
    };
    if lost {
        (m.inside, m.held[1]) = (false, false);
        match m.from.as_deref() {
            Some("sidebar-update") if tx.focus_visible() && s.page != crate::Page::Settings => {
                let narrow = s.class() == crate::ui::size::Class::Narrow;
                tx.focus_when_shown(if narrow { "sidebar" } else { "sidebar-update" }, true);
            }
            from => tx.return_focus(from.unwrap_or("play"), tx.focus_visible()),
        }
        return;
    }
    // The Update row goes away a frame before its card takes focus.
    // Ignore the temporary focus on the next row during that handover.
    let opening = !m.inside
        && m.from.as_deref() == Some("sidebar-update")
        && now.is_some_and(|scene| matches!(scene.id, Id::Update(_)));
    m.inside = within;
    if !within && !opening && focused != m.from.as_deref() && tx.focus_visible() {
        m.from = focused.map(str::to_owned);
    }
}

pub(crate) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    if s.messages.room.get().most == 0. {
        return false;
    }
    let was = s.messages.stage.moves();
    ends(s, tx);
    let now = tx.clock();
    match s.messages.turns {
        Some(Turn::Until(end)) if now >= end => {
            s.messages.turns = Some(Turn::Through(tx.frame_id()));
        }
        Some(Turn::Through(frame)) if frame != tx.frame_id() => s.messages.turns = None,
        _ => {}
    }
    let next = wanted(s).and_then(|id| Some((id, message(s, id)?)));
    if let Some((id, message)) = &next
        && s.messages.said != Some(*id)
        && !matches!(id, Id::Own(number) if matches!(s.messages.said, Some(Id::Own(old)) if old >= *number))
    {
        let mut line = message.sentence();
        for act in &message.acts {
            line = format!("{line}. {}", act.name);
        }
        tx.announce(line, LiveRegion::Polite);
        s.messages.said = Some(*id);
    }
    let mut dirty = false;
    let mut waits = false;
    let lift = lift(s);
    s.messages.stage.lift(lift, now);
    if let Some((id, message)) = next {
        let lay = Lay::in_room(&message, s.messages.room.get(), lift);
        let stage = &mut s.messages.stage;
        if stage.shows() == Some(id) {
            dirty = stage.change(message, lay.size, now);
        } else if stage.now.is_some() || !rests(s, tx, &lay) {
            let m = &mut s.messages;
            if let Some(last) = &m.stage.now {
                if last.id != id && (!last.message.acts.is_empty() || last.message.close.is_some())
                {
                    m.turns = Some(Turn::Until(now + TURN));
                    tx.wake_at_key(TURNS, now + TURN);
                }
            } else {
                m.turns = None;
                tx.cancel_wake(TURNS);
            }
            m.stage.take(Scene { id, message }, lay.size, now);
            if let Id::Problem(_) = id {
                preferences::recovery::shown(s);
            }
            dirty = true;
        } else {
            waits = true;
        }
        s.wheel.card_rise = if s.messages.stage.open {
            card::ABOVE + lay.size[1] + lift
        } else {
            0.
        };
    } else {
        dirty = s.messages.stage.leave();
        s.wheel.card_rise = 0.;
    }
    if !waits {
        s.messages.rests = None;
        tx.cancel_wake(RESTS);
    }
    // Its time begins with it: nothing else may come to look again.
    ends(s, tx);
    s.wheel.card_waits.set(waits);
    if !s.messages.stage.open {
        s.messages.held = [false; 2];
    }
    let travel = !s.hidden && !s.wheel.reduced.get();
    let stage = &mut s.messages.stage;
    dirty |= stage.step((&*tx).into(), travel);
    let moves = stage.moves();
    if moves != was {
        stage.followers.at(&moves);
    }
    if stage.moving() {
        tx.wake_after(std::time::Duration::ZERO);
    }
    focus(s, tx);
    dirty
}
