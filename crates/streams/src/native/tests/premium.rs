use super::*;

#[tokio::test]
async fn premium_falls_back_through_both_formats_then_high() {
    use crate::{Sidecars, StreamResolver, YtDlpResolver};
    use featherplay_core::model::TrackId;

    let premium = PLAYER.replace("251", "774").replace("140", "141");
    let reply = Arc::new(Mutex::new(premium.clone()));
    let body = reply.clone();
    let (base, log) = test_server::serve(move |method, path, _| match (method, path) {
        ("GET", "/signed") => (200, body.lock().unwrap().clone()),
        ("GET", "/774" | "/141") => (403, String::new()),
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
        let reply = reqwest::get(format!("{base}/{itag}")).await.unwrap();
        assert_eq!(reply.status(), 403);
        assert_eq!(crate::premium_format(&s.url), Some(itag));
        r.refused(&id, &s.url, 1_048_576);
    }
    let high = r.resolve(&id).await.unwrap();
    assert_eq!((high.itag, high.via), (251, Via::NativeVisionOs));
    assert_eq!(
        *log.lock().unwrap(),
        [
            "GET /signed",
            "GET /774",
            "GET /signed",
            "GET /141",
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
