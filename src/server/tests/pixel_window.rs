//! Tests of reading a pixel window through the routes that serve one.
//! The reading itself is `psf_guard_core::pixel_window`.

mod tests {
    use axum::Json;
    use base64::Engine as _;
    use psf_guard_api::error::AppError;
    use psf_guard_core::pixel_window::*;
    use std::path::PathBuf;

    fn decoded(response: &PixelWindowResponse) -> Vec<f32> {
        base64::engine::general_purpose::STANDARD
            .decode(&response.values)
            .unwrap()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|bytes| f32::from_le_bytes(*bytes))
            .collect()
    }

    fn stack(directory: &std::path::Path) -> PathBuf {
        // A 300x2 stack whose sample at (x, y) is y·1000 + x.
        let pixels: Vec<f32> = (0..2)
            .flat_map(|y| (0..300).map(move |x| (y * 1000 + x) as f32))
            .collect();
        let path = directory.join("stack.fits");
        seiza_fits::write_f32_image(&path, 300, 2, seiza_fits::F32ImageData::Mono(&pixels), &[])
            .unwrap();
        path
    }

    #[tokio::test]
    async fn a_window_sends_the_samples_of_its_part_of_the_image() {
        let directory = tempfile::tempdir().unwrap();
        let query = WindowQuery {
            x: 256,
            y: 0,
            width: 64,
            height: 64,
        };
        let Json(response) = read(stack(directory.path()), query).await.unwrap();
        let window = response.data.unwrap();
        assert_eq!(
            (window.image_width, window.image_height, window.planes),
            (300, 2, 1)
        );
        // Clipped to the image: 44 columns of 2 rows.
        assert_eq!(
            (window.x, window.y, window.width, window.height),
            (256, 0, 44, 2)
        );
        let values = decoded(&window);
        assert_eq!(values.len(), 88);
        assert_eq!((values[0], values[43], values[44]), (256.0, 299.0, 1256.0));
    }

    /// The route beside a stack's FITS download reads that FITS.
    #[tokio::test]
    async fn the_window_route_reads_the_stack_its_download_serves() {
        use axum::body::Body;
        use axum::http::Request;
        use std::sync::Arc;
        use tower::ServiceExt as _;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rig.sqlite");
        let images = dir.path().join("images");
        std::fs::create_dir_all(&images).unwrap();
        psf_stacking::ts_schema::apply_schema(&rusqlite::Connection::open(&path).unwrap()).unwrap();
        let catalog = crate::server::databases::database_context::DatabaseContext::new(
            "rig".into(),
            "Rig".into(),
            path.display().to_string(),
            crate::server::databases::database_context::DatabaseFolders::images(vec![images
                .display()
                .to_string()]),
            dir.path().join("cache"),
        )
        .unwrap();
        let job_id = "a".repeat(64);
        let job = psf_guard_core::storage::stacks(&catalog.stack_root).join(&job_id);
        std::fs::create_dir_all(&job).unwrap();
        std::fs::rename(stack(dir.path()), job.join("group-0.fits")).unwrap();
        let state = crate::server::state::AppState::new_for_test(
            rusqlite::Connection::open_in_memory().unwrap(),
        );
        {
            let mut databases = state.databases.write().unwrap();
            databases.clear();
            databases.insert(catalog.id.clone(), Arc::new(catalog));
        }
        let app = axum::Router::new().nest("/api", crate::server::api_router(Arc::new(state)));
        let get = |uri: String| {
            Request::builder()
                .uri(uri)
                .header("host", "localhost")
                .body(Body::empty())
                .unwrap()
        };

        let response = app
            .clone()
            .oneshot(get(format!(
                "/api/db/rig/stack-previews/{job_id}/0/fits/window?v=rev&x=298&y=1&width=4&height=4"
            )))
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let reply: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let window = &reply["data"];
        assert_eq!(
            (
                &window["x"],
                &window["y"],
                &window["width"],
                &window["height"]
            ),
            (&298.into(), &1.into(), &2.into(), &1.into())
        );
        let values: Vec<f32> = base64::engine::general_purpose::STANDARD
            .decode(window["values"].as_str().unwrap())
            .unwrap()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|bytes| f32::from_le_bytes(*bytes))
            .collect();
        assert_eq!(values, [1298.0, 1299.0]);

        // Another group of the job has no file, and a malformed job is refused.
        let missing = app
            .clone()
            .oneshot(get(format!(
                "/api/db/rig/stack-previews/{job_id}/1/fits/window?x=0&y=0&width=1&height=1"
            )))
            .await
            .unwrap();
        assert_eq!(missing.status(), 404);
        let malformed = app
            .oneshot(get(
                "/api/db/rig/stack-previews/nope/0/fits/window?x=0&y=0&width=1&height=1".into(),
            ))
            .await
            .unwrap();
        assert_eq!(malformed.status(), 400);
    }

    #[tokio::test]
    async fn a_window_is_small_and_of_a_file_that_exists() {
        let directory = tempfile::tempdir().unwrap();
        let path = stack(directory.path());
        let too_wide = WindowQuery {
            x: 0,
            y: 0,
            width: MAX_WINDOW_EDGE + 1,
            height: 1,
        };
        assert!(matches!(
            read(path.clone(), too_wide).await,
            Err(AppError::BadRequest(_))
        ));
        let empty = WindowQuery {
            width: 0,
            ..too_wide
        };
        assert!(matches!(
            read(path, empty).await,
            Err(AppError::BadRequest(_))
        ));
        let one = WindowQuery {
            x: 0,
            y: 0,
            width: 1,
            height: 1,
        };
        assert!(matches!(
            read(directory.path().join("missing.fits"), one).await,
            Err(AppError::NotFound)
        ));
    }
}
