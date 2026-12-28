//! Coordinator-only, one deliberate operation per invocation. Never log the
//! account, recording, response, post, cursor, or form.
use featherplay_ytm::{
    YtMusic,
    comments::{Action, Outcome, Vote, video_id},
};
use std::{
    env,
    io::{self, Write},
};

#[tokio::main]
async fn main() {
    match run().await {
        Ok(()) => {}
        Err(reason) => {
            let _ = writeln!(io::stderr().lock(), "{reason}");
            std::process::exit(1)
        }
    }
}

async fn run() -> Result<(), &'static str> {
    let step = env::args().nth(1).ok_or("missing step")?;
    let video = env::var("FEATHERPLAY_COMMENT_VIDEO").map_err(|_| "missing video")?;
    if !video_id(&video) {
        return Err("invalid video");
    }
    let path = env::var_os("FEATHERPLAY_COOKIES_FILE").ok_or("missing test session")?;
    let cookies = std::fs::read_to_string(path).map_err(|_| "cannot read session")?;
    let api = YtMusic::from_cookie_header(cookies.trim())
        .await
        .map_err(|_| "sign-in failed")?;
    let api = match env::var("FEATHERPLAY_IDENTITY") {
        Ok(key) => {
            let identity = featherplay_ytm::Identity::from_key(&key).ok_or("invalid identity")?;
            api.as_identity(&identity)
                .map_err(|_| "identity unavailable")?
        }
        Err(env::VarError::NotPresent) => api,
        Err(env::VarError::NotUnicode(_)) => return Err("invalid identity"),
    };
    if step == "identity" {
        let expected =
            env::var("FEATHERPLAY_COMMENT_CHANNEL").map_err(|_| "missing test channel")?;
        let (music, web, verified) = api
            .comment_evidence(&expected)
            .await
            .map_err(|_| "menu unavailable")?;
        writeln!(
            io::stdout().lock(),
            "music_match={music} web_match={web} verified={verified}"
        )
        .map_err(|_| "output lost, check the thread before continuing")?;
        return if verified {
            Ok(())
        } else {
            Err("channel not verified")
        };
    }
    let mut page = api
        .comments(&video, None, None)
        .await
        .map_err(|_| "discussion refused or unverified")?;
    if step == "check" && page.actor.is_none() {
        writeln!(
            io::stdout().lock(),
            "verified=false no_channel={} rows={}",
            page.no_channel,
            page.rows.len()
        )
        .map_err(|_| "output lost, check the thread before continuing")?;
    }
    let actor = page.actor.as_ref().ok_or("unverified channel")?.clone();
    if env::var("FEATHERPLAY_COMMENT_CHANNEL").ok().as_ref() != Some(&actor.id) {
        return Err("wrong test channel");
    }
    if step == "check" {
        writeln!(
            io::stdout().lock(),
            "verified=true post={} rows={} newest={}",
            page.forms.allows(Action::Post),
            page.rows.len(),
            page.sorts[1].is_some()
        )
        .map_err(|_| "output lost, check the thread before continuing")?;
        return Ok(());
    }
    let marker =
        env::var("FEATHERPLAY_COMMENT_MARKER").map_err(|_| "missing unique public marker")?;
    if !(12..=48).contains(&marker.len()) || !marker.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err("bad marker");
    }
    let original = format!("Playback test {marker}");
    let changed = format!("{original} (edited)");
    let reply = format!("Reply test {marker}");
    if let Some(newest) = &page.sorts[1] {
        let p = api
            .comments(&video, Some(newest), None)
            .await
            .map_err(|_| "newest failed")?;
        if p.actor.as_ref() != Some(&actor) {
            return Err("channel changed");
        }
        page = p;
    }
    let mut parents = page.rows.iter().filter(|r| {
        r.channel.as_ref() == Some(&actor.id) && (r.text == original || r.text == changed)
    });
    let parent = parents.next();
    if parents.next().is_some() {
        return Err("ambiguous test parent");
    }
    if step == "read" {
        writeln!(
            io::stdout().lock(),
            "found={} edited={} vote={:?} reply={} edit={} delete={}",
            parent.is_some(),
            parent.is_some_and(|r| r.text == changed),
            parent.map(|r| r.vote),
            parent.is_some_and(|r| r.allows(&actor, Action::Reply)),
            parent.is_some_and(|r| r.allows(&actor, Action::Edit)),
            parent.is_some_and(|r| r.allows(&actor, Action::Delete))
        )
        .map_err(|_| "output lost, check the thread before continuing")?;
        return Ok(());
    }
    let ready = if step == "post" && parent.is_none() {
        page.submission(Action::Post, None, &original)
    } else {
        let r = parent.ok_or("test parent absent")?;
        let (action, text) = match step.as_str() {
            "edit" if r.text == original => (Action::Edit, changed.as_str()),
            "like" if r.vote == Vote::None => (Action::Like, ""),
            "unlike" if r.vote == Vote::Like => (Action::Unlike, ""),
            "dislike" if r.vote == Vote::None => (Action::Dislike, ""),
            "undislike" if r.vote == Vote::Dislike => (Action::Undislike, ""),
            "reply" if r.more.is_none() => (Action::Reply, reply.as_str()),
            "delete-parent" if r.more.is_none() && r.vote == Vote::None => (Action::Delete, ""),
            "delete-reply" | "read-reply" => {
                let cursor = r.more.as_ref().ok_or("no reply cursor")?;
                let branch = api
                    .comments(&video, Some(cursor), Some(&r.id))
                    .await
                    .map_err(|_| "reply read failed")?;
                if branch.actor.as_ref() != Some(&actor) {
                    return Err("channel changed");
                }
                let mut matches = branch.rows.iter().filter(|c| {
                    c.channel.as_ref() == Some(&actor.id)
                        && c.text == reply
                        && c.parent.as_ref() == Some(&r.id)
                });
                let child = matches.next().ok_or("reply absent")?;
                if matches.next().is_some() {
                    return Err("ambiguous reply");
                }
                if step == "read-reply" {
                    writeln!(io::stdout().lock(), "reply found")
                        .map_err(|_| "output lost, check the thread before continuing")?;
                    return Ok(());
                }
                let send = branch
                    .submission(Action::Delete, Some(&child.id), "")
                    .ok_or("no reply delete form")?;
                return result(api.send_comment(send, || true).await);
            }
            _ => return Err("step unavailable for current state"),
        };
        page.submission(action, Some(&r.id), text)
    }
    .ok_or("no verified action")?;
    result(api.send_comment(ready, || true).await)
}

fn result(outcome: Outcome) -> Result<(), &'static str> {
    writeln!(io::stdout().lock(), "{outcome:?}")
        .map_err(|_| "output lost, check the thread before continuing")?;
    if outcome == Outcome::Sent {
        Ok(())
    } else {
        Err("stop and inspect the site before taking another step")
    }
}
