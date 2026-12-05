//! Session-list ownership and revocation through the real HTTP router.
use super::*;

async fn logout_request(
    fixture: &Fixture,
    bearer: Option<&str>,
    cookie: Option<&str>,
    expected: Option<Uuid>,
) -> Response {
    let mut request = Request::builder().method("POST").uri("/api/auth/logout");
    if let Some(bearer) = bearer {
        request = request.header(header::AUTHORIZATION, format!("Bearer {bearer}"));
    }
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, format!("__Host-refresh_token={cookie}"));
    }
    if let Some(expected) = expected {
        request = request.header("X-Logout-Session", expected.to_string());
    }
    let request = request
        .extension(ConnectInfo(SocketAddr::from(([192, 0, 2, 31], 12345))))
        .body(Body::empty())
        .unwrap();
    fixture
        .server
        .clone()
        .router()
        .oneshot(request)
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "requires DISPOSABLE_TEST_DATABASE=1 and TEST_DATABASE_URL"]
async fn logout_preserves_other_sessions_and_rejects_mismatched_credentials() {
    let fixture = Fixture::new(1).await;
    let cookie = session::generate_refresh_token().unwrap();
    let sibling = session::create_session(&fixture.pool, &fixture.users[0], &cookie)
        .await
        .unwrap();
    let selected = fixture.sessions[0];
    for (bearer, cookie, expected, status) in [
        (None, None, Some(selected), StatusCode::UNAUTHORIZED),
        (
            Some("invalid"),
            Some(cookie.raw.as_str()),
            None,
            StatusCode::UNAUTHORIZED,
        ),
        (
            None,
            Some(cookie.raw.as_str()),
            Some(selected),
            StatusCode::CONFLICT,
        ),
        (
            Some(fixture.tokens[0].as_str()),
            Some(cookie.raw.as_str()),
            Some(sibling),
            StatusCode::CONFLICT,
        ),
    ] {
        let rejected = logout_request(&fixture, bearer, cookie, expected).await;
        assert_eq!(rejected.status(), status);
        assert!(!rejected.headers().contains_key(header::SET_COOKIE));
    }
    let logout = logout_request(
        &fixture,
        Some(&fixture.tokens[0]),
        Some(&cookie.raw),
        Some(selected),
    )
    .await;
    assert_eq!(logout.status(), StatusCode::NO_CONTENT);
    assert!(!logout.headers().contains_key(header::SET_COOKIE));
    assert_eq!(
        logout_request(&fixture, Some(&fixture.tokens[0]), None, Some(selected))
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );

    // The sibling whose cookie was present can still rotate. A predecessor
    // identifies that same family for the conditional cookie-only logout.
    let mut tx = fixture.pool.begin().await.unwrap();
    assert!(matches!(
        session::rotate_refresh_token_with(&mut tx, &cookie.raw)
            .await
            .unwrap(),
        session::RefreshRotation::Rotated { .. }
    ));
    tx.commit().await.unwrap();
    let ended = logout_request(&fixture, None, Some(&cookie.raw), Some(sibling)).await;
    assert_eq!(ended.status(), StatusCode::NO_CONTENT);
    assert!(
        ended.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .contains("Max-Age=0")
    );
    assert_eq!(
        logout_request(&fixture, None, Some(&cookie.raw), Some(sibling))
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    fixture.finish().await;
}

async fn session_request(fixture: &Fixture, method: &str, path: &str, token: &str) -> Response {
    fixture
        .request(
            &HttpOperation {
                method: method.to_owned(),
                path: path.to_owned(),
                handler: String::new(),
                policy: "current-session".to_owned(),
                body: None,
                unauthenticated_status: None,
                checks: Vec::new(),
            },
            Some(token),
            218,
        )
        .await
}

#[tokio::test]
#[ignore = "requires DISPOSABLE_TEST_DATABASE=1 and TEST_DATABASE_URL"]
async fn authorization_database_session_controls_scope_reads_and_revocation_to_the_owner() {
    let fixture = Fixture::new(2).await;
    let second = session::create_session(
        &fixture.pool,
        &fixture.users[0],
        &session::generate_refresh_token().unwrap(),
    )
    .await
    .unwrap();
    let second_token = fixture.token(second).await;
    let response = session_request(&fixture, "GET", "/api/auth/sessions", &fixture.tokens[0]).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        response.headers()[header::CACHE_CONTROL]
            .to_str()
            .unwrap()
            .contains("no-store")
    );
    let entries: Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), 8192)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(entries.as_array().unwrap().len(), 2);
    assert_eq!(entries[0]["id"], fixture.sessions[0].to_string());
    assert_eq!(entries[0]["current"], true);
    for row in entries.as_array().unwrap() {
        assert_eq!(row.as_object().unwrap().len(), 5);
        assert_ne!(row["id"], fixture.sessions[1].to_string());
    }
    let foreign = format!("/api/auth/sessions/{}", fixture.sessions[1]);
    assert_eq!(
        session_request(&fixture, "DELETE", &foreign, &fixture.tokens[0])
            .await
            .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        session_request(&fixture, "GET", "/api/auth/profile", &fixture.tokens[1])
            .await
            .status(),
        StatusCode::OK
    );
    let bulk = session_request(
        &fixture,
        "DELETE",
        "/api/auth/sessions/others",
        &fixture.tokens[0],
    )
    .await;
    assert_eq!(bulk.status(), StatusCode::NO_CONTENT);
    assert!(!bulk.headers().contains_key(header::SET_COOKIE));
    assert_eq!(
        session_request(&fixture, "GET", "/api/auth/profile", &second_token)
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        session_request(&fixture, "GET", "/api/auth/profile", &fixture.tokens[0])
            .await
            .status(),
        StatusCode::OK
    );
    let own = format!("/api/auth/sessions/{}", fixture.sessions[0]);
    let revoke = session_request(&fixture, "DELETE", &own, &fixture.tokens[0]).await;
    assert_eq!(revoke.status(), StatusCode::NO_CONTENT);
    assert!(
        !revoke.headers().contains_key(header::SET_COOKIE),
        "a bearer-only request must not clear an unrelated browser cookie"
    );
    assert_eq!(
        session_request(&fixture, "GET", "/api/auth/sessions", &fixture.tokens[0])
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    fixture.finish().await;
}
