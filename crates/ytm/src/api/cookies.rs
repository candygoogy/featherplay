//! The session's cookie header, shared by every identity, and the renewals our own
//! music.youtube.com page requests bring (`page::sign_in`: connect, refresh and the reload
//! before a retry). ytmapi-rs drops the API replies' headers, so only those page loads renew
//! it. The browser header has no domain metadata, so a renewal from any other host is never
//! taken and the header is never sent anywhere but the music site.

use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use featherplay_core::session::MUSIC_HOST;
use featherplay_core::sync::LockExt;
use reqwest::Url;

use super::{Session, YtMusic};

type Save = Box<dyn Fn(String, String) + Send + Sync>;

/// The cookies a renewal may replace. A consent page must never add others.
const SESSION: [&str; 15] = [
    "SID",
    "HSID",
    "SSID",
    "APISID",
    "SAPISID",
    "SIDCC",
    "LOGIN_INFO",
    "__Secure-1PSID",
    "__Secure-3PSID",
    "__Secure-1PAPISID",
    "__Secure-3PAPISID",
    "__Secure-1PSIDCC",
    "__Secure-3PSIDCC",
    "__Secure-1PSIDTS",
    "__Secure-3PSIDTS",
];

pub(super) struct Cookies(Mutex<Jar>);

struct Jar {
    header: Arc<str>,
    save: Option<Save>,
}

impl Cookies {
    pub(super) fn new(header: &str) -> Arc<Self> {
        Arc::new(Self(Mutex::new(Jar {
            header: header.into(),
            save: None,
        })))
    }

    pub(super) fn header(&self) -> Arc<str> {
        self.0.lock_or_recover().header.clone()
    }

    /// Applies the `Set-Cookie` values of a reply from `url`, if it's the music site. A
    /// changed header goes to the save callback, in reply order.
    pub(super) fn renew<'a>(&self, url: &Url, lines: impl IntoIterator<Item = &'a str>) {
        let trusted =
            url.scheme() == "https" && url.host_str() == Some(MUSIC_HOST) && url.port().is_none();
        #[cfg(test)]
        let trusted = trusted || url.host_str() == Some("127.0.0.1");
        if !trusted {
            return;
        }
        let mut jar = self.0.lock_or_recover();
        if let Some(next) = merge(&jar.header, lines) {
            if let Some(save) = &jar.save {
                save(jar.header.to_string(), next.clone());
            }
            jar.header = next.into();
        }
    }
}

impl YtMusic {
    /// The current credential for the initial save after a successful sign-in.
    pub fn cookie_header(&self) -> Option<String> {
        match &self.session {
            Session::Account { cookies, .. } => Some(cookies.header().to_string()),
            Session::Guest(_) => None,
        }
    }

    /// Enqueue saves in reply order, including a change during connect. The callback
    /// gets the previous and replacement headers and must not block or call back into us.
    pub fn on_cookie_change(
        &self,
        stored: &str,
        save: impl Fn(String, String) + Send + Sync + 'static,
    ) {
        if let Session::Account { cookies, .. } = &self.session {
            let mut jar = cookies.0.lock_or_recover();
            if stored != &*jar.header {
                save(stored.to_owned(), jar.header.to_string());
            }
            jar.save = Some(Box::new(save));
        }
    }
}

/// `header` with each renewal in `lines` put in place of its cookie (or added), or None
/// when nothing changes.
fn merge<'l>(header: &str, lines: impl IntoIterator<Item = &'l str>) -> Option<String> {
    let mut parts: Vec<&str> = header
        .split(';')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    let before = parts.clone();
    for (name, pair) in lines.into_iter().filter_map(renewal) {
        let named = |part: &&str| part.split_once('=').is_some_and(|(key, _)| key == name);
        let at = parts.iter().position(named).unwrap_or(parts.len());
        parts.retain(|part| !named(part));
        parts.insert(at, pair);
    }
    (parts != before).then(|| parts.join("; "))
}

/// A `Set-Cookie` value's name and `name=value`, if it renews a session cookie. The
/// attributes are ignored, but for one that deletes it: a deletion on a transient refusal
/// would destroy the credential the retry needs.
fn renewal(line: &str) -> Option<(&str, &str)> {
    let mut fields = line.split(';');
    let pair = fields.next()?.trim();
    let (name, value) = pair.split_once('=')?;
    if !SESSION.contains(&name)
        || value.is_empty()
        || value.contains([',', ' ', '\t', '"'])
        || fields.any(deletes)
    {
        return None;
    }
    Some((name, pair))
}

/// `Max-Age` of 0 or less, or an `Expires` in an earlier year (deletions say 1970 or 1990).
fn deletes(attribute: &str) -> bool {
    let Some((key, value)) = attribute.split_once('=') else {
        return false;
    };
    let key = key.trim();
    if key.eq_ignore_ascii_case("max-age") {
        return value.trim().parse::<i64>().is_ok_and(|age| age <= 0);
    }
    key.eq_ignore_ascii_case("expires")
        && value
            .split([' ', '-', ','])
            .filter(|t| t.len() == 4)
            .find_map(|t| t.parse::<u64>().ok())
            .is_some_and(|year| year < this_year())
}

