//! A single WEB discussion. Nothing in this module is serialised to storage or logs.
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    Offline,
    Unverified,
    Unavailable,
    Disabled,
    Restricted,
    Wait(u64),
    Invalid,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Cursor(pub(crate) String);

impl Cursor {
    pub fn fixture(n: u8) -> Self {
        Self(format!("fixture-{n}"))
    }
}

#[derive(Clone, Default)]
pub struct Page {
    /// An absent header can inherit a verified form. An empty one cannot.
    pub has_header: bool,
    pub actor: Option<Actor>,
    pub no_channel: bool,
    pub forms: Forms,
    pub count: String,
    pub paused: bool,
    pub sorts: [Option<Cursor>; 2],
    pub newest: bool,
    pub rows: Vec<Comment>,
    pub more: Option<Cursor>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Vote {
    Like,
    Dislike,
    #[default]
    None,
}

#[derive(Clone, Default)]
pub struct Comment {
    pub state_key: String,
    pub forms: Forms,
    pub id: String,
    pub parent: Option<String>,
    pub author: String,
    pub channel: Option<String>,
    pub avatar: Option<String>,
    pub when: String,
    pub text: String,
    pub links: Vec<Link>,
    pub pinned: bool,
    pub heart: bool,
    pub creator: bool,
    pub verified: bool,
    pub likes: String,
    pub liked: String,
    pub vote: Vote,
    pub replies: String,
    pub more: Option<Cursor>,
}

#[derive(Clone)]
pub struct Link {
    pub range: Range<usize>,
    pub to: Destination,
}

#[derive(Clone)]
pub enum Destination {
    Seek(u64),
    Web(reqwest::Url),
}

pub fn video_id(id: &str) -> bool {
    id.len() == 11 && identifier(id)
}

pub(crate) fn identifier(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 256
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

pub(crate) fn is_bidi(c: char) -> bool {
    matches!(
        c,
        '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{206f}'
    )
}

pub fn web(raw: &str) -> Option<reqwest::Url> {
    if raw.len() > 2048
        || raw.contains('\\')
        || raw
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || is_bidi(c))
    {
        return None;
    }
    let after_scheme = raw
        .strip_prefix("https://")
        .or_else(|| raw.strip_prefix("http://"))?;
    let authority = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
    if authority.contains('@') {
        return None;
    }
    let url = reqwest::Url::parse(raw).ok()?;
    let host = url.domain()?.trim_end_matches('.');
    (host.contains('.')
        && !host.starts_with('.')
        && !host.contains("..")
        && !host.ends_with(".local")
        && !host.ends_with(".localhost")
        && url.username().is_empty()
        && url.password().is_none())
    .then_some(url)
}

fn is_youtube_redirect(url: &reqwest::Url) -> bool {
    let Some(host) = url.domain() else {
        return false;
    };
    let host = host.trim_end_matches('.');
    url.path() == "/redirect"
        && (host.eq_ignore_ascii_case("youtube.com")
            || host.eq_ignore_ascii_case("www.youtube.com")
            || host.eq_ignore_ascii_case("m.youtube.com"))
}

/// Parses an outside web URL, unwrapping a single YouTube `/redirect` wrapper
/// (`q=<encoded target>`) without allowing nested redirects.
pub(crate) fn unwrap_web(raw: &str) -> Option<reqwest::Url> {
    let url = web(raw)?;
    if !is_youtube_redirect(&url) {
        return Some(url);
    }
    let mut qs = url
        .query_pairs()
        .filter_map(|(k, v)| (k == "q").then_some(v));
    let target = qs.next()?;
    if qs.next().is_some() {
        return None;
    }
    let unwrapped = web(&target)?;
    (!is_youtube_redirect(&unwrapped)).then_some(unwrapped)
}

impl Comment {
    pub fn bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.state_key.len()
            + self.forms.bytes()
            + self.text.len()
            + self.id.len()
            + self.author.len()
            + self.when.len()
            + self.likes.len()
            + self.liked.len()
            + self.replies.len()
            + [&self.parent, &self.channel, &self.avatar]
                .into_iter()
                .flatten()
                .map(String::len)
                .sum::<usize>()
            + self.more.as_ref().map_or(0, |c| c.0.len())
            + self
                .links
                .iter()
                .map(|l| {
                    std::mem::size_of::<Link>()
                        + match &l.to {
                            Destination::Web(u) => u.as_str().len(),
                            _ => 0,
                        }
                })
                .sum::<usize>()
    }
}

// The application can choose an intent, never a service route or a token.
#[derive(Clone, PartialEq, Eq)]
pub struct Actor {
    pub id: String,
    pub name: String,
    pub handle: String,
    pub photo: Option<String>,
    pub(crate) session: u64,
    pub(crate) identity: crate::Identity,
}

