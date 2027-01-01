use super::*;

const REFUSAL: &str = "UNPLAYABLE: This video is not available";

fn refused() -> NativeError {
    NativeError::NotAvailable(REFUSAL.into())
}

#[tokio::test]
async fn the_account_gets_a_turn_after_the_last_anonymous_refusal() {
    let chain = Chain::default();
    let s = Script::default()
        .native(Err(refused()))
        .signed(Ok(signed_stream()));
    assert_eq!(
        within(chain.resolve(&s, &id())).await.unwrap().via,
        Via::NativeSigned
    );
    assert_eq!(s.calls(), ["native", "signed"]);

    let s = Script::default()
        .native(Err(NativeError::Skip("embedding disabled".into())))
        .default_clients(Err(ResolveError::Unavailable("members only".into())))
        .signed(Ok(signed_stream()));
    assert_eq!(
        within(chain.resolve(&s, &other())).await.unwrap().via,
        Via::NativeSigned
    );
    assert_eq!(s.calls(), ["native", "default", "signed"]);
    assert_eq!(chain.take_fallback_reason(&other()), None);
}

#[tokio::test]
async fn the_same_refusal_stands_until_a_new_session() {
    let chain = Chain::default();
    let s = Script::default()
        .native(Err(refused()))
        .native(Err(refused()))
        .native(Err(refused()))
        .signed(Err(NativeError::Skip("private".into())))
        .signed(Ok(signed_stream()));
    let e = ResolveError::Unavailable(REFUSAL.into());
    assert_eq!(within(chain.resolve(&s, &id())).await.unwrap_err(), e);
    assert_eq!(within(chain.resolve(&s, &id())).await.unwrap_err(), e);
    assert_eq!(s.calls(), ["native", "signed", "native"]);
    let next = Script {
        session: s.session + 1,
        ..Script::default()
    }
    .native(Err(refused()))
    .signed(Ok(signed_stream()));
    assert_eq!(
        within(chain.resolve(&next, &id())).await.unwrap().via,
        Via::NativeSigned
    );
    // A late resolve from the first session must still see its attempt.
    assert_eq!(within(chain.resolve(&s, &id())).await.unwrap_err(), e);
}

#[tokio::test]
async fn a_background_refusal_waits_for_the_player() {
    let chain = Chain::default();
    let s = Script::default()
        .native(Err(refused()))
        .native(Err(refused()))
        .native(Err(refused()))
        .native(Err(refused()))
        .signed(Ok(signed_stream()));
    let urgent = Notify::new();
    for ahead in [Ahead::Maybe, Ahead::Later, Ahead::Soon] {
        assert_eq!(
            within(chain.resolve_ahead(&s, &id(), &urgent, ahead))
                .await
                .unwrap_err(),
            ResolveError::Deferred
        );
    }
    urgent.notify_one();
    assert_eq!(
        within(chain.resolve_ahead(&s, &id(), &urgent, Ahead::Later))
            .await
            .unwrap()
            .via,
        Via::NativeSigned
    );
    assert_eq!(
        s.calls(),
        ["native", "native", "native", "native", "signed"]
    );
}

#[tokio::test]
async fn a_network_failure_neither_starts_nor_repeats_the_last_try() {
    let chain = Chain::default();
    let s = Script::default()
        .native(Err(NativeError::Skip("embedding disabled".into())))
        .default_clients(Err(ResolveError::Network("offline".into())))
        .native(Err(refused()))
        .native(Err(refused()))
        .signed(Err(NativeError::Network("connection reset".into())))
        .signed(Ok(signed_stream()));
    for _ in 0..3 {
        assert!(matches!(
            within(chain.resolve(&s, &id())).await,
            Err(ResolveError::Network(_))
        ));
    }
    assert_eq!(
        s.calls(),
        ["native", "default", "native", "signed", "native"]
    );
}
