//! Tests of the server's rendering of Studio pictures, on stacks written
//! here: a server with one database, whose project 1 has an H-alpha and an
//! OIII stack of target 7, and a Studio document saved for them.

use psf_stacking::ids::{ImageId, ProjectId, StackTarget};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use axum::extract::{Path as RoutePath, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::Json;

use super::super::{
    LatestStackPreviewGroup, LatestStackPreviews, StackGroupState, StackGroupStatus,
    StackInputImage, StackScoringSettings, StackSkyOrientation, STACK_PREVIEW_CACHE_VERSION,
};
use super::picture::{self, ExportFormat, Output, PreviewSize, Wanted};
use super::routes::{self, DraftRender, ExportRequest, RenderQuery};
use super::{sweep, Asked, Request, Stage, StatusQuery, StudioRenderLine};
use crate::catalog::RouteStacks;
use crate::test_host::TestCatalog;
use crate::test_host::TestHost;
use psf_guard_api::error::AppError;
use psf_guard_core::preview_generation::GenerationState;
use psf_guard_studio_pictures::studio_documents::{
    NewDocument, Saved, StackFingerprint, StudioDocuments,
};
use psf_stacking::concurrency::Priority;
use psf_stacking::ids::DatabaseId;
use psf_studio_core::color::StackColorRole;
use psf_studio_core::studio::{tool_step, Document, Place, StageKind};

const WIDTH: usize = 192;
const HEIGHT: usize = 128;

/// A sky with a gradient, a little noise and stars spread over the frame,
/// enough for registration to find. `dim` scales the stars, as OIII is
/// dimmer than H-alpha.
fn sky(dim: f32, seed: u32) -> Vec<f32> {
    let mut state = seed;
    let mut noise = move || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) as f32 / (1 << 24) as f32 - 0.5
    };
    let stars: Vec<(f32, f32)> = (0..24)
        .map(|at| {
            let at = at as f32;
            (12.0 + (at * 37.0) % 168.0, 10.0 + (at * 23.0) % 108.0)
        })
        .collect();
    (0..WIDTH * HEIGHT)
        .map(|at| {
            let (x, y) = ((at % WIDTH) as f32, (at / WIDTH) as f32);
            let star: f32 = stars
                .iter()
                .map(|(cx, cy)| {
                    let distance = (x - cx).powi(2) + (y - cy).powi(2);
                    0.6 * dim * (-distance / 4.0).exp()
                })
                .sum();
            let nebula = 0.1 * dim * (-((x - 96.0).powi(2) + (y - 64.0).powi(2)) / 900.0).exp();
            0.05 + 0.02 * x / WIDTH as f32 + 0.002 * noise() + star + nebula
        })
        .collect()
}

/// A channel stack of target 7 in the store, and its card.
fn stack(stack_root: &Path, filter: &str, fill: char, dim: f32) -> LatestStackPreviewGroup {
    let job_id: String = std::iter::repeat_n(fill, 64).collect();
    let path = super::super::fits_path(stack_root, &job_id, 0);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    seiza_fits::write_f32_image(
        &path,
        WIDTH,
        HEIGHT,
        seiza_fits::F32ImageData::Mono(&sky(dim, fill as u32)),
        &[seiza_fits::WriteHeaderCard::new(
            "FILTER",
            seiza_fits::HeaderValue::String(filter.into()),
        )],
    )
    .unwrap();
    LatestStackPreviewGroup {
        default_setup: None,
        job_id,
        artifact_revision: "rev-1".into(),
        accepted_only: false,
        created_unix_seconds: 100,
        cache_version: STACK_PREVIEW_CACHE_VERSION,
        order: Default::default(),
        scoring: StackScoringSettings::default(),
        method: Default::default(),
        wbpp: None,
        osc: None,
        group: StackGroupStatus {
            comet: None,
            fusion: None,
            index: 0,
            target_id: StackTarget(7),
            target_name: "M 27".into(),
            filter_name: filter.into(),
            exposure_group: None,
            state: StackGroupState::Ready,
            phase: "ready".into(),
            total_candidates: 2,
            eligible_frames: 2,
            quality_excluded: 0,
            missing_files: 0,
            calibration_excluded: 0,
            processed_frames: 2,
            accepted_frames: 2,
            rejected_frames: 0,
            reused_frames: 0,
            resume_note: None,
            output_channels: 1,
            sky_orientation: Some(StackSkyOrientation::source_frame(WIDTH, HEIGHT, "test")),
            reference_image_id: Some(ImageId(1)),
            color_calibration: None,
            color_calibration_basis: None,
            color_calibration_outdated: None,
            preview_stretch_version: None,
            preview_revision: None,
            live_preview: None,
            preview_render_failed: None,
            total_exposure_seconds: 120.0,
            preview_url: None,
            fits_url: None,
            snr: None,
            snr_url: None,
            final_pass: None,
            calibration_progress: None,
            error: None,
            calibration: psf_stacking::calibration::AppliedCalibration::default(),
            input_images: vec![StackInputImage {
                image_id: ImageId(1),
                grading_status: 1,
            }],
            frames: Vec::new(),
        },
    }
}

/// Which tools the server's own worker has.
enum Tools {
    None,
    /// Seiza's noise model, as a stand-in.
    NoiseModel,
}

struct Server {
    temp: tempfile::TempDir,
    state: Arc<TestHost>,
    ctx: Arc<TestCatalog>,
    cards: Vec<LatestStackPreviewGroup>,
    /// The stand-in for Seiza's noise model, which counts its runs.
    engine: Option<Arc<psf_guard_workers::remote_work::noise_model::testing::FixedEngine>>,
}