fn this_year() -> u64 {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    1970 + secs / 31_556_952
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const URL: &str = "https://music.youtube.com/";

    #[test]
    fn a_renewal_replaces_its_cookie_in_place_and_drops_the_attributes() {
        let jar = Cookies::new("SAPISID=a; SIDCC=old; PREF=x; SIDCC=older");
        let url = Url::parse(URL).unwrap();
        jar.renew(
            &url,
            [
                "SIDCC=new; Domain=.youtube.com; Path=/; Secure; HttpOnly",
                "__Secure-3PSIDTS=ts==; Expires=Fri, 01-Jan-2100 00:00:00 GMT",
            ],
        );
        assert_eq!(
            &*jar.header(),
            "SAPISID=a; SIDCC=new; PREF=x; __Secure-3PSIDTS=ts=="
        );
    }

    #[test]
    fn deletions_others_and_other_hosts_leave_the_header_alone() {
        let header = "SAPISID=old;SIDCC=x";
        let jar = Cookies::new(header);
        let url = Url::parse(URL).unwrap();
        jar.renew(
            &url,
            [
                "SAPISID=; Path=/",
                "SAPISID=gone; Max-Age=0",
                "SIDCC=EXPIRED; Domain=.youtube.com; Expires=Mon, 01-Jan-1990 00:00:00 GMT",
                "OTHER=value; Path=/",
                "__Host-SAPISID=value",
                "SIDCC=x",
                "SAPISID=a b",
                "garbage",
            ],
        );
        for other in ["https://accounts.google.com/", "http://music.youtube.com/"] {
            jar.renew(&Url::parse(other).unwrap(), ["SAPISID=wrong"]);
        }
        assert_eq!(&*jar.header(), header);
    }

    fn header() -> impl Strategy<Value = String> {
        let names = prop::sample::subsequence(
            vec![
                "SAPISID",
                "SIDCC",
                "__Secure-3PSIDTS",
                "PREF",
                "VISITOR_INFO1_LIVE",
            ],
            0..=5,
        );
        (names, prop::collection::vec("[A-Za-z0-9_=-]{1,20}", 5)).prop_map(|(names, values)| {
            names
                .iter()
                .zip(values)
                .map(|(n, v)| format!("{n}={v}"))
                .collect::<Vec<_>>()
                .join("; ")
        })
    }

    fn line() -> impl Strategy<Value = String> {
        let name = prop_oneof![
            prop::sample::select(SESSION.to_vec()).prop_map(str::to_owned),
            "[A-Za-z_-]{1,12}",
        ];
        let attribute = prop_oneof![
            Just("Path=/".to_owned()),
            Just("Domain=.youtube.com".to_owned()),
            Just("Secure".to_owned()),
            "Max-Age=-?[0-9]{1,6}",
            "Expires=[A-Za-z]{3}, [0-9]{2}-[A-Za-z]{3}-[0-9]{4} 00:00:00 GMT",
        ];
        prop_oneof![
            (name, "[ -~]{0,20}", prop::collection::vec(attribute, 0..3)).prop_map(
                |(name, value, attributes)| {
                    std::iter::once(format!("{name}={value}"))
                        .chain(attributes)
                        .collect::<Vec<_>>()
                        .join("; ")
                }
            ),
            "\\PC{0,60}",
        ]
    }

    fn names(header: &str) -> Vec<&str> {
        header
            .split("; ")
            .filter_map(|p| p.split_once('=').map(|(n, _)| n))
            .collect()
    }

    proptest! {
        #[test]
        fn merging_keeps_names_unique_and_never_adds_attributes(
            header in header(),
            lines in prop::collection::vec(line(), 0..6),
        ) {
            let Some(merged) = merge(&header, lines.iter().map(String::as_str)) else {
                return Ok(());
            };
            let mut seen = names(&merged);
            let count = seen.len();
            seen.sort_unstable();
            seen.dedup();
            prop_assert_eq!(seen.len(), count, "{}", merged);
            for part in merged.split("; ") {
                prop_assert!(
                    header.split("; ").any(|p| p == part)
                        || lines.iter().any(|l| l.split(';').next().map(str::trim) == Some(part)),
                    "{} came from nowhere", part
                );
                let name = part.split_once('=').map_or(part, |(n, _)| n);
                prop_assert!(
                    names(&header).contains(&name) || SESSION.contains(&name),
                    "{} isn't a session cookie", name
                );
            }
            prop_assert_eq!(merge(&merged, lines.iter().map(String::as_str)), None);
        }

        #[test]
        fn lines_that_renew_nothing_leave_the_header_unchanged(
            header in header(),
            lines in prop::collection::vec(
                prop_oneof!["\\PC{0,60}", "[a-z]{1,10}=[A-Za-z0-9]{1,10}(; Path=/)?"],
                0..6,
            ),
        ) {
            prop_assume!(lines.iter().all(|l| renewal(l).is_none()));
            prop_assert_eq!(merge(&header, lines.iter().map(String::as_str)), None);
        }
    }
}
