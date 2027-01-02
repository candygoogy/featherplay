use super::*;
use crate::{Sidecars, SignedError, YtDlpResolver};
use featherplay_core::model::TrackId;

async fn lookup(
    quality: Quality,
    answer: Result<&'static str, SignedError>,
) -> (Result<ResolvedStream, crate::ResolveError>, usize, usize) {
    let (base, log) = test_server::serve(|_, _, _| (200, VISIONOS_REFUSAL.to_string()));
    let (native, dir) = seeded_with_visionos("account", &base);
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = calls.clone();
    let r = YtDlpResolver::with_native(
        Sidecars {
            dir: dir.join("sidecars"),
        },
        Some(native),
    )
    .with_signed_player(Box::new(move |_, _, _| {
        count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let reply = answer.clone().map(str::to_string);
        Box::pin(async move { Some(reply) })
    }));
    r.set_quality(quality);
    let urgent = tokio::sync::Notify::new();
    let ahead = (quality == Quality::Premium).then_some((&urgent, crate::Ahead::Later));
    let result = r
        .resolve_for_play(&TrackId(VIDEO.into()), Some(1), ahead)
        .await;
    let requests = log.lock().unwrap().len();
    (
        result,
        calls.load(std::sync::atomic::Ordering::Relaxed),
        requests,
    )
}