impl Server {
    fn new(tools: Tools) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let state = Arc::new(TestHost::new_for_test(
            rusqlite::Connection::open_in_memory().unwrap(),
        ));
        state
            .registry
            .set_path(Some(temp.path().join("config.json")));
        // Never the tools installed on the computer the tests run on.
        let engine = match tools {
            Tools::None => None,
            Tools::NoiseModel => Some(
                psf_guard_workers::remote_work::noise_model::testing::FixedEngine::new("noise-v1"),
            ),
        };
        let for_workers = engine.clone();
        state.jobs.workers.set_tool_source(Arc::new(move || {
            psf_guard_workers::remote_work::LocalTools {
                seiza_models: for_workers.clone().map(|engine| {
                    engine as Arc<dyn psf_guard_workers::remote_work::noise_model::Engine>
                }),
                this_server: true,
                slots: 1,
                ..Default::default()
            }
        }));
        let catalog = rusqlite::Connection::open_in_memory().unwrap();
        catalog
            .execute_batch(
                "CREATE TABLE project(Id INTEGER PRIMARY KEY,guid TEXT);
                 INSERT INTO project VALUES(1,'project-one');
                 CREATE TABLE acquiredimage(Id INTEGER PRIMARY KEY,projectid INTEGER,
                    targetid INTEGER,filtername TEXT,metadata TEXT);
                 CREATE TABLE psf_guard_project_processing (
                    project_key TEXT PRIMARY KEY,
                    split_exposure_groups INTEGER NOT NULL CHECK(split_exposure_groups IN (0,1)),
                    split_chosen INTEGER);
                 INSERT INTO psf_guard_project_processing VALUES ('guid:project-one', 0, 1);",
            )
            .unwrap();
        let mut ctx = TestCatalog::new_for_test(catalog);
        ctx.stack_root = temp.path().join("stacks");
        ctx.cache_dir_path = temp.path().join("cache");
        let cards = vec![
            stack(&ctx.stack_root, "Ha", 'a', 1.0),
            stack(&ctx.stack_root, "OIII", 'b', 0.5),
        ];
        let server = Self {
            temp,
            state,
            ctx: Arc::new(ctx),
            cards,
            engine,
        };
        server.publish();
        server
    }

    /// Writes the project's index of current stacks from the cards.
    fn publish(&self) {
        super::super::stretch::write_json_atomic(
            &super::super::latest_path(&self.ctx.stack_root, ProjectId(1)),
            &LatestStackPreviews {
                schema_version: 2,
                database_id: self.ctx.id.clone(),
                project_id: ProjectId(1),
                updated_unix_seconds: 1,
                groups: self.cards.clone(),
            },
        )
        .unwrap();
    }

    fn line(&self) -> &StudioRenderLine<TestHost> {
        &self.state.jobs.stack_previews.studio_renders
    }

    fn documents(&self) -> StudioDocuments {
        picture::documents(self.state.as_ref(), &self.ctx).unwrap()
    }

    fn fingerprints(&self) -> Vec<StackFingerprint> {
        self.cards
            .iter()
            .map(|card| StackFingerprint {
                filter_name: card.group.filter_name.clone(),
                job_id: card.job_id.clone(),
                group_index: card.group.index,
                artifact_revision: card.artifact_revision.clone(),
                reference_image_id: card.group.reference_image_id,
                width: Some(WIDTH),
                height: Some(HEIGHT),
                comet: false,
            })
            .collect()
    }

    /// Saves `document` as a new picture of target 7, and returns its id.
    fn save(&self, document: &Document) -> String {
        self.save_with(document, self.fingerprints())
    }

    fn save_with(&self, document: &Document, stacks: Vec<StackFingerprint>) -> String {
        let new: NewDocument = serde_json::from_value(serde_json::json!({
            "name": document.name,
            "project_id": 1,
            "target_id": 7,
            "stacks": stacks,
            "document": serde_json::from_str::<serde_json::Value>(&document.to_json()).unwrap(),
        }))
        .unwrap();
        match self.documents().create(new, "tester", 1_000).unwrap() {
            Saved::Saved(record) => record.id,
            Saved::Conflict(_) => panic!("a new document was a conflict"),
        }
    }

    fn request(&self, id: &str, output: Output, priority: Priority) -> Request {
        Request {
            document_id: id.to_string(),
            wanted: Wanted::Newest,
            output,
            save_to_project: false,
            place: Place::Final,
            priority,
            by: "tester".into(),
        }
    }

    fn ask(&self, request: Request) -> Result<Asked, AppError> {
        self.line().ask(
            &self.state,
            &(Arc::clone(&self.ctx) as Arc<dyn crate::catalog::StackCatalog>),
            request,
        )
    }

    fn wait_idle(&self) {
        wait_until("the server has no picture to prepare or render", || {
            self.line().is_idle(&self.ctx.id)
        });
    }

    /// Asks for `output` of the newest revision at the final picture as a
    /// person does, and waits for it.
    fn rendered(&self, id: &str, output: Output) -> picture::Artifact {
        self.rendered_at(id, output, &Place::Final)
    }

    /// How many times the stand-in noise model has run.
    fn tool_runs(&self) -> usize {
        self.engine.as_ref().map_or(0, |engine| {
            engine.runs.load(std::sync::atomic::Ordering::SeqCst)
        })
    }

    /// Renders `document` as a draft of the picture `id`, as Studio's edits
    /// are rendered before they are saved, and waits for it.
    fn rendered_draft(&self, id: &str, document: Document) -> picture::Artifact {
        let draft = self
            .line()
            .keep_draft(&self.ctx.id, id, picture::Draft::new(document));
        let request = || Request {
            wanted: Wanted::Draft(draft.clone()),
            ..self.request(id, PREVIEW, Priority::Interactive)
        };
        if let Asked::Ready(artifact) = self.ask(request()).unwrap() {
            return artifact;
        }
        self.wait_idle();
        match self.ask(request()).unwrap() {
            Asked::Ready(artifact) => artifact,
            Asked::Generating => panic!("the draft was not rendered"),
        }
    }

    fn rendered_at(&self, id: &str, output: Output, place: &Place) -> picture::Artifact {
        let request = || Request {
            place: place.clone(),
            ..self.request(id, output, Priority::Interactive)
        };
        if let Asked::Ready(artifact) = self.ask(request()).unwrap() {
            return artifact;
        }
        self.wait_idle();
        match self.ask(request()).unwrap() {
            Asked::Ready(artifact) => artifact,
            Asked::Generating => {
                fn walk(folder: &Path, into: &mut Vec<String>) {
                    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                        let path = entry.path();
                        into.push(path.display().to_string());
                        if path.is_dir() {
                            walk(&path, into);
                        }
                    }
                }
                let mut files = Vec::new();
                walk(self.temp.path(), &mut files);
                panic!(
                    "the picture was not rendered: {:#?}\nfiles: {files:#?}",
                    self.status(id, &Wanted::Newest, output, place)
                )
            }
        }
    }

    fn status(
        &self,
        id: &str,
        wanted: &Wanted,
        output: Output,
        place: &Place,
    ) -> super::RenderStatus {
        self.line()
            .status(
                &self.state,
                &(Arc::clone(&self.ctx) as Arc<dyn crate::catalog::StackCatalog>),
                StatusQuery {
                    document_id: id,
                    wanted,
                    output,
                    place,
                    save_to_project: false,
                },
                true,
            )
            .unwrap()
    }

    fn document_cache(&self, id: &str) -> PathBuf {
        picture::document_cache(&self.ctx.cache_dir_path, id)
    }

    /// The files in a folder whose names start with a dot: files written
    /// beside their place and not yet renamed.
    fn temporary_files(folder: &Path) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(folder) else {
            return Vec::new();
        };
        entries
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with('.') || name.contains(".partial"))
            .collect()
    }

    fn stores(&self, id: &str) -> Vec<PathBuf> {
        let Ok(entries) = std::fs::read_dir(self.document_cache(id)) else {
            return Vec::new();
        };
        entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "pgtiles")
            })
            .collect()
    }
}

