use super::*;
use crate::job::tests::{picture_of, server, settled, sky, SIZE};
use axum::http::StatusCode;
use psf_guard_stack_preview::test_host::TestHost;

fn query(project: i32, file: &str) -> Query<AddQuery> {
    Query(AddQuery {
        catalog: DatabaseId::from("rig"),
        project_id: ProjectId(project),
        file: file.into(),
    })
}

fn answer<T>(answer: Answer<T>) -> T {
    match answer {
        Ok(Json(answer)) => answer.data.unwrap(),
        Err(error) => panic!("{}", error.message()),
    }
}

fn refusal<T>(answer: Answer<T>) -> String {
    answer.err().expect("a refusal").message()
}

async fn bytes(response: Response) -> Vec<u8> {
    response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes()
        .to_vec()
}

async fn listed(state: &Arc<TestHost>) -> Vec<FinishedPictureView> {
    answer(list(State(Arc::clone(state))).await)
}

#[tokio::test]
async fn a_picture_is_added_shown_downloaded_and_removed() {
    let folder = tempfile::tempdir().unwrap();
    let state = server(folder.path(), true);
    let host = || State(Arc::clone(&state));
    let file = picture_of(&sky(false));
    let added = answer(
        add(
            host(),
            None,
            query(1, r"C:\pictures\Überblick 2.png"),
            Body::from(file.clone()),
        )
        .await,
    );
    assert_eq!(added.name, "Überblick 2");
    let picture = settled(&state, added.id);
    assert!(picture.place.is_some());
    assert_eq!(picture.projects.len(), 1);
    assert_eq!(listed(&state).await, std::slice::from_ref(&picture));

    let shown = image(host(), Path(added.id)).await.unwrap();
    let drawn = image::load_from_memory(&bytes(shown).await).unwrap();
    assert_eq!((drawn.width(), drawn.height()), SIZE);

    let download = original(host(), Path(added.id)).await.unwrap();
    assert_eq!(download.status(), StatusCode::OK);
    assert_eq!(
        download.headers()[CONTENT_DISPOSITION],
        "attachment; filename=\"_berblick 2.png\"; filename*=UTF-8''%C3%9Cberblick%202.png"
    );
    assert_eq!(bytes(download).await, file);

    // Its project is gone, so nothing shows it.
    let sql = |statement: &str| {
        state
            .get_database(&DatabaseId::from("rig"))
            .unwrap()
            .catalog
            .write_blocking(|conn| conn.execute_batch(statement).map_err(AppError::db))
            .unwrap()
    };
    sql("UPDATE project SET guid = 'other' WHERE Id = 1");
    assert!(listed(&state).await.is_empty());
    sql("UPDATE project SET guid = 'one' WHERE Id = 1");

    answer(remove(host(), Path(added.id)).await);
    assert!(listed(&state).await.is_empty());
}

#[tokio::test]
async fn files_and_projects_that_cannot_have_a_picture_are_refused() {
    let folder = tempfile::tempdir().unwrap();
    let state = server(folder.path(), false);
    let host = || State(Arc::clone(&state));
    let refused = add(host(), None, query(1, "stack.fits"), Body::from("x")).await;
    assert!(refusal(refused).contains("JPEG, PNG or TIFF"));
    let refused = add(host(), None, query(2, "a.png"), Body::from("x")).await;
    assert!(refusal(refused).contains("GUID"));
    let refused = add(host(), None, query(1, "a.png"), Body::empty()).await;
    assert!(refusal(refused).contains("empty"));
    // Nothing is left of them.
    let left = std::fs::read_dir(folder.path().join("finished-pictures"));
    assert_eq!(left.unwrap().count(), 0);
}

#[tokio::test]
async fn a_picture_is_placed_by_hand_on_the_image_the_person_saw() {
    let folder = tempfile::tempdir().unwrap();
    let state = server(folder.path(), false);
    let host = || State(Arc::clone(&state));
    let file = picture_of(&sky(false));
    let added = answer(add(host(), None, query(1, "a.png"), Body::from(file)).await);
    let failed = settled(&state, added.id);
    assert!(failed.problem.is_some() && failed.place.is_none());
    let request = PlaceByHandRequest {
        wcs: SkyTanWcs {
            crpix1: 599.5,
            crpix2: 449.5,
            crval1: 83.0,
            crval2: 22.0,
            cd11: -0.0014,
            cd12: 0.0,
            cd21: 0.0,
            cd22: -0.0014,
        },
        width: SIZE.0,
        height: SIZE.1,
    };
    let placed = answer(place(host(), Path(added.id), Json(request.clone())).await);
    assert_eq!(placed.place.unwrap().placed, PlacedBy::Hand);
    assert_eq!(placed.problem, None);

    let other_image = PlaceByHandRequest {
        width: 10,
        ..request.clone()
    };
    let refused = place(host(), Path(added.id), Json(other_image)).await;
    assert!(refusal(refused).contains("replaced"));
    let mut flat = request;
    flat.wcs.cd11 = 0.0;
    let refused = place(host(), Path(added.id), Json(flat)).await;
    assert!(refusal(refused).contains("not a place"));

    // A search that finds nothing leaves the place as it was.
    answer(solve(host(), Path(added.id)).await);
    let searched = settled(&state, added.id);
    assert_eq!(searched.place.unwrap().placed, PlacedBy::Hand);
    assert!(searched.problem.is_some());
}
