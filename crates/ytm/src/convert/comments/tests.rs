use super::*;
use proptest::prelude::*;
use serde_json::json;

const VIDEO: &str = "a2345678901";

#[test]
fn discovery_never_borrows_a_token_or_crosses_a_refusal() {
    let mut d = json!({"currentVideoEndpoint":{"watchEndpoint":{"videoId":VIDEO}},
    "contents":{"twoColumnWatchNextResults":{"results":{"results":{"contents":[
      {"itemSectionRenderer":{"sectionIdentifier":"other","contents":[{"continuationItemRenderer":{"continuationEndpoint":{"continuationCommand":{"token":"wrong"}}}}]}},
      {"itemSectionRenderer":{"sectionIdentifier":"comment-item-section","contents":[{"messageRenderer":{"text":{"simpleText":"Comments are turned off."}}}]}}
    ]}}}}});
    assert_eq!(discover(&d, VIDEO).err(), Some(Failure::Disabled));
    d["currentVideoEndpoint"]["watchEndpoint"]["videoId"] = json!("another");
    assert_eq!(discover(&d, VIDEO).err(), Some(Failure::Unavailable));
    assert!(
        answer(
            r#"{"responseContext":{"mainAppWebResponseContext":{"loggedOut":true}}}"#,
            true
        )
        .is_err()
    );
}

fn data() -> Value {
    let mut rows = vec![];
    let mut mutations = vec![];
    for id in ["one", "two", "three"] {
        rows.push(json!({"commentThreadRenderer":{"commentViewModel":{"commentViewModel":{"commentKey":id,"commentId":id}}}}));
        mutations.push(json!({"payload":{"commentEntityPayload":{"key":id,"properties":{"commentId":id,"content":{"content":id}},"author":{"displayName":id}}}}));
    }
    json!({"onResponseReceivedEndpoints":[{"reloadContinuationItemsCommand":{"targetId":"comments-section","continuationItems":rows}}],
        "frameworkUpdates":{"entityBatchUpdate":{"mutations":mutations}}})
}

#[test]
fn orphan_wrong_target_and_conflicting_identity_cannot_supply_a_row() {
    let mut d = data();
    d["frameworkUpdates"]["entityBatchUpdate"]["mutations"][0]["payload"]["commentEntityPayload"]
        ["properties"]["commentId"] = json!("two");
    let rows = page(&d, VIDEO, None).unwrap().rows;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].id, "two");
    assert!(page(&d, VIDEO, Some("parent")).is_err());
}

#[test]
fn sparse_counts_keep_their_author_and_cannot_replace_it() {
    let mut d = data();
    d["frameworkUpdates"]["entityBatchUpdate"]["mutations"].as_array_mut().unwrap().push(
        json!({"entityKey":"one","payload":{"commentEntityPayload":{"key":"one","toolbar":{"likeCountNotliked":"42"}}}}));
    let shown = page(&d, VIDEO, None).unwrap();
    let row = &shown.rows[0];
    assert_eq!(
        (&*row.author, &*row.text, &*row.likes),
        ("one", "one", "42")
    );
    d["frameworkUpdates"]["entityBatchUpdate"]["mutations"][3]["payload"]["commentEntityPayload"]
        ["author"] = json!({"displayName":"other"});
    assert!(page(&d, VIDEO, None).is_err());
}

#[test]
fn sorting_and_nested_paging_are_distinct() {
    let mut d = data();
    let cmd = &mut d["onResponseReceivedEndpoints"][0]["reloadContinuationItemsCommand"];
    let rows = cmd["continuationItems"].as_array_mut().unwrap();
    let reply = rows.pop().unwrap();
    rows[0]["commentThreadRenderer"]["replies"] = json!({"commentRepliesRenderer":{"contents":[reply,
        {"continuationItemRenderer":{"button":{"buttonRenderer":{"command":{"continuationCommand":{"token":"replies"}}}}}}]}});
    rows.push(json!({"continuationItemRenderer":{"continuationEndpoint":{"continuationCommand":{"token":"page"}}}}));
    rows.push(json!({"commentsHeaderRenderer":{"sortMenu":{"sortFilterSubMenuRenderer":{"subMenuItems":[{},{"selected":true,"serviceEndpoint":{"continuationCommand":{"token":"newest"}}}]}}}}));
    let p = page(&d, VIDEO, None).unwrap();
    assert!(p.newest);
    assert_eq!(p.sorts[1].as_ref().unwrap().0, "newest");
    assert_eq!(p.rows[1].parent.as_deref(), Some("one"));
    assert_eq!(p.rows[0].more.as_ref().unwrap().0, "replies");
    assert_eq!(p.more.unwrap().0, "page");
}

#[test]
fn commands_bind_to_utf16_before_display_edits() {
    let content = json!({"content":"🎵\u{202e}1:23","commandRuns":[{"startIndex":3,"length":4,"onTap":{"innertubeCommand":{"watchEndpoint":{"videoId":VIDEO,"startTimeSeconds":83}}}}]});
    let (text, links) = body::read(&content, VIDEO).unwrap();
    assert_eq!(&text[links[0].range.clone()], "1:23");
    assert!(matches!(
        links[0].to,
        crate::comments::Destination::Seek(83000)
    ));
    let (_, links) = body::read(
        &json!({"content":"0:00 1:60 3:05:08 https://x.example/1:23"}),
        VIDEO,
    )
    .unwrap();
    assert_eq!(links.len(), 3);
}