fn wait_until(what: &str, done: impl Fn() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(
            started.elapsed() < Duration::from_secs(120),
            "timed out waiting until {what}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A new picture of H-alpha and OIII, as PSF Studio starts one.
fn document() -> Document {
    psf_studio_core::prepare::new_document("M 27", &[StackColorRole::Ha, StackColorRole::Oiii])
        .unwrap()
}

const PREVIEW: Output = Output::Preview(PreviewSize::Screen);

/// The samples of an image file, as Seiza reads it.
fn samples(path: &Path) -> Vec<u32> {
    seiza_image_io::open(path)
        .unwrap()
        .samples
        .iter()
        .map(|sample| sample.to_bits())
        .collect()
}

/// The server prepares a picture's store from the target's stacks and
/// renders it; the pixels are the ones `render_document` gives for the same
/// store and document, bit for bit.
#[test]
fn the_server_renders_what_render_document_renders() {
    use psf_studio_scene::render::{render_document, RenderDocument, ResultsBeside};
    let server = Server::new(Tools::None);
    let document = document();
    let id = server.save(&document);

    let export = server.rendered(&id, Output::Export(ExportFormat::Fits));

    // The store is below the database's cache folder, with its record.
    let stores = server.stores(&id);
    assert_eq!(stores.len(), 1, "{stores:?}");
    let store = &stores[0];
    assert!(store.starts_with(server.ctx.cache_dir_path.join("studio").join(&id)));
    let record = psf_studio_core::prepare::read_prepared_record(store).unwrap();
    assert!(record["store_key"]
        .as_str()
        .is_some_and(|key| key.starts_with("channels:")));
    assert!(Server::temporary_files(&server.document_cache(&id)).is_empty());

    // The same store and document, rendered here.
    let files = picture::StoredFiles {
        store: server.documents(),
        cache: server.document_cache(&id),
    };
    let direct = render_document(
        &document,
        store,
        &files,
        &ResultsBeside(store.clone()),
        &Place::Final,
        &RenderDocument::default(),
    )
    .unwrap();
    let written = server.temp.path().join("direct.fits");
    psf_studio_scene::export::write_file(&direct, &written, &Default::default()).unwrap();
    assert_eq!(samples(&export.path), samples(&written));
    assert_eq!(
        (export.sidecar.width, export.sidecar.height),
        (direct.image.width, direct.image.height)
    );
    assert_eq!(export.sidecar.not_drawn, direct.not_drawn);
    assert_eq!(export.sidecar.revision, Some(1));

    // A preview is that render reduced: here the picture is smaller than a
    // preview, so it is the picture, as `write_preview` writes it.
    let preview = server.rendered(&id, PREVIEW);
    let direct_preview = server.temp.path().join("direct.png");
    psf_studio_scene::export::write_preview(
        &direct_preview,
        direct.image.width,
        direct.image.height,
        &direct.image.data,
        direct.peak,
    )
    .unwrap();
    assert_eq!(
        std::fs::read(&preview.path).unwrap(),
        std::fs::read(&direct_preview).unwrap()
    );
    // The second render prepared nothing again.
    assert_eq!(server.stores(&id).len(), 1);
    assert!(Server::temporary_files(&server.document_cache(&id).join("renders")).is_empty());
}

/// Each export format the server offers is written, and read back at the
/// picture's size.
#[test]
fn every_export_format_is_written() {
    let server = Server::new(Tools::None);
    let id = server.save(&document());
    for format in ExportFormat::ALL {
        let export = server.rendered(&id, Output::Export(format));
        assert!(
            std::fs::metadata(&export.path).unwrap().len() > 0,
            "{format:?}"
        );
        assert_eq!(
            export.path.extension().unwrap().to_string_lossy(),
            format.extension()
        );
        if format != ExportFormat::Avif {
            let read = seiza_image_io::open(&export.path).unwrap();
            assert_eq!(
                (read.width, read.height),
                (export.sidecar.width, export.sidecar.height),
                "{format:?}"
            );
        }
    }
    // The two TIFFs are two files.
    let tiff = server.rendered(&id, Output::Export(ExportFormat::Tiff));
    let float = server.rendered(&id, Output::Export(ExportFormat::Tiff32));
    assert_ne!(tiff.path, float.path);
}

fn status_of(response: Response) -> StatusCode {
    response.status()
}

async fn body_json(response: Response) -> serde_json::Value {
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

impl Server {
    async fn get_render(&self, id: &str, query: RenderQuery) -> Result<Response, AppError> {
        routes::render_route(
            State(self.state.clone()),
            RouteStacks(self.ctx.clone()),
            None,
            RoutePath((DatabaseId::from("test"), id.to_string())),
            Query(query),
        )
        .await
    }

    async fn get_status(
        &self,
        id: &str,
        query: RenderQuery,
    ) -> Result<serde_json::Value, AppError> {
        let Json(answer) = routes::render_status_route(
            State(self.state.clone()),
            RouteStacks(self.ctx.clone()),
            None,
            RoutePath((DatabaseId::from("test"), id.to_string())),
            Query(query),
        )
        .await?;
        Ok(serde_json::to_value(answer.data).unwrap())
    }

    async fn wait_idle_async(&self) {
        let started = Instant::now();
        while !self.line().is_idle(&self.ctx.id) {
            assert!(started.elapsed() < Duration::from_secs(120), "still busy");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}

/// A picture nobody rendered is answered 202 and queued; once it is
/// rendered the same request is answered 200 with the image, and the
/// status route says what it is without.
#[tokio::test(flavor = "multi_thread")]
async fn a_render_is_answered_202_then_200() {
    let server = Server::new(Tools::None);
    let id = server.save(&document());

    let first = server
        .get_render(&id, RenderQuery::default())
        .await
        .unwrap();
    assert_eq!(status_of(first), StatusCode::ACCEPTED);
    let generating = server
        .get_status(&id, RenderQuery::default())
        .await
        .unwrap();
    assert_eq!(generating["state"], "generating", "{generating}");
    assert!(generating["stage"].is_string(), "{generating}");

    server.wait_idle_async().await;
    let second = server
        .get_render(&id, RenderQuery::default())
        .await
        .unwrap();
    assert_eq!(second.status(), StatusCode::OK);
    assert_eq!(second.headers()["content-type"], "image/png");
    let bytes = axum::body::to_bytes(second.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(&bytes[1..4], b"PNG");

    let ready = server
        .get_status(&id, RenderQuery::default())
        .await
        .unwrap();
    assert_eq!(ready["state"], "ready", "{ready}");
    assert_eq!(ready["revision"], 1);
    assert_eq!(ready["not_drawn"], serde_json::json!([]));
    // The picture is what every input covers, a little less than a stack.
    assert!(ready["width"]
        .as_u64()
        .is_some_and(|width| width > 100 && width <= WIDTH as u64));

    // The revision by number is the same picture, and so is the same file.
    let by_number = server
        .get_render(
            &id,
            RenderQuery {
                revision: Some(1),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(by_number.status(), StatusCode::OK);
}

/// A draft is rendered without being saved, and is named by its hash in
/// later requests. A draft that differs in its name alone is the picture
/// already rendered.
#[tokio::test(flavor = "multi_thread")]
async fn a_draft_is_rendered_and_named_by_its_hash() {
    let server = Server::new(Tools::None);
    let saved = document();
    let id = server.save(&saved);
    server.rendered(&id, PREVIEW);

    let post = |document: &Document| {
        routes::render_draft_route(
            State(server.state.clone()),
            RouteStacks(server.ctx.clone()),
            None,
            RoutePath((DatabaseId::from("test"), id.clone())),
            Json(DraftRender {
                document: serde_json::from_str(&document.to_json()).unwrap(),
                size: None,
                place: None,
            }),
        )
    };
    // The layers' opacity changes the picture.
    let mut edited = saved.clone();
    let layer = edited.layers()[0].id;
    edited.layer_mut(layer).unwrap().opacity = 0.5;
    let answer = post(&edited).await.unwrap();
    assert_eq!(answer.status(), StatusCode::ACCEPTED);
    let answer = body_json(answer).await;
    let draft = answer["data"]["draft"].as_str().unwrap().to_string();
    assert_eq!(draft.len(), 64);

    server.wait_idle_async().await;
    let query = || RenderQuery {
        draft: Some(draft.clone()),
        ..Default::default()
    };
    let image = server.get_render(&id, query()).await.unwrap();
    assert_eq!(image.status(), StatusCode::OK);
    let status = server.get_status(&id, query()).await.unwrap();
    assert_eq!(status["state"], "ready");
    assert!(status.get("revision").is_none(), "{status}");
    // The draft and the revision are two pictures; the store is one.
    let revision = server
        .get_status(&id, RenderQuery::default())
        .await
        .unwrap();
    assert_ne!(status["key"], revision["key"]);
    assert_eq!(server.stores(&id).len(), 1);
    // Posted again, it is ready at once.
    let again = post(&edited).await.unwrap();
    assert_eq!(again.status(), StatusCode::OK);
    assert_eq!(body_json(again).await["data"]["draft"], draft);
    // Nothing was saved.
    assert_eq!(
        server
            .documents()
            .record(&id)
            .unwrap()
            .unwrap()
            .revisions
            .len(),
        1
    );

    // A draft that only renames the picture is the picture rendered.
    let mut renamed = saved.clone();
    renamed.name = "Dumbbell".into();
    let answer = post(&renamed).await.unwrap();
    assert_eq!(answer.status(), StatusCode::OK);
    let renamed_draft = body_json(answer).await["data"]["draft"]
        .as_str()
        .unwrap()
        .to_string();
    let renamed_status = server
        .get_status(
            &id,
            RenderQuery {
                draft: Some(renamed_draft),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(renamed_status["key"], revision["key"]);
}

fn code(result: Result<Response, AppError>) -> StatusCode {
    use axum::response::IntoResponse;
    match result {
        Ok(response) => response.status(),
        Err(error) => error.into_response().status(),
    }
}

/// What the routes refuse: a picture, revision or draft that is not there
/// is not found; a picture whose stacks the server lacks is a conflict; a
/// request that makes no sense is a bad request.
#[tokio::test(flavor = "multi_thread")]
async fn requests_the_server_cannot_answer_are_refused() {
    let server = Server::new(Tools::None);
    let id = server.save(&document());
    let unknown = uuid::Uuid::new_v4().to_string();

    assert_eq!(
        code(server.get_render(&unknown, RenderQuery::default()).await),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        code(
            server
                .get_render(
                    &id,
                    RenderQuery {
                        revision: Some(9),
                        ..Default::default()
                    }
                )
                .await
        ),
        StatusCode::NOT_FOUND
    );
    // A draft the server never had, or no longer has.
    assert_eq!(
        code(
            server
                .get_render(
                    &id,
                    RenderQuery {
                        draft: Some("ab".repeat(32)),
                        ..Default::default()
                    }
                )
                .await
        ),
        StatusCode::NOT_FOUND
    );
    for bad in [
        RenderQuery {
            draft: Some("../../etc".into()),
            ..Default::default()
        },
        RenderQuery {
            revision: Some(1),
            draft: Some("ab".repeat(32)),
            ..Default::default()
        },
        RenderQuery {
            place: Some("nowhere".into()),
            ..Default::default()
        },
    ] {
        assert_eq!(
            code(server.get_render(&id, bad).await),
            StatusCode::BAD_REQUEST
        );
    }
    // An id that is not a document id reaches no folder.
    assert_eq!(
        code(server.get_render("../other", RenderQuery::default()).await),
        StatusCode::BAD_REQUEST
    );

    // A picture made from stack files of another computer.
    let from_files = server.save_with(&document(), Vec::new());
    assert_eq!(
        code(server.get_render(&from_files, RenderQuery::default()).await),
        StatusCode::CONFLICT
    );
    // A picture whose stack the server no longer has.
    let mut gone = server.fingerprints();
    gone[1].job_id = "c".repeat(64);
    gone[1].filter_name = "SII".into();
    let without_stack = server.save_with(&document(), gone);
    let refused = server
        .get_render(&without_stack, RenderQuery::default())
        .await
        .unwrap_err();
    assert!(
        refused.message().contains("SII stack"),
        "{}",
        refused.message()
    );
    assert_eq!(code(Err(refused)), StatusCode::CONFLICT);

    // An export of a draft is not kept in the project.
    let export = |request: ExportRequest| {
        routes::export_route(
            State(server.state.clone()),
            RouteStacks(server.ctx.clone()),
            None,
            RoutePath((DatabaseId::from("test"), id.clone())),
            Json(request),
        )
    };
    let draft = server
        .line()
        .keep_draft(&server.ctx.id, &id, picture::Draft::new(document()));
    assert_eq!(
        code(
            export(ExportRequest {
                format: ExportFormat::Fits,
                save_to_project: true,
                revision: None,
                draft: Some(draft.sha.clone()),
                place: None,
            })
            .await
        ),
        StatusCode::BAD_REQUEST
    );
    // An export nobody asked for has no file.
    let file = routes::export_file_route(
        State(server.state.clone()),
        RouteStacks(server.ctx.clone()),
        RoutePath((DatabaseId::from("test"), id.clone())),
        Query(ExportRequest {
            format: ExportFormat::Fits,
            save_to_project: false,
            revision: None,
            draft: None,
            place: None,
        }),
    )
    .await;
    assert_eq!(code(file), StatusCode::NOT_FOUND);
    assert!(server.line().is_idle(&server.ctx.id));
}

/// An export is asked for with a POST, answered 202 while it is made and
/// 200 once it is; kept in the project, it is listed with the revision it
/// came from, once.
#[tokio::test(flavor = "multi_thread")]
async fn an_export_is_kept_in_the_project_with_its_revision() {
    let server = Server::new(Tools::None);
    let id = server.save(&document());
    let request = || ExportRequest {
        format: ExportFormat::Tiff,
        save_to_project: true,
        revision: None,
        draft: None,
        place: None,
    };
    let export = || {
        routes::export_route(
            State(server.state.clone()),
            RouteStacks(server.ctx.clone()),
            None,
            RoutePath((DatabaseId::from("test"), id.clone())),
            Json(request()),
        )
    };
    let first = export().await.unwrap();
    assert_eq!(first.status(), StatusCode::ACCEPTED);
    let first = body_json(first).await;
    assert_eq!(first["data"]["state"], "generating");

    server.wait_idle_async().await;
    let done = export().await.unwrap();
    assert_eq!(done.status(), StatusCode::OK);
    assert_eq!(body_json(done).await["data"]["state"], "ready");
    server.wait_idle_async().await;

    let record = server.documents().record(&id).unwrap().unwrap();
    assert_eq!(record.exports.len(), 1, "{:?}", record.exports);
    let kept = &record.exports[0];
    assert_eq!(
        (kept.revision, kept.format.as_str(), kept.name.as_str()),
        (1, "tiff", "M 27.tif")
    );
    assert_eq!(kept.saved_by, "this computer");
    assert!(server.documents().has_file(&kept.sha256).unwrap());
    // The export's preview is the revision's.
    assert!(record.current().preview.is_some());

    // The file is served for download, and the status route answers.
    let file = routes::export_file_route(
        State(server.state.clone()),
        RouteStacks(server.ctx.clone()),
        RoutePath((DatabaseId::from("test"), id.clone())),
        Query(request()),
    )
    .await
    .unwrap();
    assert_eq!(file.status(), StatusCode::OK);
    assert_eq!(file.headers()["content-type"], "image/tiff");
    assert!(file.headers()["content-disposition"]
        .to_str()
        .unwrap()
        .contains("M 27.tif"));
    let status = routes::export_status_route(
        State(server.state.clone()),
        RouteStacks(server.ctx.clone()),
        None,
        RoutePath((DatabaseId::from("test"), id.clone())),
        Query(request()),
    )
    .await
    .unwrap();
    assert_eq!(status.status(), StatusCode::OK);
}

/// A place as a word, or as JSON, is read; every kind of place the
/// document model has is one the routes take.
#[test]
fn every_kind_of_place_is_read_from_a_request() {
    let id = uuid::Uuid::new_v4();
    let places = [
        Place::Input {
            channel: "ha".into(),
            after: Some(id),
        },
        Place::Layer {
            layer: id,
            alone: true,
        },
        Place::LayerEdit {
            layer: id,
            after: None,
        },
        Place::InputResult("ha".into()),
        Place::Mask(id),
        Place::LayerMask(id),
        Place::Combined,
        Place::Final,
    ];
    // A new kind of place fails to compile here until it is listed above.
    for place in &places {
        match place {
            Place::Input { .. }
            | Place::Layer { .. }
            | Place::LayerEdit { .. }
            | Place::InputResult(_)
            | Place::Mask(_)
            | Place::LayerMask(_)
            | Place::Combined
            | Place::Final => {}
        }
        let text = serde_json::to_string(place).unwrap();
        assert_eq!(&routes::parse_place(Some(&text)).unwrap(), place);
    }
    assert_eq!(routes::parse_place(None).unwrap(), Place::Final);
    assert_eq!(
        routes::parse_place(Some("combined")).unwrap(),
        Place::Combined
    );
    assert_eq!(routes::parse_place(Some(" final ")).unwrap(), Place::Final);
    assert!(routes::parse_place(Some("{\"finish\":\"not an id\"}")).is_err());
}

/// The server renders each kind of place `render_document` renders, and
/// reports the same refusal for one it refuses.
#[test]
fn the_server_renders_every_place_render_document_does() {
    use psf_studio_scene::render::{render_document, RenderDocument, ResultsBeside};
    let server = Server::new(Tools::None);
    let mut document = document();
    // A step on the picture, so there is a place after it.
    let curves =
        psf_studio_core::studio::StepRecord::new(psf_studio_core::studio::StepKind::Operation {
            operation: "Curves".to_string(),
            accepts: psf_studio_core::image_steps::Accepts::Display,
            settings: serde_json::json!({ "amount": 0.2 }),
        });
    let finish = curves.id;
    document.add_picture_step(curves);
    // As the server reads it: a step on the picture is held by a layer,
    // and the place after it is the stack up to that layer.
    let document = Document::from_json(&document.to_json()).unwrap();
    let after_curves = document.layer_of_adjustment(finish).unwrap();
    let layer = document.layers()[0].id;
    let linear = document.stage(StageKind::Linear).steps[0].id;
    let id = server.save(&document);
    server.rendered(&id, PREVIEW);
    let store = server.stores(&id).remove(0);
    let files = picture::StoredFiles {
        store: server.documents(),
        cache: server.document_cache(&id),
    };
    let places = [
        Place::Input {
            channel: "ha".into(),
            after: None,
        },
        Place::Input {
            channel: "ha".into(),
            after: Some(linear),
        },
        Place::Layer {
            layer,
            alone: false,
        },
        Place::Layer { layer, alone: true },
        Place::LayerEdit { layer, after: None },
        Place::InputResult("oiii".into()),
        Place::Mask(uuid::Uuid::new_v4()),
        Place::LayerMask(layer),
        Place::Combined,
        Place::Layer {
            layer: after_curves,
            alone: false,
        },
        // Refused: the step is the picture's, not one of this layer's own.
        Place::LayerEdit {
            layer,
            after: Some(finish),
        },
        Place::Final,
    ];
    for place in &places {
        let direct = render_document(
            &document,
            &store,
            &files,
            &ResultsBeside(store.clone()),
            place,
            &RenderDocument::default(),
        );
        let request = || Request {
            place: place.clone(),
            ..server.request(&id, PREVIEW, Priority::Interactive)
        };
        if matches!(server.ask(request()).unwrap(), Asked::Generating) {
            server.wait_idle();
        }
        let status = server.status(&id, &Wanted::Newest, PREVIEW, place);
        match direct {
            Ok(direct) => {
                assert_eq!(
                    status.state,
                    GenerationState::Ready,
                    "{place:?}: {status:?}"
                );
                assert_eq!(status.not_drawn, direct.not_drawn, "{place:?}");
                assert_eq!(status.width, Some(direct.image.width), "{place:?}");
            }
            Err(refusal) => {
                assert_eq!(status.state, GenerationState::Error, "{place:?}");
                assert_eq!(status.error.as_deref(), Some(refusal.as_str()), "{place:?}");
            }
        }
    }
}

/// A tool the server cannot run is left out and listed: a Linear tool is
/// left for the render to list as not run, and a tool after the Linear
/// stage is listed with the reason. The picture is rendered without them.
#[test]
fn a_tool_the_server_lacks_is_listed_as_not_drawn() {
    let server = Server::new(Tools::None);
    let mut document = document();
    document
        .insert_step(
            StageKind::Linear,
            usize::MAX,
            tool_step(serde_json::json!({ "provider": "nxt" })),
        )
        .unwrap();
    document.add_picture_step(tool_step(serde_json::json!({ "provider": "noise-model" })));
    let id = server.save(&document);

    let preview = server.rendered(&id, PREVIEW);

    let not_drawn = preview.sidecar.not_drawn.join("; ");
    assert!(not_drawn.contains("(not run)"), "{not_drawn}");
    assert!(not_drawn.contains("Noise reduction"), "{not_drawn}");
    let unavailable = preview.sidecar.tools_unavailable.join("; ");
    assert_eq!(preview.sidecar.tools_unavailable.len(), 2, "{unavailable}");
    assert!(unavailable.contains("Noise reduction"), "{unavailable}");
    let status = server.status(&id, &Wanted::Newest, PREVIEW, &Place::Final);
    assert_eq!(status.state, GenerationState::Ready);
    assert_eq!(status.not_drawn, preview.sidecar.not_drawn);
    assert_eq!(status.tools_unavailable, preview.sidecar.tools_unavailable);
    // No tool ran: there is no result beside the store.
    let store = server.stores(&id).remove(0);
    assert!(!psf_studio_scene::late_tools::folder(&store).exists());
}

/// A tool after one the server cannot run is not run either: its image
/// would be without the earlier tool's result, and its result would be
/// read as the step's once the earlier tool runs. Both are listed, the
/// later one with the tool it waits for, and the picture is rendered
/// without them.
#[test]
fn a_tool_after_one_the_server_lacks_is_not_run() {
    let server = Server::new(Tools::NoiseModel);
    let mut document = document();
    // The server has the noise tool, and not the star removal.
    for provider in ["sxt", "noise-model"] {
        document.add_picture_step(tool_step(serde_json::json!({ "provider": provider })));
    }
    let id = server.save(&document);

    let preview = server.rendered(&id, PREVIEW);

    let unavailable = &preview.sidecar.tools_unavailable;
    assert_eq!(unavailable.len(), 2, "{unavailable:?}");
    assert!(
        unavailable[0].starts_with("Star removal: "),
        "{unavailable:?}"
    );
    assert!(
        unavailable[1].starts_with("Noise reduction: Star removal runs before it"),
        "{unavailable:?}"
    );
    let not_drawn = preview.sidecar.not_drawn.join("; ");
    assert!(not_drawn.contains("Star removal (not run)"), "{not_drawn}");
    let status = server.status(&id, &Wanted::Newest, PREVIEW, &Place::Final);
    assert_eq!(status.state, GenerationState::Ready);
    assert_eq!(status.tools_unavailable, preview.sidecar.tools_unavailable);
    // The noise reduction did not run on the picture without the star
    // removal: no result is beside the store.
    let store = server.stores(&id).remove(0);
    let late = psf_studio_scene::late_tools::late_steps(&document, &store);
    assert_eq!(late.len(), 2);
    for step in &late {
        assert_eq!(
            psf_studio_scene::late_tools::found_result(&store, step),
            None,
            "{}",
            step.words
        );
    }
}

/// With the tool on the server, a tool step after the Linear stage runs on
/// the server's workers before the render, and its result is beside the
/// store under the step's identity.
#[test]
fn a_late_tool_runs_on_the_servers_workers() {
    let server = Server::new(Tools::NoiseModel);
    let mut document = document();
    let noise = tool_step(serde_json::json!({ "provider": "noise-model" }));
    let step = noise.id;
    document.add_picture_step(noise);
    let id = server.save(&document);

    let preview = server.rendered(&id, PREVIEW);

    assert_eq!(preview.sidecar.not_drawn, Vec::<String>::new());
    assert_eq!(preview.sidecar.tools_unavailable, Vec::<String>::new());
    let store = server.stores(&id).remove(0);
    let late = psf_studio_scene::late_tools::late_steps(&document, &store)
        .into_iter()
        .find(|late| late.id == step)
        .unwrap();
    assert!(psf_studio_scene::late_tools::result_path(&store, &late.identity).is_file());
    // The tool's image is not left beside its result.
    let left: Vec<String> = std::fs::read_dir(psf_studio_scene::late_tools::folder(&store))
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains("input") || name.contains("partial"))
        .collect();
    assert!(left.is_empty(), "{left:?}");

    // The picture without the tool is another picture.
    let mut without = document.clone();
    without.set_step_enabled(step, false);
    let other = server.save(&without);
    let plain = server.rendered(&other, PREVIEW);
    assert_ne!(
        std::fs::read(&plain.path).unwrap(),
        std::fs::read(&preview.path).unwrap()
    );
}

/// A change to a Background extraction gives the picture a new store, and
/// an input's tool before the background extraction is not run again: its
/// kept result is in the sources folder every store of the picture shares.
#[test]
fn a_background_change_runs_no_tool_whose_image_it_does_not_change() {
    let server = Server::new(Tools::NoiseModel);
    let mut document = document();
    // A noise reduction of H-alpha, before the background extraction.
    document
        .insert_step(
            StageKind::Linear,
            0,
            tool_step(serde_json::json!({ "provider": "noise-model" })).for_band("ha"),
        )
        .unwrap();
    let id = server.save(&document);
    server.rendered(&id, PREVIEW);
    let first_runs = server.tool_runs();
    assert!(first_runs >= 1, "the input's tool ran");
    let first = server.stores(&id);
    assert_eq!(first.len(), 1);

    let mut changed = document.clone();
    let background = changed
        .stage(StageKind::Linear)
        .steps
        .iter()
        .find(|step| step.kind.name() == psf_studio_core::studio::flow_operations::BACKGROUND)
        .unwrap()
        .clone();
    let psf_studio_core::studio::StepKind::Operation { mut settings, .. } = background.kind else {
        unreachable!()
    };
    settings["config"]["border_fraction"] = serde_json::json!(0.07);
    assert!(changed.set_step_settings(background.id, settings));
    server.rendered_draft(&id, changed);
    // A new store, prepared from the same sources folder: the input's tool
    // was read, not run.
    let stores = server.stores(&id);
    assert_eq!(stores.len(), 2);
    assert_eq!(
        picture::sources_of(&stores[0]),
        picture::sources_of(&stores[1])
    );
    assert_eq!(server.tool_runs(), first_runs, "the input's tool ran again");
}

/// A store's late tool results go to a new store of the same picture: a
/// result is named by everything its image depends on.
#[test]
fn a_new_store_links_the_late_results_of_the_others() {
    let folder = tempfile::tempdir().unwrap();
    let old = folder.path().join("old.pgtiles");
    let new = folder.path().join("new.pgtiles");
    let late = |store: &Path| psf_studio_scene::late_tools::folder(store);
    std::fs::create_dir_all(late(&old)).unwrap();
    std::fs::write(late(&old).join("abc.fits"), b"result").unwrap();
    std::fs::write(late(&old).join("abc.stars.fits"), b"stars").unwrap();
    std::fs::write(late(&old).join("def.input.fits"), b"image").unwrap();
    std::fs::create_dir_all(late(&new)).unwrap();
    std::fs::write(late(&new).join("ghi.fits"), b"its own").unwrap();
    picture::share_late_results(&new);
    let mut names: Vec<String> = std::fs::read_dir(late(&new))
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["abc.fits", "abc.stars.fits", "ghi.fits"]);
    assert_eq!(
        std::fs::read(late(&new).join("abc.fits")).unwrap(),
        b"result"
    );
    // Removing the old store's results leaves the new store's.
    std::fs::remove_dir_all(late(&old)).unwrap();
    assert_eq!(
        std::fs::read(late(&new).join("abc.fits")).unwrap(),
        b"result"
    );
}

fn key_of(document: &Document, output: Output, place: &Place) -> String {
    picture::artifact_key("channels:store", document, &[], &[], output, place)
}

/// Everything a rendered file depends on changes its name; what changes no
/// pixel does not.
#[test]
fn a_rendered_files_name_follows_what_it_is_made_from() {
    let document = document();
    let key = key_of(&document, PREVIEW, &Place::Final);
    assert_eq!(key.len(), 64);
    assert_eq!(key, key_of(&document, PREVIEW, &Place::Final));

    // The picture's name changes no pixel.
    let mut renamed = document.clone();
    renamed.name = "Another name".into();
    assert_eq!(key_of(&renamed, PREVIEW, &Place::Final), key);

    // The document does.
    let mut edited = document.clone();
    let layer = edited.layers()[0].id;
    edited.layer_mut(layer).unwrap().opacity = 0.5;
    assert_ne!(key_of(&edited, PREVIEW, &Place::Final), key);

    // The colors an export has change its file, and no preview.
    let export = Output::Export(ExportFormat::Tiff);
    let mut spaced = document.clone();
    spaced.set_output_space(seiza_compose::space::OutputSpace::Srgb);
    let mut meant = document.clone();
    meant.set_output_intent(seiza_compose::space::Intent::Perceptual);
    for changed in [&spaced, &meant] {
        assert_eq!(key_of(changed, PREVIEW, &Place::Final), key);
        assert_ne!(
            key_of(changed, export, &Place::Final),
            key_of(&document, export, &Place::Final)
        );
    }

    // The output and the place do.
    let large = key_of(
        &document,
        Output::Preview(PreviewSize::Large),
        &Place::Final,
    );
    let fits = key_of(&document, Output::Export(ExportFormat::Fits), &Place::Final);
    let float = key_of(
        &document,
        Output::Export(ExportFormat::Tiff32),
        &Place::Final,
    );
    let tiff = key_of(&document, Output::Export(ExportFormat::Tiff), &Place::Final);
    let combined = key_of(&document, PREVIEW, &Place::Combined);
    let all = [&key, &large, &fits, &float, &tiff, &combined];
    for (at, one) in all.iter().enumerate() {
        assert!(!all[..at].contains(one), "two outputs share a name");
    }

    // The store's key, a layer file, and a tool's result do.
    let other = |store: &str, files: &[(String, bool)], late: &[(String, bool)]| {
        picture::artifact_key(store, &document, files, late, PREVIEW, &Place::Final)
    };
    assert_ne!(other("channels:rebuilt", &[], &[]), key);
    let file = |present| [("ab".repeat(32), present)];
    assert_ne!(other("channels:store", &file(true), &[]), key);
    assert_ne!(
        other("channels:store", &file(true), &[]),
        other("channels:store", &file(false), &[])
    );
    let late = |present| [("identity".to_string(), present)];
    assert_ne!(other("channels:store", &[], &late(false)), key);
    assert_ne!(
        other("channels:store", &[], &late(true)),
        other("channels:store", &[], &late(false))
    );

    // A step of the Export stage changes an export, not a preview.
    let mut exported = document.clone();
    let step =
        psf_studio_core::studio::StepRecord::new(psf_studio_core::studio::StepKind::Operation {
            operation: "Export settings".to_string(),
            accepts: psf_studio_core::image_steps::Accepts::Display,
            settings: serde_json::json!({ "format": "tif" }),
        });
    if exported
        .insert_step(StageKind::Export, usize::MAX, step)
        .is_ok()
    {
        assert_eq!(key_of(&exported, PREVIEW, &Place::Final), key);
        assert_ne!(
            key_of(&exported, Output::Export(ExportFormat::Fits), &Place::Final),
            fits
        );
    }

    // Where a layer's file was on the computer that added it does not.
    use psf_studio_core::studio::{FileStamp, LayerFile};
    let with_file = |follows: Option<&str>, modified_nanos: u64| {
        let mut document = document.clone();
        document.add_file_layer(
            "Retouched",
            LayerFile {
                name: "Retouched.tif".into(),
                stamp: FileStamp {
                    bytes: 10,
                    modified_nanos,
                    sha256: "ab".repeat(32),
                },
                follows: follows.map(PathBuf::from),
                origin: None,
            },
        );
        document
    };
    // Each call makes a layer with its own id, so one document is edited.
    let here = with_file(Some("/Users/me/Retouched.tif"), 5);
    let mut there = here.clone();
    let layer = there
        .layers()
        .iter()
        .find(|layer| layer.source.file().is_some())
        .unwrap()
        .id;
    let mut moved = there
        .layer_mut(layer)
        .unwrap()
        .source
        .file()
        .unwrap()
        .clone();
    moved.follows = None;
    moved.stamp.modified_nanos = 0;
    there.layer_mut(layer).unwrap().source =
        psf_studio_core::studio::LayerSource::File { file: moved };
    assert_eq!(
        key_of(&here, PREVIEW, &Place::Final),
        key_of(&there, PREVIEW, &Place::Final)
    );
    assert_ne!(key_of(&here, PREVIEW, &Place::Final), key);
}

/// A store's name follows the stacks and the Linear steps: a stack built
/// again, or a Linear step changed, is another store; a step after the
/// Linear stage is the same store.
#[test]
fn a_stores_name_follows_the_stacks_and_the_linear_steps() {
    let mut server = Server::new(Tools::None);
    let document = document();
    let id = server.save(&document);
    let store_of = |server: &Server, wanted: &Wanted| {
        super::look(server.state.as_ref(), &server.ctx, &id, wanted)
            .unwrap()
            .plan
            .store
    };
    let store = store_of(&server, &Wanted::Newest);
    assert_eq!(store.extension().unwrap(), "pgtiles");
    assert_eq!(store.file_stem().unwrap().len(), 32);
    assert_eq!(store_of(&server, &Wanted::Newest), store);

    let draft = |document: Document| {
        Wanted::Draft(
            server
                .line()
                .keep_draft(&server.ctx.id, &id, picture::Draft::new(document)),
        )
    };
    // A layer's opacity is drawn from the same store.
    let mut blended = document.clone();
    let layer = blended.layers()[0].id;
    blended.layer_mut(layer).unwrap().opacity = 0.5;
    assert_eq!(store_of(&server, &draft(blended)), store);
    // A Linear step turned off is another store.
    let mut linear = document.clone();
    let background = linear
        .stage(StageKind::Linear)
        .steps
        .iter()
        .find(|step| step.kind.name() == psf_studio_core::studio::flow_operations::BACKGROUND)
        .unwrap()
        .id;
    linear.set_step_enabled(background, false);
    let other = draft(linear);
    assert_ne!(store_of(&server, &other), store);

    // The H-alpha stack is built again: the same job, a new revision.
    server.cards[0].artifact_revision = "rev-2".into();
    server.publish();
    let rebuilt = store_of(&server, &Wanted::Newest);
    assert_ne!(rebuilt, store);
    // Built again as another job, it is found by its filter.
    let moved = super::super::fits_path(&server.ctx.stack_root, &"d".repeat(64), 0);
    std::fs::create_dir_all(moved.parent().unwrap()).unwrap();
    std::fs::copy(
        super::super::fits_path(&server.ctx.stack_root, &server.cards[0].job_id, 0),
        &moved,
    )
    .unwrap();
    server.cards[0].job_id = "d".repeat(64);
    server.publish();
    let another_job = store_of(&server, &Wanted::Newest);
    assert_ne!(another_job, rebuilt);
    assert_ne!(another_job, store);
}

/// The document's settings for color calibration, changed to `settings`.
fn calibrated(mut document: Document, settings: serde_json::Value) -> Document {
    let step = document
        .stage(StageKind::Linear)
        .steps
        .iter()
        .find(|step| {
            step.kind.name() == psf_studio_core::studio::flow_operations::COLOR_CALIBRATION
        })
        .expect("a new picture has a Color calibration step")
        .id;
    assert!(document.set_step_settings(step, settings));
    document
}

/// A store calibrated through curves before they converted its colors is
/// prepared again, and the new store is current.
#[test]
fn a_store_in_the_cameras_colors_is_prepared_again() {
    let server = Server::new(Tools::None);
    let document = calibrated(
        document(),
        serde_json::json!({ "filters": "chroma", "sensor": "sony_imx571" }),
    );
    let id = server.save(&document);
    server.rendered(&id, PREVIEW);
    let store = server.stores(&id).remove(0);
    let ready = || {
        super::look(server.state.as_ref(), &server.ctx, &id, &Wanted::Newest)
            .unwrap()
            .readiness
            .store_key
            .is_some()
    };
    assert!(ready());

    // The record as it was written before the conversion.
    let path = psf_studio_core::prepare::prepared_record_path(&store);
    let mut record = psf_studio_core::prepare::read_prepared_record(&store).unwrap();
    record["calibration"] = serde_json::json!({ "status": "done", "gains": [1.1, 1.0, 0.9] });
    std::fs::write(&path, record.to_string()).unwrap();
    assert!(!ready());

    server.rendered(&id, PREVIEW);
    assert!(ready());
    assert_eq!(server.stores(&id), std::slice::from_ref(&store));
    let again = psf_studio_core::prepare::read_prepared_record(&store).unwrap();
    assert_ne!(again["calibration"]["status"], "done");
}

/// A picture of narrowband lines alone, calibrated through their filters,
/// is not given the store prepared before the server solved its stack.
#[test]
fn only_lines_to_calibrate_are_prepared_apart() {
    let asked =
        |settings| super::picture::calibrates_lines_alone(&calibrated(document(), settings));
    assert!(!asked(serde_json::json!({})));
    assert!(asked(
        serde_json::json!({ "narrowband_filters": "chroma_3nm" })
    ));
    assert!(!asked(
        serde_json::json!({ "narrowband_filters": "chroma_3nm", "enabled": false })
    ));
}

/// A rendered file is written beside its place and renamed, the file
/// before its record: a file with no record is not served.
#[test]
fn a_rendered_file_is_served_only_with_its_record() {
    use psf_studio_scene::render::Rendered;
    let folder = tempfile::tempdir().unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    let rendered = Rendered {
        image: seiza_compose::LinearImage {
            width: 8,
            height: 4,
            channels: 3,
            data: vec![0.25; 8 * 4 * 3],
        },
        peak: 1.0,
        gray: false,
        not_drawn: vec!["Noise reduction (not run)".into()],
        awaited: Vec::new(),
        kept: [0, 0, 8, 4],
    };
    let key = "ab".repeat(32);
    let path = picture::artifact_path(folder.path(), &id, &key, PREVIEW);
    let sidecar = picture::Sidecar {
        width: 8,
        height: 4,
        not_drawn: rendered.not_drawn.clone(),
        store_key: "channels:store".into(),
        ..Default::default()
    };
    super::render::write_artifact(
        &rendered,
        &path,
        PREVIEW,
        Document::new("M 31").proof(),
        &sidecar,
    )
    .unwrap();
    let found = picture::find_artifact(folder.path(), &id, &key, PREVIEW).unwrap();
    assert_eq!(found.sidecar, sidecar);
    let renders = path.parent().unwrap();
    assert!(Server::temporary_files(renders).is_empty());
    assert_eq!(std::fs::read_dir(renders).unwrap().count(), 2);

    // Without its record, as after a server stopped between the two
    // writes, the file is not served.
    std::fs::remove_file(picture::sidecar_path(&path)).unwrap();
    assert!(picture::find_artifact(folder.path(), &id, &key, PREVIEW).is_none());
    // A record that cannot be read is no record.
    std::fs::write(picture::sidecar_path(&path), b"{").unwrap();
    assert!(picture::find_artifact(folder.path(), &id, &key, PREVIEW).is_none());

    // A file that cannot be written leaves nothing.
    let export =
        picture::artifact_path(folder.path(), &id, &key, Output::Export(ExportFormat::Fits));
    std::fs::create_dir_all(&export).unwrap();
    assert!(super::render::write_artifact(
        &rendered,
        &export,
        Output::Export(ExportFormat::Fits),
        Document::new("M 31").proof(),
        &sidecar
    )
    .is_err());
    assert!(Server::temporary_files(renders).is_empty());
}

fn set_used(path: &Path, ago: Duration) {
    let when = SystemTime::now() - ago;
    let times = std::fs::FileTimes::new()
        .set_accessed(when)
        .set_modified(when);
    let file = if path.is_dir() {
        open_folder(path)
    } else {
        std::fs::File::options().write(true).open(path).unwrap()
    };
    file.set_times(times).unwrap();
}

/// A folder opened so its times can be set: Windows opens a folder only
/// with backup semantics, and sets its times only with write access.
fn open_folder(path: &Path) -> std::fs::File {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        std::fs::OpenOptions::new()
            .write(true)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)
            .unwrap()
    }
    #[cfg(not(windows))]
    {
        std::fs::File::open(path).unwrap()
    }
}

/// Writes what a store keeps in `folder` under `name`, last used `ago`.
fn fake_store(folder: &Path, name: &str, ago: Duration) -> PathBuf {
    std::fs::create_dir_all(folder).unwrap();
    let store = folder.join(format!("{name}.pgtiles"));
    std::fs::write(&store, vec![0_u8; 1000]).unwrap();
    std::fs::write(
        psf_studio_core::prepare::prepared_record_path(&store),
        b"{}",
    )
    .unwrap();
    for part in ["sources", "late"] {
        let part = store.with_extension(part);
        std::fs::create_dir_all(&part).unwrap();
        std::fs::write(part.join("result.fits"), vec![0_u8; 500]).unwrap();
    }
    set_used(&store, ago);
    store
}

fn fake_render(folder: &Path, name: &str, ago: Duration) -> PathBuf {
    let renders = folder.join(picture::RENDERS);
    std::fs::create_dir_all(&renders).unwrap();
    let path = renders.join(format!("{name}.png"));
    std::fs::write(&path, vec![0_u8; 300]).unwrap();
    std::fs::write(picture::sidecar_path(&path), b"{}").unwrap();
    set_used(&path, ago);
    path
}

const HOUR: Duration = Duration::from_secs(60 * 60);

/// Once a document has a new store, its other stores that no render has
/// read for an hour go, with their sources and tool results; rendered
/// files go after 30 days, and a deleted document's folder goes whole.
#[test]
fn the_sweep_removes_stores_and_renders_nothing_uses() {
    let cache = tempfile::tempdir().unwrap();
    let (kept_id, deleted_id) = (
        uuid::Uuid::new_v4().to_string(),
        uuid::Uuid::new_v4().to_string(),
    );
    let folder = picture::document_cache(cache.path(), &kept_id);
    let current = fake_store(&folder, "current", 3 * HOUR);
    let stale = fake_store(&folder, "stale", 2 * HOUR);
    let recent = fake_store(&folder, "recent", Duration::from_secs(60));
    let fresh_render = fake_render(&folder, "fresh", 24 * HOUR);
    let old_render = fake_render(&folder, "old", 31 * 24 * HOUR);
    let temporary = folder.join(picture::RENDERS).join(".half.1234.png");
    std::fs::write(&temporary, b"half").unwrap();
    set_used(&temporary, 2 * 24 * HOUR);
    // Sources a preparation is writing now have no store yet.
    let preparing = folder.join("preparing.sources");
    std::fs::create_dir_all(&preparing).unwrap();

    let removed = sweep::prune_document(
        &folder,
        Some(&current),
        SystemTime::now(),
        &Default::default(),
    );

    assert!(removed > 0);
    for part in sweep::store_group(&current) {
        assert!(part.exists(), "{} is the document's store", part.display());
    }
    for part in sweep::store_group(&recent) {
        assert!(part.exists(), "{} was read a minute ago", part.display());
    }
    for part in sweep::store_group(&stale) {
        assert!(!part.exists(), "{} is no longer used", part.display());
    }
    assert!(fresh_render.exists() && picture::sidecar_path(&fresh_render).exists());
    assert!(!old_render.exists() && !picture::sidecar_path(&old_render).exists());
    assert!(!temporary.exists());
    assert!(preparing.exists());

    // A deleted document's folder goes; a folder that is not a document's
    // is not the server's to remove.
    let deleted = picture::document_cache(cache.path(), &deleted_id);
    fake_store(&deleted, "store", Duration::ZERO);
    let other = cache.path().join(picture::FOLDER).join("notes");
    std::fs::create_dir_all(&other).unwrap();
    let live = std::collections::HashSet::from([kept_id.clone()]);
    assert_eq!(sweep::prune_deleted(cache.path(), &live), 1);
    assert!(!deleted.exists());
    assert!(folder.exists() && other.exists());

    sweep::forget(cache.path(), &kept_id);
    assert!(!folder.exists());
    // An id that is not a document's removes nothing.
    sweep::forget(cache.path(), "notes");
    sweep::forget(cache.path(), "../..");
    assert!(other.exists() && cache.path().exists());
}

/// The storage budget is offered every store and rendered file not used
/// in the last few minutes, least recently used first, each with what goes
/// with it.
#[test]
fn the_storage_budget_is_offered_what_was_not_used_lately() {
    let cache = tempfile::tempdir().unwrap();
    let folder = picture::document_cache(cache.path(), &uuid::Uuid::new_v4().to_string());
    let old_store = fake_store(&folder, "old", 5 * HOUR);
    let _in_use = fake_store(&folder, "in-use", Duration::from_secs(30));
    let older_render = fake_render(&folder, "older", 9 * HOUR);
    let _shown = fake_render(&folder, "shown", Duration::from_secs(30));

    let offered = sweep::candidates(
        cache.path(),
        SystemTime::now(),
        Duration::from_secs(15 * 60),
        &Default::default(),
    );

    assert_eq!(offered.len(), 2);
    assert_eq!(
        offered[0].paths,
        [older_render.clone(), picture::sidecar_path(&older_render)]
    );
    assert_eq!(offered[0].bytes, 302);
    assert_eq!(offered[1].paths, sweep::store_group(&old_store));
    assert_eq!(offered[1].bytes, 1000 + 2 + 500 + 500);
    assert!(offered[0].last_used < offered[1].last_used);
    assert!(sweep::candidates(
        &cache.path().join("no such folder"),
        SystemTime::now(),
        Duration::ZERO,
        &Default::default(),
    )
    .is_empty());
}

/// The row of the job that holds a request, when one does.
fn row(server: &Server) -> Option<super::StudioRow> {
    server.line().rows().into_iter().next()
}

/// Work a page shows waits for a person's work; Stop ends a preparation
/// that waits or runs, writes no store, and tells the request why it
/// ended.
#[test]
fn stop_ends_a_preparation_and_leaves_no_store() {
    let server = Server::new(Tools::None);
    let id = server.save(&document());
    let person = server.state.begin_named_interactive_job("a stack build");

    assert!(matches!(
        server
            .ask(server.request(&id, PREVIEW, Priority::Viewed))
            .unwrap(),
        Asked::Generating
    ));
    wait_until("the preparation waits for the person's work", || {
        row(&server).is_some_and(|row| row.waiting_for.as_deref() == Some("a stack build"))
    });
    let waiting = row(&server).unwrap();
    assert_eq!(waiting.work, super::Work::Prepare);
    assert_eq!(waiting.name, "M 27");
    assert_eq!(waiting.priority, Priority::Viewed);
    assert_eq!(
        server
            .status(&id, &Wanted::Newest, PREVIEW, &Place::Final)
            .state,
        GenerationState::Generating
    );

    // Stop is the stack line's: the job's id is all it takes.
    assert!(server
        .state
        .jobs
        .stack_previews
        .request_cancel(&waiting.job_id));
    server.wait_idle();
    drop(person);

    assert!(server.line().rows().is_empty());
    assert!(server.stores(&id).is_empty());
    assert!(Server::temporary_files(&server.document_cache(&id)).is_empty());
    let status = server.status(&id, &Wanted::Newest, PREVIEW, &Place::Final);
    assert_eq!(status.state, GenerationState::Error);
    assert_eq!(status.error.as_deref(), Some(super::prepare::STOPPED));
    assert!(!server
        .state
        .jobs
        .stack_previews
        .request_cancel(&waiting.job_id));

    // Asked for again, the picture is prepared and rendered.
    server.rendered(&id, PREVIEW);
    assert_eq!(server.stores(&id).len(), 1);
}

/// Stop ends a render that waits or runs and leaves no file; a person's
/// request for the same picture is then rendered.
#[test]
fn stop_ends_a_render_and_leaves_no_file() {
    let server = Server::new(Tools::None);
    let id = server.save(&document());
    // The store is prepared by an export, so the preview is a render alone.
    server.rendered(&id, Output::Export(ExportFormat::Fits));
    let renders = server.document_cache(&id).join(picture::RENDERS);
    let before = std::fs::read_dir(&renders).unwrap().count();
    let person = server.state.begin_named_interactive_job("a stack build");

    assert!(matches!(
        server
            .ask(server.request(&id, PREVIEW, Priority::Viewed))
            .unwrap(),
        Asked::Generating
    ));
    wait_until("the render waits for the person's work", || {
        row(&server).is_some_and(|row| row.waiting_for.is_some())
    });
    let waiting = row(&server).unwrap();
    assert_eq!(waiting.work, super::Work::Render);
    assert!(server
        .state
        .jobs
        .stack_previews
        .request_cancel(&waiting.job_id));
    server.wait_idle();
    drop(person);

    assert_eq!(std::fs::read_dir(&renders).unwrap().count(), before);
    assert!(Server::temporary_files(&renders).is_empty());
    let status = server.status(&id, &Wanted::Newest, PREVIEW, &Place::Final);
    assert_eq!(status.error.as_deref(), Some(super::prepare::STOPPED));

    server.rendered(&id, PREVIEW);
    assert_eq!(std::fs::read_dir(&renders).unwrap().count(), before + 2);
}

/// A render halted while it works ends with the reason and writes nothing.
#[test]
fn a_halted_render_writes_nothing() {
    use psf_studio_scene::render::{render_document, RenderDocument, ResultsBeside};
    let server = Server::new(Tools::None);
    let document = document();
    let id = server.save(&document);
    server.rendered(&id, Output::Export(ExportFormat::Fits));
    let store = server.stores(&id).remove(0);
    let halt = super::prepare::Halt {
        stop: psf_stacking::concurrency::Stop::new(),
        superseded: Default::default(),
        state: server.state.clone(),
    };
    halt.stop.request();
    assert!(halt.requested());
    assert_eq!(halt.reason(), super::prepare::STOPPED);
    let files = picture::StoredFiles {
        store: server.documents(),
        cache: server.document_cache(&id),
    };
    let rendered = render_document(
        &document,
        &store,
        &files,
        &ResultsBeside(store.clone()),
        &Place::Final,
        &RenderDocument {
            stop: Some(halt.signal()),
            ..Default::default()
        },
    );
    assert!(rendered.is_err());
}

/// A newer request for the same picture, output and place takes the turn
/// of an older one: the older request ends, with the reason, and the newer
/// one is rendered.
#[test]
fn a_newer_request_takes_an_older_ones_turn() {
    let server = Server::new(Tools::None);
    let saved = document();
    let id = server.save(&saved);
    server.rendered(&id, PREVIEW);
    let draft = |opacity: f32| {
        let mut document = saved.clone();
        let layer = document.layers()[0].id;
        document.layer_mut(layer).unwrap().opacity = opacity;
        Wanted::Draft(
            server
                .line()
                .keep_draft(&server.ctx.id, &id, picture::Draft::new(document)),
        )
    };
    let (first, second) = (draft(0.4), draft(0.6));
    let ask = |wanted: &Wanted| {
        server
            .ask(Request {
                wanted: wanted.clone(),
                ..server.request(&id, PREVIEW, Priority::Viewed)
            })
            .unwrap()
    };
    let person = server.state.begin_named_interactive_job("a stack build");

    assert!(matches!(ask(&first), Asked::Generating));
    wait_until("the first draft's render waits", || {
        row(&server).is_some_and(|row| row.waiting_for.is_some())
    });
    assert!(matches!(ask(&second), Asked::Generating));
    // The first draft's render ends, and the second waits in its place.
    wait_until("the replaced render has ended", || {
        let rows = server.line().rows();
        rows.len() == 1 && rows[0].stage == Stage::Queued
    });
    drop(person);
    server.wait_idle();

    let ended = server.status(&id, &first, PREVIEW, &Place::Final);
    assert_eq!(ended.state, GenerationState::Error);
    assert_eq!(ended.error.as_deref(), Some(super::prepare::REPLACED));
    let rendered = server.status(&id, &second, PREVIEW, &Place::Final);
    assert_eq!(rendered.state, GenerationState::Ready);
    // Another size of the same picture is another request, and both stay.
    let large = Output::Preview(PreviewSize::Large);
    server.rendered(&id, large);
    assert_eq!(
        server
            .status(&id, &Wanted::Newest, large, &Place::Final)
            .state,
        GenerationState::Ready
    );
    assert_eq!(
        server
            .status(&id, &Wanted::Newest, PREVIEW, &Place::Final)
            .state,
        GenerationState::Ready
    );
}

/// A picture waits while builds of its target's channels are queued or
/// running, as a color composition does, and is prepared once they end.
#[test]
fn a_picture_waits_for_its_targets_channel_builds() {
    let server = Server::new(Tools::None);
    let id = server.save(&document());
    let building = server
        .state
        .jobs
        .stack_previews
        .line
        .hold_key(super::super::channel_key(
            &server.ctx.id,
            ProjectId(1),
            StackTarget(7),
        ));

    assert!(matches!(
        server
            .ask(server.request(&id, PREVIEW, Priority::Interactive))
            .unwrap(),
        Asked::Generating
    ));
    wait_until("the picture waits for the channel builds", || {
        row(&server).is_some_and(|row| row.stage == Stage::WaitingForChannels)
    });
    assert_eq!(
        server
            .status(&id, &Wanted::Newest, PREVIEW, &Place::Final)
            .stage,
        Some("waiting_for_channels")
    );
    assert!(server.stores(&id).is_empty());

    drop(building);
    server.wait_idle();
    assert_eq!(
        server
            .status(&id, &Wanted::Newest, PREVIEW, &Place::Final)
            .state,
        GenerationState::Ready
    );
}

/// After a project's stacks change, the pictures the server rendered
/// before are rendered again as background work; one never rendered here
/// is left until a page shows it.
#[test]
fn pictures_rendered_before_are_rendered_again_after_the_stacks_change() {
    let mut server = Server::new(Tools::None);
    let shown = server.save(&document());
    let never = server.save(&document());
    let first = server.rendered(&shown, PREVIEW);

    server.cards[1].artifact_revision = "rev-2".into();
    server.publish();
    super::after_stacks_changed(&server.state, &server.ctx.stack_catalog(), ProjectId(1));

    let rows = server.line().rows();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].document_id, shown);
    assert_eq!(rows[0].priority, Priority::Background);
    server.wait_idle();
    let again = server.rendered(&shown, PREVIEW);
    assert_ne!(again.key, first.key);
    assert_ne!(again.sidecar.store_key, first.sidecar.store_key);
    assert!(server.stores(&never).is_empty());
    // The store of the stacks before stays while it was read within the
    // hour; the sweep takes it later.
    assert_eq!(server.stores(&shown).len(), 2);
}

/// Deleting a document removes what the server prepared and rendered of
/// it.
#[tokio::test(flavor = "multi_thread")]
async fn deleting_a_document_removes_what_the_server_made_of_it() {
    let server = Server::new(Tools::None);
    let id = server.save(&document());
    let first = server
        .get_render(&id, RenderQuery::default())
        .await
        .unwrap();
    assert_eq!(first.status(), StatusCode::ACCEPTED);
    server.wait_idle_async().await;
    assert!(server.document_cache(&id).is_dir());

    // What the delete route does: remove the picture, then what the server
    // prepared and rendered of it.
    assert!(server.documents().delete(&id, 1).unwrap());
    super::sweep::forget(&server.ctx.cache_dir_path, &id);

    assert!(!server.document_cache(&id).exists());
    assert_eq!(
        code(server.get_render(&id, RenderQuery::default()).await),
        StatusCode::NOT_FOUND
    );
}

/// A server whose target has the stack files of `folder` as its channel
/// stacks, one per channel, each with its channel in its FILTER header or
/// its name; the channels; and how many files there are. The files are
/// copied into the server's temporary stack store.
fn server_of_real_stacks(folder: &Path) -> (Server, Vec<StackColorRole>, usize) {
    let mut server = Server::new(Tools::None);
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "fits")
        })
        .collect();
    files.sort();
    let mut roles = Vec::new();
    server.cards.clear();
    for (at, file) in files.iter().enumerate() {
        let role = psf_studio_core::prepare::channel_of_file(file).unwrap();
        let fill = (b'a' + at as u8) as char;
        // A filter name PSF Guard reads as the channel.
        let filter = match role {
            StackColorRole::Red => "R",
            StackColorRole::Green => "G",
            StackColorRole::Blue => "B",
            StackColorRole::Luminance => "L",
            StackColorRole::Ha => "Ha",
            StackColorRole::Oiii => "OIII",
            StackColorRole::Sii => "SII",
        };
        let mut card = stack(&server.ctx.stack_root, filter, fill, 1.0);
        std::fs::copy(
            file,
            super::super::fits_path(&server.ctx.stack_root, &card.job_id, 0),
        )
        .unwrap();
        let header = seiza_image_io::read_header(file).unwrap();
        let axis = |key: &str| {
            header
                .cards
                .iter()
                .find(|(name, _)| name == key)
                .and_then(|(_, value)| value.as_i64())
                .unwrap() as usize
        };
        card.group.sky_orientation = Some(StackSkyOrientation::source_frame(
            axis("NAXIS1"),
            axis("NAXIS2"),
            "test",
        ));
        card.group.reference_image_id = None;
        server.cards.push(card);
        roles.push(role);
    }
    server.publish();
    (server, roles, files.len())
}

/// Prepares and renders a picture from real channel stacks, and prints how
/// long each step took and how large the store is. Not run by default:
/// set `PSF_GUARD_STUDIO_RENDER_STACKS` to a folder of stack files, one per
/// channel, each with its channel in its FILTER header or its name, and
/// optionally `PSF_GUARD_STUDIO_RENDER_DOCUMENT` to a Studio document for
/// them. The files are copied into a temporary stack store; nothing else
/// is read or written.
#[test]
#[ignore = "needs real stacks: set PSF_GUARD_STUDIO_RENDER_STACKS"]
fn a_real_picture_is_prepared_and_rendered() {
    let Some(folder) = std::env::var_os("PSF_GUARD_STUDIO_RENDER_STACKS") else {
        return;
    };
    let (server, roles, files) = server_of_real_stacks(Path::new(&folder));
    let document = match std::env::var_os("PSF_GUARD_STUDIO_RENDER_DOCUMENT") {
        Some(path) => Document::from_json(&std::fs::read_to_string(path).unwrap()).unwrap(),
        None => psf_studio_core::prepare::new_document("Real picture", &roles).unwrap(),
    };
    let id = server.save(&document);

    let started = Instant::now();
    let export = server.rendered(&id, Output::Export(ExportFormat::Fits));
    let first = started.elapsed();
    let store = server.stores(&id).remove(0);
    let store_bytes: u64 = sweep::store_group(&store)
        .iter()
        .map(|path| psf_stacking::hosted::tree_bytes(path))
        .sum();
    let started = Instant::now();
    let preview = server.rendered(&id, PREVIEW);
    let render = started.elapsed();
    println!(
        "picture: {} x {} from {} stacks",
        export.sidecar.width, export.sidecar.height, files
    );
    println!(
        "prepare and first render (FITS export): {:.1} s",
        first.as_secs_f64()
    );
    println!(
        "render from the prepared store (preview): {:.1} s",
        render.as_secs_f64()
    );
    println!(
        "prepare alone, about: {:.1} s",
        (first.saturating_sub(render)).as_secs_f64()
    );
    println!(
        "store with its record, sources and tool results: {:.2} GB",
        store_bytes as f64 / (1u64 << 30) as f64
    );
    println!(
        "export: {:.1} MB, preview: {:.1} KB",
        std::fs::metadata(&export.path).unwrap().len() as f64 / (1 << 20) as f64,
        std::fs::metadata(&preview.path).unwrap().len() as f64 / 1024.0
    );
    println!("not drawn: {:?}", export.sidecar.not_drawn);
    println!("tools unavailable: {:?}", export.sidecar.tools_unavailable);
    if let Some(keep) = std::env::var_os("PSF_GUARD_STUDIO_RENDER_KEEP_PREVIEW") {
        std::fs::copy(&preview.path, keep).unwrap();
    }
}

// The server's render of a document with everything a picture can hold,
// against `render_document`, bit for bit.
mod parity_tests;

// Which request takes whose turn, what the sweep and the storage budget
// leave alone, and what an export kept in the project answers.
mod line_tests;
