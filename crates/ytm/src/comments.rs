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

pub fn web(raw: &str) -> Option<reqwest::Url> {
    if raw.len() > 2048
        || raw.contains(['\\', '@'])
        || raw.chars().any(|c| c.is_control() || c.is_whitespace())
        || !raw.starts_with("https://") && !raw.starts_with("http://")
    {
        return None;
    }
    let url = reqwest::Url::parse(raw).ok()?;
    let host = url.domain()?;
    (host.contains('.')
        && !host.ends_with(".local")
        && !host.ends_with(".localhost")
        && url.username().is_empty()
        && url.password().is_none())
    .then_some(url)
}

impl Comment {
    pub fn bytes(&self) -> usize {
        std::mem::size_of::<Self>()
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