#[tokio::test]
async fn a_player_error_body_can_rate_limit_the_last_try() {
    let (result, signed, ordinary) = lookup(Quality::High, Ok(r#"{"error":{"code":429}}"#)).await;
    assert_eq!((signed, ordinary), (1, 2));
    let error = result.unwrap_err();
    assert!(error.is_rate_limit(), "{error:?}");
}

#[tokio::test]
async fn skipping_a_song_while_the_account_is_asked_gives_its_turn_back() {
    let (base, _) = test_server::serve(|_, _, _| (200, VISIONOS_REFUSAL.to_string()));
    let (native, dir) = seeded_with_visionos("skipped", &base);
    let waits = Arc::new(tokio::sync::Notify::new());
    let asked = waits.clone();
    let first = std::sync::atomic::AtomicBool::new(true);
    let r = YtDlpResolver::with_native(
        Sidecars {
            dir: dir.join("sidecars"),
        },
        Some(native),
    )
    .with_signed_player(Box::new(move |_, _, _| {
        let hangs = first.swap(false, std::sync::atomic::Ordering::Relaxed);
        let asked = asked.clone();
        Box::pin(async move {
            if hangs {
                asked.notify_one();
                std::future::pending::<()>().await;
            }
            Some(Ok(PLAYER.replace("WEB_EMBEDDED_PLAYER", "WEB_REMIX")))
        })
    }));
    let id = TrackId(VIDEO.into());
    tokio::select! {
        answer = r.resolve_for_play(&id, Some(1), None) => panic!("{answer:?}"),
        () = waits.notified() => {}
    }
    let again = r.resolve_for_play(&id, Some(1), None).await;
    assert_eq!(again.unwrap().via, Via::NativeSigned);
}

#[tokio::test]
async fn a_premium_rate_limit_stops_before_high() {
    for answer in [
        Err(SignedError::Network("HTTP 429".into())),
        Err(SignedError::RateLimited),
        Ok(r#"{"error":{"code":429}}"#),
    ] {
        let (result, signed, ordinary) = lookup(Quality::Premium, answer).await;
        assert_eq!((signed, ordinary), (1, 0));
        assert!(result.unwrap_err().is_rate_limit());
    }
}

#[tokio::test]
async fn when_the_account_also_refused_a_premium_hint_the_answer_is_final() {
    let (result, signed, ordinary) = lookup(Quality::Premium, Ok(VISIONOS_REFUSAL)).await;
    assert_eq!((signed, ordinary), (1, 2));
    assert!(
        matches!(result, Err(crate::ResolveError::Unavailable(_))),
        "{result:?}"
    );
    for transient in [
        Err(SignedError::Refused),
        Err(SignedError::Network("offline".into())),
        Ok(BOT),
    ] {
        let (result, signed, ordinary) = lookup(Quality::Premium, transient).await;
        assert_eq!((signed, ordinary), (1, 2));
        assert_eq!(result.unwrap_err(), crate::ResolveError::Deferred);
    }
}

#[tokio::test]
async fn a_sign_in_check_on_the_last_request_is_not_a_song_refusal() {
    use crate::ResolveError;
    for (answer, age) in [
        (Ok(BOT), false),
        (Ok(AGE_GATED_PLAYER), true),
        (Err(SignedError::SignInRequired), false),
    ] {
        let expired = answer.is_err();
        let (result, signed, ordinary) = lookup(Quality::High, answer).await;
        assert_eq!((signed, ordinary), (1, 2));
        let error = result.unwrap_err();
        if age {
            assert!(
                matches!(
                    error,
                    ResolveError::AgeRestricted {
                        signed_in: true,
                        ..
                    }
                ),
                "{error:?}"
            );
        } else {
            assert!(
                matches!(error, ResolveError::BotCheck { signed_in, .. } if signed_in != expired),
                "{error:?}"
            );
        }
    }
}

#[tokio::test]
async fn premium_plays_the_accounts_opus_without_asking_another_client() {
    let (result, signed, ordinary) = lookup(Quality::Premium, Ok(PLAYER)).await;
    assert_eq!(result.unwrap().itag, 251);
    assert_eq!((signed, ordinary), (1, 0));
}

#[tokio::test]
async fn a_refused_signed_opus_file_falls_back_to_the_ordinary_clients_once() {
    let master = "https://manifest.googlevideo.com/api/manifest/hls_playlist/expire/2012345678";
    for fallback in [true, false] {
        let ios = if fallback {
            producer_player(master)
        } else {
            VISIONOS_REFUSAL.into()
        };
        let (base, asked) = client_server(VISIONOS_REFUSAL.into(), ios, tv_player());
        let (native, dir) = seeded_asking(
            "signed-opus",
            &base,
            &[&clients::VISIONOS, &clients::IOS_PRODUCER],
        );
        let seen = asked.clone();
        let r = YtDlpResolver::with_native(
            Sidecars {
                dir: dir.join("sidecars"),
            },
            Some(native),
        )
        .with_signed_player(Box::new(move |_, _, _| {
            seen.lock().unwrap().push("WEB_REMIX".into());
            Box::pin(async { Some(Ok(PLAYER.replace("WEB_EMBEDDED_PLAYER", "WEB_REMIX"))) })
        }));
        r.set_quality(Quality::Premium);
        let id = TrackId(VIDEO.into());
        let first = r.resolve_for_play(&id, Some(1), None).await.unwrap();
        assert_eq!((first.via, first.itag), (Via::NativeSigned, 251));
        assert_eq!(*asked.lock().unwrap(), ["WEB_REMIX"]);
        let epoch = r.health_epoch();
        r.refused(&id, &first.url, 1 << 20);
        assert_eq!(r.health_epoch(), epoch);
        let next = r.resolve_for_play(&id, Some(1), None).await;
        if fallback {
            assert_eq!(next.unwrap().itag, 140);
        } else {
            assert!(
                matches!(next, Err(crate::ResolveError::Unavailable(_))),
                "{next:?}"
            );
        }
        assert_eq!(
            *asked.lock().unwrap(),
            ["WEB_REMIX", "VISIONOS", "IOS_PRODUCER"]
        );
    }
}

#[tokio::test]
async fn premium_falls_back_through_both_formats_then_high() {
    use crate::StreamResolver;

    let premium = PLAYER.replace("251", "774").replace("140", "141");
    let reply = Arc::new(Mutex::new(premium.clone()));
    let body = reply.clone();
    let (base, log) = test_server::serve(move |method, path, _| match (method, path) {
        ("GET", "/signed") => (200, body.lock().unwrap().clone()),
        ("POST", _) => (200, VISIONOS_PLAYER.to_string()),
        _ => (404, String::new()),
    });
    let (native, dir) = seeded_with_visionos("premium", &base);
    let signed = format!("{base}/signed");
    let r = YtDlpResolver::with_native(
        Sidecars {
            dir: dir.join("sidecars"),
        },
        Some(native),
    )
    .with_signed_player(Box::new(move |_, _, _| {
        let url = signed.clone();
        Box::pin(async move { Some(Ok(reqwest::get(url).await.unwrap().text().await.unwrap())) })
    }));
    let id = TrackId(VIDEO.into());
    r.set_quality(Quality::Premium);
    for itag in [774, 141] {
        let s = r.resolve(&id).await.unwrap();
        assert_eq!(s.itag, itag);
        assert_eq!(s.via, Via::NativeSigned);
        assert!(s.hls.is_none());
        assert_eq!(crate::premium_format(&s.url), Some(itag));
        r.refused(&id, &s.url, 1_048_576);
    }
    let high = r.resolve(&id).await.unwrap();
    assert_eq!((high.itag, high.via), (251, Via::NativeVisionOs));
    assert_eq!(
        *log.lock().unwrap(),
        [
            "GET /signed",
            "GET /signed",
            "POST /youtubei/v1/player?prettyPrint=false"
        ]
    );

    for (answer, expected) in [
        (premium.replace("774", "251"), 141),
        (PLAYER.to_owned(), 251),
        (AGE_GATED_PLAYER.to_owned(), 251),
    ] {
        r.set_quality(Quality::High);
        r.set_quality(Quality::Premium);
        *reply.lock().unwrap() = answer;
        let s = r
            .resolve_for_play(
                &id,
                None,
                Some((&tokio::sync::Notify::new(), crate::Ahead::Later)),
            )
            .await
            .unwrap();
        assert_eq!(s.itag, expected);
    }
    log.lock().unwrap().clear();
    r.set_quality(Quality::High);
    assert_eq!(r.resolve(&id).await.unwrap().itag, 251);
    assert_eq!(
        *log.lock().unwrap(),
        ["POST /youtubei/v1/player?prettyPrint=false"]
    );
}