#[derive(Clone, Default)]
pub struct Forms {
    pub(crate) origin: Option<std::sync::Arc<Origin>>,
    pub(crate) post: Option<String>,
    pub(crate) reply: Option<String>,
    pub(crate) edit: Option<(String, String)>,
    pub(crate) edit_reply: bool,
    pub(crate) delete: Option<String>,
    pub(crate) votes: [Option<String>; 4],
    pub(crate) own: bool,
    pub(crate) mention: String,
}

#[derive(Clone, PartialEq, Eq)]
pub struct AuthorScope(u64, crate::Identity, String);

/// A verified channel can be selected automatically or by its account index.
/// Only drafts follow it across selections. Forms and writes require the full scope.
#[derive(Clone, PartialEq, Eq)]
pub struct DraftOwner(u64, String);

impl Actor {
    pub fn scope(&self) -> AuthorScope {
        AuthorScope(self.session, self.identity.clone(), self.id.clone())
    }

    pub fn draft_owner(&self) -> DraftOwner {
        DraftOwner(self.session, self.id.clone())
    }
}

impl Forms {
    pub fn location(&self) -> Option<(Cursor, Option<String>)> {
        let origin = self.origin.as_ref()?;
        Some((origin.cursor.clone(), origin.parent.clone()))
    }
    pub fn edit_text(&self) -> Option<&str> {
        self.edit.as_ref().map(|(_, text)| text.as_str())
    }
    pub fn mention(&self) -> &str {
        &self.mention
    }
    pub fn bytes(&self) -> usize {
        self.mention.len()
            + self.origin.as_ref().map_or(0, |o| {
                o.cursor.0.len() + o.video.len() + o.parent.as_ref().map_or(0, String::len)
            })
            + self.edit.as_ref().map_or(0, |(a, b)| a.len() + b.len())
            + [&self.post, &self.reply, &self.delete]
                .into_iter()
                .chain(&self.votes)
                .flatten()
                .map(String::len)
                .sum::<usize>()
    }