proptest! {
    #[test]
    fn mutation_order_cannot_change_attribution(order in prop::array::uniform3(0..3usize)){
        let mut d=data();
        let m=d["frameworkUpdates"]["entityBatchUpdate"]["mutations"].as_array_mut().unwrap();
        for (i,n) in order.into_iter().enumerate(){m.swap(i,n)}
        let rows=page(&d,VIDEO,None).unwrap().rows;
        prop_assert_eq!(rows.iter().map(|r|(&*r.author,&*r.text)).collect::<Vec<_>>(),vec![("one","one"),("two","two"),("three","three")]);
    }

    #[test]
    fn untrusted_text_is_plain_and_runs_stay_on_boundaries(raw in ".{0,180}",start in 0..300u64,length in any::<u64>()){
        let content=json!({"content":raw,"commandRuns":[{"startIndex":start,"length":length,"onTap":{"innertubeCommand":{"urlEndpoint":{"url":"file:///bad"}}}}]});
        let (text,links)=body::read(&content,VIDEO).unwrap();
        prop_assert_eq!(body::clean(&text,10000,false),text.clone());
        prop_assert!(text.chars().all(|c|!c.is_control() || c=='\n'));
        for l in links{
            let label=&text[l.range];
            prop_assert!(crate::comments::web(label).is_some());
        }
    }
}

#[test]
fn a_deleted_last_reply_leaves_an_empty_append_only_for_that_parent() {
    let mut answer = json!({"onResponseReceivedEndpoints":[{"appendContinuationItemsAction":{"targetId":"comment-replies-item-one"}}]});
    let empty = page(&answer, VIDEO, Some("one")).unwrap();
    assert!(empty.rows.is_empty() && empty.more.is_none());
    assert!(page(&answer, VIDEO, Some("two")).is_err());
    assert!(page(&answer, VIDEO, None).is_err());
    answer["onResponseReceivedEndpoints"][0]["appendContinuationItemsAction"]["continuationItems"] =
        json!({});
    assert!(page(&answer, VIDEO, Some("one")).is_err());
    answer["onResponseReceivedEndpoints"][0] =
        json!({"reloadContinuationItemsCommand":{"targetId":"comment-replies-item-one"}});
    assert!(page(&answer, VIDEO, Some("one")).is_err());
}

#[test]
fn appended_replies_have_a_single_view_model_wrapper() {
    let mut d = data();
    let cmd = &mut d["onResponseReceivedEndpoints"][0]["reloadContinuationItemsCommand"];
    let view = cmd["continuationItems"][1]["commentThreadRenderer"]["commentViewModel"].take();
    d["onResponseReceivedEndpoints"] = json!([{"appendContinuationItemsAction":{"targetId":"comment-replies-item-one","continuationItems":[view]}}]);
    assert!(page(&d, VIDEO, None).is_err());
    let replies = page(&d, VIDEO, Some("one")).unwrap();
    assert_eq!(replies.rows[0].parent.as_deref(), Some("one"));
}

#[test]
fn command_runs_reject_mismatched_link_targets_and_spoofed_timestamps() {
    let spoofed_url = json!({
        "content": "https://trusted.example/docs",
        "commandRuns": [{
            "startIndex": 0,
            "length": 28,
            "onTap": {"innertubeCommand": {"urlEndpoint": {"url": "https://evil.example/phish"}}}
        }]
    });
    let (_, links) = body::read(&spoofed_url, VIDEO).unwrap();
    for link in &links {
        if let crate::comments::Destination::Web(u) = &link.to {
            assert_eq!(u.domain(), Some("trusted.example"), "spoofed link {u}");
        }
    }

    let spoofed_bare = json!({
        "content": "trusted.example/docs",
        "commandRuns": [{
            "startIndex": 0,
            "length": 20,
            "onTap": {"innertubeCommand": {"urlEndpoint": {"url": "https://evil.example/phish"}}}
        }]
    });
    let (_, links) = body::read(&spoofed_bare, VIDEO).unwrap();
    assert!(links.is_empty(), "bare domain mismatch should not link");

    let spoofed_label = json!({
        "content": "Click here",
        "commandRuns": [{
            "startIndex": 0,
            "length": 10,
            "onTap": {"innertubeCommand": {"urlEndpoint": {"url": "https://evil.example/phish"}}}
        }]
    });
    let (_, links) = body::read(&spoofed_label, VIDEO).unwrap();
    assert!(
        links.is_empty(),
        "non-URL label should not open external urlEndpoint"
    );

    let spoofed_watch = json!({
        "content": "https://trusted.example/docs",
        "commandRuns": [{
            "startIndex": 0,
            "length": 28,
            "onTap": {"innertubeCommand": {"watchEndpoint": {"videoId": "b2345678901"}}}
        }]
    });
    let (_, links) = body::read(&spoofed_watch, VIDEO).unwrap();
    for link in &links {
        if let crate::comments::Destination::Web(u) = &link.to {
            assert_eq!(
                u.domain(),
                Some("trusted.example"),
                "spoofed watch link {u}"
            );
        }
    }

    let spoofed_seek = json!({
        "content": "0:10",
        "commandRuns": [{
            "startIndex": 0,
            "length": 4,
            "onTap": {"innertubeCommand": {"watchEndpoint": {"videoId": VIDEO, "startTimeSeconds": 9999}}}
        }]
    });
    let (_, links) = body::read(&spoofed_seek, VIDEO).unwrap();
    assert!(
        links.is_empty(),
        "mismatched seek timestamp should be rejected"
    );

    let matching_url = json!({
        "content": "See example.org/notes",
        "commandRuns": [{
            "startIndex": 4,
            "length": 17,
            "onTap": {"innertubeCommand": {"urlEndpoint": {"url": "https://www.example.org/notes"}}}
        }]
    });
    let (_, links) = body::read(&matching_url, VIDEO).unwrap();
    assert_eq!(links.len(), 1);
}
