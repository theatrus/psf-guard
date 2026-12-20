//! The database a route names in its `{db_id}` path segment, for the
//! extractors each crate builds on it.

use axum::extract::{FromRequestParts, RawPathParams};
use axum::http::request::Parts;
use axum::http::StatusCode;
use psf_stacking::ids::DatabaseId;

/// The slug in the matched route's `{db_id}` segment. A route mounted
/// without that segment is answered 400.
pub async fn database_id<S: Send + Sync>(
    parts: &mut Parts,
    state: &S,
) -> Result<DatabaseId, (StatusCode, String)> {
    let raw = RawPathParams::from_request_parts(parts, state)
        .await
        .map_err(|error| (StatusCode::BAD_REQUEST, error.to_string()))?;
    raw.iter()
        .find(|(key, _)| *key == "db_id")
        .map(|(_, value)| DatabaseId::from(value))
        .ok_or((
            StatusCode::BAD_REQUEST,
            "route is missing required {db_id} segment".to_string(),
        ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{routing::get, Router};
    use tower::ServiceExt;

    async fn answer(uri: &str) -> (StatusCode, String) {
        async fn handler(mut parts: Parts) -> (StatusCode, String) {
            match database_id(&mut parts, &()).await {
                Ok(id) => (StatusCode::OK, id.into_string()),
                Err(refusal) => refusal,
            }
        }
        let app = Router::new()
            .route("/db/{db_id}/x", get(handler))
            .route("/other/{name}", get(handler));
        let response = app
            .oneshot(
                axum::http::Request::get(uri)
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), 1024)
            .await
            .unwrap();
        (status, String::from_utf8(body.to_vec()).unwrap())
    }

    #[tokio::test]
    async fn the_slug_comes_from_the_db_id_segment() {
        assert_eq!(
            answer("/db/astro/x").await,
            (StatusCode::OK, "astro".into())
        );
        let (status, message) = answer("/other/astro").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(message.contains("{db_id}"), "{message}");
    }
}