    pub fn allows(&self, action: Action) -> bool {
        self.token(action).is_some()
    }
    pub(crate) fn token(&self, action: Action) -> Option<&str> {
        match action {
            Action::Post => self.post.as_deref(),
            Action::Reply => self.reply.as_deref(),
            Action::Edit => self.edit.as_ref().map(|(param, _)| param.as_str()),
            Action::Delete => self.delete.as_deref(),
            Action::Like => self.votes[0].as_deref(),
            Action::Dislike => self.votes[1].as_deref(),
            Action::Unlike => self.votes[2].as_deref(),
            Action::Undislike => self.votes[3].as_deref(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Post,
    Reply,
    Edit,
    Delete,
    Like,
    Dislike,
    Unlike,
    Undislike,
}
impl Action {
    pub fn vote(self) -> Option<Vote> {
        match self {
            Self::Like => Some(Vote::Like),
            Self::Dislike => Some(Vote::Dislike),
            Self::Unlike | Self::Undislike => Some(Vote::None),
            _ => None,
        }
    }
    pub fn editor(self) -> bool {
        matches!(self, Self::Post | Self::Reply | Self::Edit)
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    Sent,
    Held,
    Refused,
    Expired,
    Wait(u64),
    Unknown,
    Cancelled,
}

pub(crate) struct Origin {
    pub video: String,
    pub cursor: Cursor,
    pub parent: Option<String>,
}

pub struct Submission {
    pub(crate) origin: Option<std::sync::Arc<Origin>>,
    pub(crate) baseline: Option<String>,
    pub(crate) edit_reply: bool,
    pub(crate) parent: Option<String>,
    pub(crate) actor: Actor,
    pub(crate) action: Action,
    pub(crate) id: Option<String>,
    pub(crate) token: String,
    pub(crate) text: String,
    pub(crate) state_key: String,
}

pub fn valid_text(text: &str) -> bool {
    text.len()<=40000 && text.encode_utf16().count()<=10000 &&
    text.chars().any(|c|c.is_alphanumeric() || (!c.is_whitespace() && !c.is_control() && !matches!(c,
        '\u{ad}'|'\u{34f}'|'\u{61c}'|'\u{115f}'..='\u{1160}'|'\u{17b4}'..='\u{17b5}'|'\u{180b}'..='\u{180f}'|'\u{200b}'..='\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{2800}'|'\u{3164}'|'\u{fe00}'..='\u{fe0f}'|'\u{feff}'|'\u{ffa0}'|'\u{e0000}'..='\u{e0fff}')))
}

impl Page {
    pub fn submission(&self, action: Action, id: Option<&str>, text: &str) -> Option<Submission> {
        let actor = self.actor.as_ref()?;
        if action.editor() && (self.paused || !valid_text(text)) {
            return None;
        }
        let (forms, state_key, parent) = match (action, id) {
            (Action::Post, None) => (&self.forms, String::new(), None),
            (Action::Post, Some(_)) | (_, None) => return None,
            (_, Some(id)) => {
                let row = self.rows.iter().find(|r| r.id == id)?;
                if !row.allows(actor, action) {
                    return None;
                }
                (&row.forms, row.state_key.clone(), row.parent.clone())
            }
        };
        Some(Submission {
            origin: forms.origin.clone(),
            baseline: forms.edit_text().map(str::to_owned),
            edit_reply: action == Action::Edit && forms.edit_reply,
            parent,
            actor: actor.clone(),
            action,
            id: id.map(str::to_owned),
            token: forms.token(action)?.into(),
            text: text.into(),
            state_key,
        })
    }
}

impl Comment {
    pub fn allows(&self, actor: &Actor, action: Action) -> bool {
        self.forms.allows(action)
            && match action {
                Action::Edit | Action::Delete => {
                    self.forms.own
                        && self.channel.as_ref() == Some(&actor.id)
                        && (action != Action::Edit
                            || !self.forms.edit_reply
                            || self.parent.is_some())
                }
                Action::Unlike => self.vote == Vote::Like,
                Action::Undislike => self.vote == Vote::Dislike,
                Action::Like => self.vote != Vote::Like,
                Action::Dislike => self.vote != Vote::Dislike,
                Action::Reply => true,
                Action::Post => false,
            }
    }
}

impl Page {
    /// The offline probe has neither a real channel nor real capabilities.
    pub fn fixture_actions(&mut self) {
        self.fixture_actions_as(Default::default());
    }

    pub fn fixture_actions_as(&mut self, identity: crate::Identity) {
        let actor = Actor {
            id: "UCabcdefghijklmnopqrstuv".into(),
            handle: "@mira".into(),
            name: "Mira".into(),
            photo: None,
            session: 0,
            identity,
        };
        self.has_header = true;
        self.forms.post = Some("fixture".into());
        for row in &mut self.rows {
            row.forms.votes = std::array::from_fn(|_| Some("fixture".into()));
            row.forms.reply = Some("fixture".into());
            if row.author == "@mira" {
                row.forms.own = true;
                row.channel = Some(actor.id.clone());
                row.forms.edit = Some(("fixture".into(), row.text.clone()));
                row.forms.delete = Some("fixture".into());
            }
        }
        self.actor = Some(actor);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn web_rejects_trailing_dot_local_hosts_and_bidi_controls() {
        for bad in [
            "https://localhost./",
            "https://printer.local./status",
            "https://foo.localhost./bar",
            "https://example.com/\u{202e}fdp.exe",
            "https://example.com/\u{2066}path",
            "javascript:alert(1)",
            "file:///etc/hosts",
            "https://127.0.0.1/admin",
        ] {
            assert!(web(bad).is_none(), "should reject {bad:?}");
        }
        assert!(web("https://example.com/path?a=1").is_some());
    }

    #[test]
    fn web_allows_at_sign_in_path_but_rejects_userinfo() {
        for good in [
            "https://www.youtube.com/@channel",
            "https://www.tiktok.com/@creator/video/1",
            "https://example.org/contact?ref=a@b",
        ] {
            assert!(web(good).is_some(), "should accept {good:?}");
        }
        assert_eq!(
            unwrap_web(
                "https://www.youtube.com/redirect?q=https%3A%2F%2Fwww.tiktok.com%2F%40creator"
            )
            .map(String::from)
            .as_deref(),
            Some("https://www.tiktok.com/@creator")
        );
        for bad in [
            "https://user@example.org/",
            "https://@example.org/",
            "https://trusted.example@evil.example/path",
            "https://user:pass@example.org/@handle",
        ] {
            assert!(web(bad).is_none(), "should reject {bad:?}");
        }
    }

    proptest! {
        #[test]
        fn web_only_accepts_public_http_domains_without_controls(
            raw in prop_oneof![
                any::<String>(),
                any::<String>().prop_map(|s| format!("https://{s}")),
            ]
        ) {
            if let Some(url) = web(&raw) {
                prop_assert!(matches!(url.scheme(), "http" | "https"));
                prop_assert!(url.username().is_empty() && url.password().is_none());
                let host = url.domain().unwrap().trim_end_matches('.');
                prop_assert!(
                    host.contains('.')
                        && !host.ends_with(".local")
                        && !host.ends_with(".localhost")
                );
                prop_assert!(!raw.chars().any(|c| c.is_control() || is_bidi(c)));
            }
        }
    }
}
