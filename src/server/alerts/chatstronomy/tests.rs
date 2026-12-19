use super::*;
use crate::server::alerts::AlertKey;
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    routing::post,
    Json, Router,
};
use psf_guard_core::alert_settings::{AlertSettings, DestinationKind};
use std::sync::{Arc, Mutex};

const PROFILE: &str = "6f3a2b1c-0d4e-4f5a-8b9c-1d2e3f4a5b6c";

/// What a fake Hub received, and what it answers to alerts.
#[derive(Default)]
struct Hub {
    alerts: Vec<(HeaderMap, serde_json::Value)>,
    answer: Option<(u16, &'static str)>,
}

async fn fake_hub() -> (url::Url, Arc<Mutex<Hub>>) {
    async fn pair(Json(body): Json<serde_json::Value>) -> (StatusCode, Json<serde_json::Value>) {
        if body["pairing_token"] == "csdp_good" && body["kind"] == "psf_guard" {
            (
                StatusCode::OK,
                Json(
                    serde_json::json!({"protocol_version": 1, "device_id": 42, "credential": "csdc_key"}),
                ),
            )
        } else {
            (StatusCode::UNAUTHORIZED, Json(serde_json::json!(null)))
        }
    }
    async fn alert(
        State(hub): State<Arc<Mutex<Hub>>>,
        headers: HeaderMap,
        Json(body): Json<serde_json::Value>,
    ) -> (StatusCode, Json<serde_json::Value>) {
        let mut hub = hub.lock().unwrap();
        hub.alerts.push((headers, body));
        let (code, status) = hub.answer.unwrap_or((200, "delivered"));
        (
            StatusCode::from_u16(code).unwrap(),
            Json(serde_json::json!({"status": status, "retry_after_seconds": 0})),
        )
    }
    let hub = Arc::new(Mutex::new(Hub::default()));
    let app = Router::new()
        .route("/v1/devices/pair", post(pair))
        .route("/v1/devices/alerts", post(alert))
        .with_state(hub.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url::Url::parse(&address).unwrap(), hub)
}

fn destination(hub: &url::Url, pairing: Option<Pairing>) -> Destination {
    Destination {
        id: "hub".into(),
        name: "Observatory Discord".into(),
        kind: DestinationKind::Chatstronomy,
        url: hub.to_string(),
        token: None,
        on: true,
        pairing,
    }
}

fn pairing() -> Pairing {
    Pairing {
        installation_id: Uuid::from_u128(7),
        credential: "csdc_key".into(),
        device_id: 42,
    }
}

fn alert() -> Alert {
    Alert {
        key: AlertKey::Test,
        profile_id: Some(PROFILE.into()),
        preview: None,
        event: "frames_turning_bad",
        title: "NGC 7000 – North America: Ha frames are failing".into(),
        message: "The last 3 Ha frames failed screening.".into(),
        database: "Observatory".into(),
        target: Some("NGC 7000".into()),
        filter: Some("Ha".into()),
        link: Some("https://guard.example.net/#/sequence?db=obs&project=1&target=2".into()),
        at: "2026-12-05T06:00:00Z".into(),
    }
}

#[tokio::test]
async fn a_code_is_exchanged_for_a_credential_and_a_refused_code_is_explained() {
    let (hub, _) = fake_hub().await;
    let client = super::super::deliver::client();
    let paired = pair(
        &client,
        &destination(&hub, None),
        " csdp_good ",
        Uuid::from_u128(7),
    )
    .await
    .unwrap();
    assert_eq!(paired, pairing());
    let refused = pair(
        &client,
        &destination(&hub, None),
        "csdp_used",
        Uuid::from_u128(7),
    )
    .await
    .unwrap_err();
    assert!(refused.contains("Get a new code on the Hub"), "{refused}");
    let typo = pair(
        &client,
        &destination(&hub, None),
        "cspt_rig",
        Uuid::from_u128(7),
    )
    .await
    .unwrap_err();
    assert!(typo.contains("starts with csdp_"), "{typo}");
}

#[tokio::test]
async fn an_alert_goes_to_the_hub_with_its_rig_and_pairing() {
    let (hub, received) = fake_hub().await;
    let destination = destination(&hub, Some(pairing()));
    let jpeg = [0xff, 0xd8, 1, 0xff, 0xd9];
    let delivery = send(
        &super::super::deliver::client(),
        &destination,
        hub.clone(),
        &alert(),
        Some(&jpeg),
    )
    .await;
    assert!(delivery.sent, "{delivery:?}");
    let received = received.lock().unwrap();
    let (headers, body) = &received.alerts[0];
    assert_eq!(headers["authorization"], "Bearer csdc_key");
    assert_eq!(headers["x-installation-id"], Uuid::from_u128(7).to_string());
    assert_eq!(body["kind"], "frames_turning_bad");
    assert_eq!(body["profile_id"], PROFILE);
    assert_eq!(body["occurred_at"], "2026-12-05T06:00:00Z");
    assert_eq!(
        body["link"],
        "https://guard.example.net/#/sequence?db=obs&project=1&target=2"
    );
    assert_eq!(body["jpeg_base64"], "/9gB/9k=");
}

#[tokio::test]
async fn the_hubs_answers_say_what_to_do() {
    let (hub, received) = fake_hub().await;
    let client = super::super::deliver::client();
    let paired = destination(&hub, Some(pairing()));
    let cases = [
        ((200, "no_destinations"), "Attach PSF Guard to the server"),
        ((200, "retry"), "tries again at its next check"),
        ((401, "unused"), "pair again"),
    ];
    for (answer, says) in cases {
        received.lock().unwrap().answer = Some(answer);
        let delivery = send(&client, &paired, hub.clone(), &alert(), None).await;
        assert!(!delivery.sent);
        let error = delivery.error.unwrap();
        assert!(error.contains(says), "{error}");
    }
    let unpaired = send(
        &client,
        &destination(&hub, None),
        hub.clone(),
        &alert(),
        None,
    )
    .await;
    assert!(!unpaired.sent);
    assert!(unpaired.error.unwrap().contains("Enter a pairing code"));
    // Nothing went to the Hub without a pairing.
    assert_eq!(received.lock().unwrap().alerts.len(), 3);
}

#[test]
fn the_same_alert_keeps_its_id_and_a_changed_one_gets_another() {
    let first = hub_alert(&alert(), None);
    assert_eq!(first["event_id"], hub_alert(&alert(), None)["event_id"]);
    let mut changed = alert();
    changed.message.push_str(" Main reason: Clouds.");
    assert_ne!(first["event_id"], hub_alert(&changed, None)["event_id"]);
    assert_ne!(
        first["event_id"],
        hub_alert(&alert(), Some(&[1, 2]))["event_id"]
    );
}

#[test]
fn an_alert_the_hub_does_not_list_goes_as_a_general_message() {
    for listed in [
        "frames_turning_bad",
        "goal_reached",
        "stacks_refreshed",
        "test",
    ] {
        let mut known = alert();
        known.event = listed;
        assert_eq!(hub_alert(&known, None)["kind"], listed);
    }
    let mut plan = alert();
    plan.event = "tonights_plan";
    plan.title = "Tonight on Ridge 130: M31".into();
    let body = hub_alert(&plan, None);
    assert_eq!(body["kind"], "message");
    assert_eq!(body["title"], "Tonight on Ridge 130: M31");
}

#[test]
fn a_hub_address_is_https_unless_it_is_this_computer() {
    let at = |url: &str| destination(&url::Url::parse(url).unwrap(), None).check_url();
    assert!(at("https://hub.chatstronomy.com").is_ok());
    assert!(at("http://127.0.0.1:8080").is_ok());
    assert_eq!(
        at("http://hub.example.net").unwrap_err(),
        "a Chatstronomy Hub address starts with https://"
    );
}

#[test]
fn the_browser_never_sees_a_pairing_and_cannot_set_one() {
    let hub = url::Url::parse("https://hub.chatstronomy.com").unwrap();
    let stored = AlertSettings {
        destinations: vec![destination(&hub, Some(pairing()))],
        ..AlertSettings::default()
    };
    let shown = super::super::routes::response(stored.clone(), true);
    assert_eq!(shown.paired, vec!["hub".to_owned()]);
    assert!(shown.settings.destinations[0].pairing.is_none());
    assert!(!serde_json::to_string(&shown.settings)
        .unwrap()
        .contains("csdc_key"));

    // Saving the form keeps the stored pairing for the same Hub...
    let mut saved = shown.settings.clone();
    saved.keep_pairings(Some(&stored));
    assert_eq!(saved.destinations[0].pairing, Some(pairing()));
    // ...ignores one the browser sends...
    let mut forged = shown.settings.clone();
    forged.destinations[0].pairing = Some(Pairing {
        credential: "csdc_forged".into(),
        ..pairing()
    });
    forged.keep_pairings(Some(&stored));
    assert_eq!(forged.destinations[0].pairing, Some(pairing()));
    // ...and drops it when the destination moves to another Hub.
    let mut moved = shown.settings;
    moved.destinations[0].url = "https://hub.example.net".into();
    moved.keep_pairings(Some(&stored));
    assert_eq!(moved.destinations[0].pairing, None);
}

#[test]
fn a_debug_print_leaves_the_credential_out() {
    assert!(!format!("{:?}", pairing()).contains("csdc_key"));
}

#[test]
fn a_cached_preview_is_found_and_shrunk_to_a_jpeg_for_the_hub() {
    use psf_guard_catalog::preview_pregeneration::{MIDTONE, SHADOW};

    let temp = tempfile::tempdir().unwrap();
    let database = temp.path().join("catalog.sqlite");
    psf_stacking::ts_schema::create_fresh_db(&database).unwrap();
    let ctx = DatabaseContext::new(
        "obs".into(),
        "Observatory".into(),
        database.to_string_lossy().into_owned(),
        crate::server::database_context::DatabaseFolders::images(vec![temp
            .path()
            .to_string_lossy()
            .into_owned()]),
        temp.path().join("cache"),
    )
    .unwrap();
    let image = AcquiredImage {
        id: 9,
        project_id: 1,
        target_id: 2,
        acquired_date: Some(1_800_000_000),
        filter_name: "Ha".into(),
        grading_status: 0,
        metadata: r#"{"FileName": "C:\\Images\\M31_Ha_0009.fits"}"#.into(),
        reject_reason: None,
        profile_id: Some(PROFILE.into()),
        guid: None,
    };
    assert_eq!(cached_preview(&ctx, &image), None, "nothing is rendered");

    let key = psf_guard_catalog::image_artifacts::preview_cache_key(
        &image,
        "M31_Ha_0009.fits",
        psf_guard_catalog::image_artifacts::PreviewLook {
            size: "screen",
            stretch: true,
            midtone: MIDTONE,
            shadow: SHADOW,
            color: false,
        },
        None,
    );
    ctx.cache().ensure_category_dir("previews").unwrap();
    let path = ctx.cache().get_cached_path("previews", &key, "png");
    image::RgbImage::from_fn(2400, 1600, |x, y| {
        image::Rgb([(x % 251) as u8, (y % 241) as u8, 90])
    })
    .save(&path)
    .unwrap();
    assert_eq!(cached_preview(&ctx, &image), Some(path.clone()));

    let jpeg = preview_jpeg(&path).unwrap();
    assert!(jpeg.len() <= MAX_JPEG);
    assert!(jpeg.starts_with(&[0xff, 0xd8]) && jpeg.ends_with(&[0xff, 0xd9]));
    let shrunk = image::load_from_memory(&jpeg).unwrap();
    assert!(shrunk.width() <= 1280 && shrunk.height() <= 1280);
}
