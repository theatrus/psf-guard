//! Which request takes whose turn, what the sweep and the storage budget
//! leave alone, and what an export kept in the project answers.

use super::*;

/// A draft of `saved` with its first layer at `opacity`, kept by the
/// server as a posted draft is.
fn draft_of(server: &Server, id: &str, saved: &Document, opacity: f32) -> Wanted {
    let mut document = saved.clone();
    let layer = document.layers()[0].id;
    document.layer_mut(layer).unwrap().opacity = opacity;
    Wanted::Draft(
        server
            .line()
            .keep_draft(&server.ctx.id, id, picture::Draft::new(document)),
    )
}

/// A person's render of a draft goes on when the server renders the saved
/// picture again in the background, or a page shows it: both are rendered.
#[test]
fn a_background_render_of_the_revision_leaves_a_persons_draft_render() {
    let server = Server::new(Tools::None);
    let saved = document();
    let id = server.save(&saved);
    // The store is prepared by an export, so each preview is a render alone.
    server.rendered(&id, Output::Export(ExportFormat::Fits));
    let draft = draft_of(&server, &id, &saved, 0.4);

    assert!(matches!(
        server
            .ask(Request {
                wanted: draft.clone(),
                ..server.request(&id, PREVIEW, Priority::Interactive)
            })
            .unwrap(),
        Asked::Generating
    ));
    // What `after_stacks_changed` asks for, then what the pictures list does.
    for priority in [Priority::Background, Priority::Viewed] {
        assert!(matches!(
            server.ask(server.request(&id, PREVIEW, priority)).unwrap(),
            Asked::Generating
        ));
    }
    server.wait_idle();

    let of_draft = server.status(&id, &draft, PREVIEW, &Place::Final);
    assert_eq!(
        of_draft.state,
        GenerationState::Ready,
        "{:?}",
        of_draft.error
    );
    let of_revision = server.status(&id, &Wanted::Newest, PREVIEW, &Place::Final);
    assert_eq!(of_revision.state, GenerationState::Ready);
}

/// A person's edits do not end the render a page shows of the saved
/// picture: the page's render waits for the person's, and is rendered.
#[test]
fn a_persons_drafts_leave_the_render_a_page_shows() {
    let server = Server::new(Tools::None);
    let saved = document();
    let id = server.save(&saved);
    server.rendered(&id, Output::Export(ExportFormat::Fits));
    let person = server.state.begin_named_interactive_job("a stack build");

    assert!(matches!(
        server
            .ask(server.request(&id, PREVIEW, Priority::Viewed))
            .unwrap(),
        Asked::Generating
    ));
    wait_until("the page's render waits for the person's work", || {
        server
            .line()
            .rows()
            .iter()
            .any(|row| row.waiting_for.is_some())
    });
    for opacity in [0.3, 0.6] {
        let draft = draft_of(&server, &id, &saved, opacity);
        server
            .ask(Request {
                wanted: draft,
                ..server.request(&id, PREVIEW, Priority::Interactive)
            })
            .unwrap();
    }
    drop(person);
    server.wait_idle();

    let shown = server.status(&id, &Wanted::Newest, PREVIEW, &Place::Final);
    assert_eq!(shown.state, GenerationState::Ready, "{:?}", shown.error);
    let last = draft_of(&server, &id, &saved, 0.6);
    assert_eq!(
        server.status(&id, &last, PREVIEW, &Place::Final).state,
        GenerationState::Ready
    );
}

fn export_request(revision: Option<u32>, save_to_project: bool) -> ExportRequest {
    ExportRequest {
        format: ExportFormat::Tiff,
        save_to_project,
        revision,
        draft: None,
        place: None,
    }
}

async fn post_export(server: &Server, id: &str, request: ExportRequest) -> Response {
    routes::export_route(
        State(server.state.clone()),
        RouteCatalog(server.ctx.clone()),
        None,
        RoutePath(("test".to_string(), id.to_string())),
        Json(request),
    )
    .await
    .unwrap()
}

/// An export that is in the cache and asked to be kept in the project is
/// answered 202 until the project has it.
#[tokio::test(flavor = "multi_thread")]
async fn an_export_to_keep_is_ready_once_the_project_has_it() {
    let server = Server::new(Tools::None);
    let id = server.save(&document());
    post_export(&server, &id, export_request(None, false)).await;
    server.wait_idle_async().await;
    let rendered = post_export(&server, &id, export_request(None, false)).await;
    assert_eq!(rendered.status(), StatusCode::OK);

    let asked = post_export(&server, &id, export_request(None, true)).await;
    assert_eq!(asked.status(), StatusCode::ACCEPTED);
    server.wait_idle_async().await;
    let kept = post_export(&server, &id, export_request(None, true)).await;
    assert_eq!(kept.status(), StatusCode::OK);
    let record = server.documents().record(&id).unwrap().unwrap();
    assert_eq!(record.exports.len(), 1);
}

/// Two revisions with the same pixels share one rendered file; an export
/// kept for one of them is not kept for the other until that is asked.
#[tokio::test(flavor = "multi_thread")]
async fn an_export_is_kept_for_each_revision_that_asks() {
    let server = Server::new(Tools::None);
    let saved = document();
    let id = server.save(&saved);
    // A revision that only renames the picture has the same pixels.
    let mut renamed = saved.clone();
    renamed.name = "Dumbbell".into();
    let save: psf_guard_studio_pictures::studio_documents::Save =
        serde_json::from_value(serde_json::json!({
            "base_revision": 1,
            "document": serde_json::from_str::<serde_json::Value>(&renamed.to_json()).unwrap(),
        }))
        .unwrap();
    assert!(matches!(
        server.documents().save(&id, save, "tester", 2_000).unwrap(),
        Some(Saved::Saved(_))
    ));

    for revision in [1, 2] {
        let asked = post_export(&server, &id, export_request(Some(revision), true)).await;
        assert_eq!(asked.status(), StatusCode::ACCEPTED, "revision {revision}");
        server.wait_idle_async().await;
        let kept = post_export(&server, &id, export_request(Some(revision), true)).await;
        assert_eq!(kept.status(), StatusCode::OK);
    }
    let record = server.documents().record(&id).unwrap().unwrap();
    let revisions: Vec<u32> = record
        .exports
        .iter()
        .map(|export| export.revision)
        .collect();
    assert_eq!(revisions, [1, 2]);
    assert_eq!(record.exports[0].sha256, record.exports[1].sha256);
}

/// Only an account that may write Studio documents has its request run as
/// a person's work; a reader's request is work a page shows.
#[tokio::test(flavor = "multi_thread")]
async fn a_readers_request_is_never_a_persons_work() {
    use psf_guard_api::access::RequestAccess;
    let server = Server::new(Tools::None);
    let id = server.save(&document());
    // The picture waits, so its row can be read.
    let building = server
        .state
        .jobs
        .stack_previews
        .line
        .hold_key(super::super::super::channel_key(&server.ctx.id, 1, 7));
    let ask = |studio_writes: bool| {
        routes::render_route(
            State(server.state.clone()),
            RouteCatalog(server.ctx.clone()),
            Some(axum::extract::Extension(RequestAccess {
                role: psf_guard_core::auth_registry::AccessRole::ReadOnly,
                username: Some("reader".into()),
                api_token: false,
                scope: Default::default(),
                studio_writes,
            })),
            RoutePath(("test".to_string(), id.clone())),
            Query(RenderQuery {
                priority: Some(routes::AskedPriority::Interactive),
                ..Default::default()
            }),
        )
    };
    assert_eq!(ask(false).await.unwrap().status(), StatusCode::ACCEPTED);
    assert_eq!(row(&server).unwrap().priority, Priority::Viewed);
    assert_eq!(ask(true).await.unwrap().status(), StatusCode::ACCEPTED);
    assert_eq!(row(&server).unwrap().priority, Priority::Interactive);
    drop(building);
    server.wait_idle_async().await;
}

/// `saved` with Seiza's noise tool after the Linear stage: a picture the
/// server prepares by running the tool.
fn with_noise_tool(saved: &Document) -> Document {
    let mut document = saved.clone();
    document.add_picture_step(tool_step(serde_json::json!({ "provider": "noise-model" })));
    document
}

fn keep(server: &Server, id: &str, document: Document) -> Wanted {
    // Read as a posted draft is.
    let document = Document::from_json(&document.to_json()).unwrap();
    Wanted::Draft(
        server
            .line()
            .keep_draft(&server.ctx.id, id, picture::Draft::new(document)),
    )
}

fn viewed(server: &Server, id: &str, wanted: &Wanted) -> Request {
    Request {
        wanted: wanted.clone(),
        ..server.request(id, PREVIEW, Priority::Viewed)
    }
}

fn error_of(server: &Server, id: &str, wanted: &Wanted) -> Option<String> {
    server.status(id, wanted, PREVIEW, &Place::Final).error
}

/// A newer draft that is prepared already takes the turn of an older one
/// that waits to be prepared: the older one leaves the preparing job, and
/// no tool runs for it.
#[test]
fn a_newer_prepared_request_takes_the_turn_of_one_being_prepared() {
    let server = Server::new(Tools::NoiseModel);
    let saved = document();
    let id = server.save(&saved);
    server.rendered(&id, Output::Export(ExportFormat::Fits));
    let needs_a_tool = keep(&server, &id, with_noise_tool(&saved));
    let prepared = draft_of(&server, &id, &saved, 0.4);
    // No preparation starts while a build of the target's channels waits.
    let building = server
        .state
        .jobs
        .stack_previews
        .line
        .hold_key(super::super::super::channel_key(&server.ctx.id, 1, 7));

    server.ask(viewed(&server, &id, &needs_a_tool)).unwrap();
    assert_eq!(server.line().rows().len(), 1);
    server.ask(viewed(&server, &id, &prepared)).unwrap();

    assert_eq!(
        error_of(&server, &id, &needs_a_tool).as_deref(),
        Some(super::super::prepare::REPLACED)
    );
    drop(building);
    server.wait_idle();
    assert_eq!(
        server.status(&id, &prepared, PREVIEW, &Place::Final).state,
        GenerationState::Ready
    );
    assert_eq!(
        server
            .status(&id, &needs_a_tool, PREVIEW, &Place::Final)
            .state,
        GenerationState::Error
    );
    // The tool did not run for the replaced draft.
    let store = server.stores(&id).remove(0);
    assert!(!psf_studio_scene::late_tools::folder(&store).exists());
}

/// A request that reaches the render job after a newer one of its slot,
/// because its picture took longer to prepare, ends as replaced and leaves
/// the newer one rendering.
#[test]
fn a_late_request_does_not_take_a_newer_ones_turn() {
    let server = Server::new(Tools::None);
    let saved = document();
    let id = server.save(&saved);
    server.rendered(&id, Output::Export(ExportFormat::Fits));
    let (older, newer) = (
        draft_of(&server, &id, &saved, 0.3),
        draft_of(&server, &id, &saved, 0.6),
    );
    let ask_of = |wanted: &Wanted| {
        let request = viewed(&server, &id, wanted);
        let looked = super::super::look(server.state.as_ref(), &server.ctx, &id, wanted).unwrap();
        server.line().new_ask(
            &(Arc::clone(&server.ctx)
                as Arc<dyn crate::server::stack_preview::catalog::StackCatalog>),
            &looked,
            request,
        )
    };
    let (first, second) = (ask_of(&older), ask_of(&newer));
    assert!(second.replaces(&first) && !first.replaces(&second));
    let person = server.state.begin_named_interactive_job("a stack build");

    server.line().queue_render(&server.state, second);
    wait_until("the newer draft's render waits", || {
        row(&server).is_some_and(|row| row.waiting_for.is_some())
    });
    server.line().queue_render(&server.state, first);

    assert_eq!(
        error_of(&server, &id, &older).as_deref(),
        Some(super::super::prepare::REPLACED)
    );
    drop(person);
    server.wait_idle();
    assert_eq!(
        server.status(&id, &newer, PREVIEW, &Place::Final).state,
        GenerationState::Ready
    );
}

/// A less urgent request does not take the turn of a more urgent one of
/// its slot: a page's request for the newest revision waits beside a
/// person's for an earlier one, and both are rendered.
#[test]
fn a_page_does_not_take_a_persons_turn() {
    let server = Server::new(Tools::None);
    let saved = document();
    let id = server.save(&saved);
    let mut changed = saved.clone();
    let layer = changed.layers()[0].id;
    changed.layer_mut(layer).unwrap().opacity = 0.5;
    let save: psf_guard_studio_pictures::studio_documents::Save =
        serde_json::from_value(serde_json::json!({
            "base_revision": 1,
            "document": serde_json::from_str::<serde_json::Value>(&changed.to_json()).unwrap(),
        }))
        .unwrap();
    server.documents().save(&id, save, "tester", 2_000).unwrap();
    server.rendered(&id, Output::Export(ExportFormat::Fits));

    let earlier = Wanted::Revision(1);
    server
        .ask(Request {
            wanted: earlier.clone(),
            ..server.request(&id, PREVIEW, Priority::Interactive)
        })
        .unwrap();
    server
        .ask(server.request(&id, PREVIEW, Priority::Background))
        .unwrap();
    server.wait_idle();

    for wanted in [earlier, Wanted::Newest] {
        let status = server.status(&id, &wanted, PREVIEW, &Place::Final);
        assert_eq!(status.state, GenerationState::Ready, "{:?}", status.error);
    }
}

/// A draft asked for again while its render is ending, because a newer
/// draft replaced it, is rendered: the request waits for a new turn and
/// does not end with the render it repeats.
#[test]
fn a_request_repeated_while_its_render_ends_is_rendered() {
    let server = Server::new(Tools::None);
    let saved = document();
    let id = server.save(&saved);
    server.rendered(&id, Output::Export(ExportFormat::Fits));
    let (first, second) = (
        draft_of(&server, &id, &saved, 0.3),
        draft_of(&server, &id, &saved, 0.6),
    );
    let person = server.state.begin_named_interactive_job("a stack build");

    server.ask(viewed(&server, &id, &first)).unwrap();
    wait_until("the first draft's render waits", || {
        row(&server).is_some_and(|row| row.waiting_for.is_some())
    });
    // An edit, then its undo, before the render sees that it was replaced.
    server.ask(viewed(&server, &id, &second)).unwrap();
    server.ask(viewed(&server, &id, &first)).unwrap();
    drop(person);
    server.wait_idle();

    let undone = server.status(&id, &first, PREVIEW, &Place::Final);
    assert_eq!(undone.state, GenerationState::Ready, "{:?}", undone.error);
    assert_eq!(
        error_of(&server, &id, &second).as_deref(),
        Some(super::super::prepare::REPLACED)
    );
}

/// The same in the preparing job: a draft asked for again while its
/// preparation is ending is prepared and rendered.
#[test]
fn a_request_repeated_while_its_preparation_ends_is_rendered() {
    let server = Server::new(Tools::NoiseModel);
    let saved = document();
    let id = server.save(&saved);
    server.rendered(&id, Output::Export(ExportFormat::Fits));
    let with_tool = with_noise_tool(&saved);
    let first = keep(&server, &id, with_tool.clone());
    let mut other = with_tool;
    let layer = other.layers()[0].id;
    other.layer_mut(layer).unwrap().opacity = 0.5;
    let second = keep(&server, &id, other);
    let person = server.state.begin_named_interactive_job("a stack build");

    server.ask(viewed(&server, &id, &first)).unwrap();
    wait_until("the first draft's preparation waits", || {
        row(&server).is_some_and(|row| row.waiting_for.is_some())
    });
    server.ask(viewed(&server, &id, &second)).unwrap();
    server.ask(viewed(&server, &id, &first)).unwrap();
    drop(person);
    server.wait_idle();

    let undone = server.status(&id, &first, PREVIEW, &Place::Final);
    assert_eq!(undone.state, GenerationState::Ready, "{:?}", undone.error);
    assert_eq!(
        error_of(&server, &id, &second).as_deref(),
        Some(super::super::prepare::REPLACED)
    );
}

/// A picture asked for again right after Stop is prepared: the request
/// does not end with the preparation that was stopped, and its job keeps
/// a row.
#[test]
fn a_request_made_after_stop_is_prepared() {
    let server = Server::new(Tools::None);
    let id = server.save(&document());
    let person = server.state.begin_named_interactive_job("a stack build");

    server
        .ask(server.request(&id, PREVIEW, Priority::Viewed))
        .unwrap();
    wait_until("the preparation waits for the person's work", || {
        row(&server).is_some_and(|row| row.waiting_for.is_some())
    });
    let job_id = row(&server).unwrap().job_id;
    assert!(server.state.jobs.stack_previews.request_cancel(&job_id));
    server
        .ask(server.request(&id, PREVIEW, Priority::Viewed))
        .unwrap();
    // The request has a row from the moment it is made until it is
    // answered.
    assert!(row(&server).is_some());
    assert_eq!(
        server
            .status(&id, &Wanted::Newest, PREVIEW, &Place::Final)
            .state,
        GenerationState::Generating
    );
    drop(person);
    server.wait_idle();

    let status = server.status(&id, &Wanted::Newest, PREVIEW, &Place::Final);
    assert_eq!(status.state, GenerationState::Ready, "{:?}", status.error);
}

/// A Stop that arrives after a preparation's last tool returned still ends
/// its requests; a failure's text stays with the accounts that manage the
/// server.
#[test]
fn what_becomes_of_a_preparations_requests() {
    use super::super::prepare::{next_of, Next, REPLACED, STOPPED};
    use super::super::Ended;
    assert_eq!(next_of(Ok(()), false), Next::Render);
    assert_eq!(next_of(Ok(()), true), Next::End(Ended::said(STOPPED)));
    assert_eq!(
        next_of(Err(REPLACED.to_string()), false),
        Next::End(Ended::said(REPLACED))
    );
    let Next::End(failed) = next_of(Err("reading /srv/stacks/ha.fits: denied".into()), false)
    else {
        panic!("a failure ends the requests");
    };
    assert!(failed.told_to(true).contains("/srv/stacks/ha.fits"));
    let plain = failed.told_to(false);
    assert!(!plain.contains("/srv"), "{plain}");
    assert!(plain.contains("could not prepare"), "{plain}");
    // The server's own words are for everyone.
    assert_eq!(Ended::said(STOPPED).told_to(false), STOPPED);
}

/// The sweep and the storage budget leave the store a request waits for,
/// in either job, however long ago a render read it.
#[test]
fn a_store_a_request_waits_for_is_in_use() {
    let server = Server::new(Tools::None);
    let id = server.save(&document());
    assert!(server.line().stores_in_use().is_empty());
    let person = server.state.begin_named_interactive_job("a stack build");

    // Not prepared: the request waits in the preparing job.
    server
        .ask(server.request(&id, PREVIEW, Priority::Viewed))
        .unwrap();
    let planned = super::super::look(server.state.as_ref(), &server.ctx, &id, &Wanted::Newest)
        .unwrap()
        .plan
        .store;
    assert!(server.line().stores_in_use().contains(&planned));
    drop(person);
    server.wait_idle();
    assert!(server.line().stores_in_use().is_empty());
    assert_eq!(server.stores(&id), std::slice::from_ref(&planned));

    // Prepared: the request waits in the render job, behind a person's
    // long build, and the store was last read hours ago.
    let person = server.state.begin_named_interactive_job("a stack build");
    server
        .ask(server.request(&id, Output::Preview(PreviewSize::Large), Priority::Viewed))
        .unwrap();
    set_used(&planned, 5 * HOUR);
    let in_use = server.line().stores_in_use();
    assert!(in_use.contains(&planned));
    let offered = sweep::candidates(
        &server.ctx.cache_dir_path,
        SystemTime::now(),
        Duration::from_secs(15 * 60),
        &in_use,
    );
    assert!(
        offered
            .iter()
            .all(|cullable| !cullable.paths.contains(&planned)),
        "the storage budget was offered a store in use"
    );
    let folder = server.document_cache(&id);
    sweep::prune_document(
        &folder,
        Some(&folder.join("another.pgtiles")),
        SystemTime::now(),
        &in_use,
    );
    assert!(planned.exists());
    drop(person);
    server.wait_idle();
    assert_eq!(
        server
            .status(
                &id,
                &Wanted::Newest,
                Output::Preview(PreviewSize::Large),
                &Place::Final
            )
            .state,
        GenerationState::Ready
    );
}

/// A store in use stays with its sources, its tool results and its
/// document's layer files; without the mark they go.
#[test]
fn the_sweep_and_the_budget_leave_a_store_in_use() {
    let cache = tempfile::tempdir().unwrap();
    let folder = picture::document_cache(cache.path(), &uuid::Uuid::new_v4().to_string());
    let current = fake_store(&folder, "current", 3 * HOUR);
    let rendering = fake_store(&folder, "rendering", 3 * HOUR);
    // Sources a long preparation wrote two days ago, with no store yet.
    let preparing = folder.join("preparing.sources");
    std::fs::create_dir_all(&preparing).unwrap();
    set_used(&preparing, 2 * 24 * HOUR);
    let files = folder.join(picture::FILES);
    std::fs::create_dir_all(&files).unwrap();
    let copy = files.join(format!("{}.tif", "ab".repeat(32)));
    std::fs::write(&copy, vec![0_u8; 700]).unwrap();
    set_used(&copy, 40 * 24 * HOUR);
    let in_use =
        std::collections::HashSet::from([rendering.clone(), folder.join("preparing.pgtiles")]);
    let now = SystemTime::now();
    let recent = Duration::from_secs(15 * 60);

    let offered = sweep::candidates(cache.path(), now, recent, &in_use);
    assert_eq!(offered.len(), 1);
    assert_eq!(offered[0].paths, sweep::store_group(&current));
    assert_eq!(
        sweep::prune_document(&folder, Some(&current), now, &in_use),
        0
    );
    assert!(rendering.exists() && preparing.exists() && copy.exists());

    // With nothing in use, the copy of the layer file is offered, with
    // its size, and the sweep removes what the document does not use.
    let nothing = Default::default();
    let offered = sweep::candidates(cache.path(), now, recent, &nothing);
    assert_eq!(offered.len(), 3);
    assert_eq!(offered[0].paths, std::slice::from_ref(&copy));
    assert_eq!(offered[0].bytes, 700);
    assert!(sweep::prune_document(&folder, Some(&current), now, &nothing) > 0);
    assert!(!rendering.exists() && !preparing.exists() && !copy.exists());
    assert!(current.exists());
    // A document whose current store is not known keeps every store.
    set_used(&current, 3 * HOUR);
    assert_eq!(sweep::prune_document(&folder, None, now, &nothing), 0);
    assert!(current.exists());
}

/// A layer file linked from the Studio folder takes no space of its own,
/// and is not offered to the storage budget.
#[cfg(unix)]
#[test]
fn a_linked_layer_file_is_not_offered_to_the_budget() {
    let cache = tempfile::tempdir().unwrap();
    let folder = picture::document_cache(cache.path(), &uuid::Uuid::new_v4().to_string());
    let files = folder.join(picture::FILES);
    std::fs::create_dir_all(&files).unwrap();
    let kept = cache.path().join("kept");
    std::fs::write(&kept, vec![0_u8; 700]).unwrap();
    let linked = files.join(format!("{}.tif", "cd".repeat(32)));
    std::fs::hard_link(&kept, &linked).unwrap();
    set_used(&linked, 5 * HOUR);

    let offered = sweep::candidates(
        cache.path(),
        SystemTime::now(),
        Duration::from_secs(15 * 60),
        &Default::default(),
    );
    assert!(offered.is_empty());
}

/// The hourly sweep removes a document's earlier stores, keeps the store
/// its newest revision is prepared into however long ago it was read, and
/// removes the folders of deleted documents.
#[test]
fn the_hourly_sweep_keeps_each_documents_current_store() {
    let server = Server::new(Tools::None);
    let id = server.save(&document());
    server.rendered(&id, PREVIEW);
    let current = server.stores(&id).remove(0);
    set_used(&current, 3 * HOUR);
    let folder = server.document_cache(&id);
    let earlier = fake_store(&folder, "earlier", 2 * HOUR);
    let old_render = fake_render(&folder, "old", 31 * 24 * HOUR);
    let deleted = server.document_cache(&uuid::Uuid::new_v4().to_string());
    fake_store(&deleted, "store", Duration::ZERO);

    let removed = sweep::sweep_database(server.state.as_ref(), &server.ctx, SystemTime::now());

    assert!(removed > 0);
    assert!(current.exists(), "the newest revision's store stays");
    for part in sweep::store_group(&earlier) {
        assert!(!part.exists(), "{} is no longer used", part.display());
    }
    assert!(!old_render.exists() && !deleted.exists());
    assert_eq!(
        server
            .status(&id, &Wanted::Newest, PREVIEW, &Place::Final)
            .state,
        GenerationState::Ready
    );

    // The storage pass sweeps once an hour.
    let now = Instant::now();
    assert!(crate::server::cache_budget::sweep_studio_when_due(
        &server.state,
        now
    ));
    assert!(!crate::server::cache_budget::sweep_studio_when_due(
        &server.state,
        now + Duration::from_secs(59 * 60)
    ));
    assert!(crate::server::cache_budget::sweep_studio_when_due(
        &server.state,
        now + Duration::from_secs(61 * 60)
    ));
}

/// An export the project could not keep is answered as an error, with the
/// reason; an account that does not manage the server reads it without
/// the server's paths. Asked again once the cause is gone, it is kept.
#[tokio::test(flavor = "multi_thread")]
async fn an_export_that_was_not_kept_says_so() {
    let server = Server::new(Tools::None);
    let id = server.save(&document());
    post_export(&server, &id, export_request(None, false)).await;
    server.wait_idle_async().await;
    // The Studio folder cannot take a file: its files folder is a file.
    let files = server
        .documents()
        .file_path(&"0".repeat(64))
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    let _ = std::fs::remove_dir(&files);
    std::fs::write(&files, b"").unwrap();

    // The export is in the cache, so keeping it is all the job does, and
    // it fails at once. The request reads where the export stands after it
    // asks, so it is answered 202 while the job runs and 200, with the
    // error, when the job has already ended.
    let asked = post_export(&server, &id, export_request(None, true)).await;
    assert!(
        matches!(asked.status(), StatusCode::ACCEPTED | StatusCode::OK),
        "{}",
        asked.status()
    );
    server.wait_idle_async().await;

    let output = Output::Export(ExportFormat::Tiff);
    let status = |save_to_project: bool, manages: bool| {
        server
            .line()
            .status(
                &server.state,
                &(Arc::clone(&server.ctx)
                    as Arc<dyn crate::server::stack_preview::catalog::StackCatalog>),
                StatusQuery {
                    document_id: &id,
                    wanted: &Wanted::Newest,
                    output,
                    place: &Place::Final,
                    save_to_project,
                },
                manages,
            )
            .unwrap()
    };
    let failed = status(true, true);
    assert_eq!(failed.state, GenerationState::Error);
    let full = failed.error.unwrap();
    assert!(full.contains("not kept in the project"), "{full}");
    assert!(full.contains(&*files.to_string_lossy()), "{full}");
    let plain = status(true, false).error.unwrap();
    assert!(plain.contains("not kept in the project"), "{plain}");
    assert!(
        !plain.contains(&*server.temp.path().to_string_lossy()),
        "{plain}"
    );
    // The file itself is rendered.
    assert_eq!(status(false, false).state, GenerationState::Ready);
    assert!(server
        .documents()
        .record(&id)
        .unwrap()
        .unwrap()
        .exports
        .is_empty());

    std::fs::remove_file(&files).unwrap();
    let again = post_export(&server, &id, export_request(None, true)).await;
    assert_eq!(again.status(), StatusCode::ACCEPTED);
    server.wait_idle_async().await;
    assert_eq!(status(true, false).state, GenerationState::Ready);
}

/// The batch status answers for several pictures in the order asked, and
/// queues nothing. A draft the server no longer has and a document that
/// is not there are each marked, so the page can post the draft again.
#[tokio::test(flavor = "multi_thread")]
async fn a_batch_of_statuses_is_answered_in_order_and_queues_nothing() {
    use routes::{StatusBatch, StatusItem};
    let server = Server::new(Tools::None);
    let saved = document();
    let rendered = server.save(&saved);
    let never = server.save(&saved);
    server.rendered(&rendered, PREVIEW);
    let item = |document_id: &str| StatusItem {
        document_id: document_id.to_string(),
        revision: None,
        draft: None,
        place: None,
        size: None,
    };
    let batch = |requests: Vec<StatusItem>| {
        routes::render_status_batch_route(
            State(server.state.clone()),
            RouteCatalog(server.ctx.clone()),
            None,
            Json(StatusBatch { requests }),
        )
    };
    let unknown = uuid::Uuid::new_v4().to_string();
    let Json(answer) = batch(vec![
        item(&never),
        item(&rendered),
        StatusItem {
            draft: Some("ab".repeat(32)),
            ..item(&rendered)
        },
        item(&unknown),
        item("../../etc"),
        StatusItem {
            revision: Some(9),
            ..item(&rendered)
        },
        StatusItem {
            place: Some("nowhere".into()),
            ..item(&rendered)
        },
    ])
    .await
    .unwrap();
    let statuses = serde_json::to_value(answer.data.unwrap()).unwrap();
    let statuses = statuses["statuses"].as_array().unwrap();
    assert_eq!(statuses.len(), 7);
    // Never asked for: an error with what happened, and nothing queued.
    assert_eq!(statuses[0]["state"], "error");
    assert_eq!(statuses[0]["error"], super::super::NOT_ASKED);
    assert!(statuses[0].get("refused").is_none(), "{}", statuses[0]);
    assert_eq!(statuses[1], serde_json::json!({ "state": "ready" }));
    assert_eq!(statuses[2]["missing"], "draft");
    assert_eq!(statuses[2]["refused"], 404);
    assert_eq!(statuses[2]["error"], super::super::DRAFT_GONE);
    assert_eq!(statuses[3]["missing"], "document");
    assert_eq!(statuses[3]["refused"], 404);
    assert_eq!(statuses[4]["refused"], 400);
    // A revision that is not there is not a missing document.
    assert_eq!(statuses[5]["refused"], 404);
    assert!(statuses[5].get("missing").is_none(), "{}", statuses[5]);
    assert_eq!(statuses[6]["refused"], 400);
    assert!(server.line().is_idle(&server.ctx.id));
    assert!(server.line().rows().is_empty());
    assert!(server.stores(&never).is_empty());

    // What the server is doing is in the answer while a picture waits.
    let building = server
        .state
        .jobs
        .stack_previews
        .line
        .hold_key(super::super::super::channel_key(&server.ctx.id, 1, 7));
    server
        .ask(server.request(&never, PREVIEW, Priority::Viewed))
        .unwrap();
    wait_until("the picture waits for the channel builds", || {
        row(&server).is_some_and(|row| row.stage == Stage::WaitingForChannels)
    });
    let Json(answer) = batch(vec![item(&never)]).await.unwrap();
    let waiting = serde_json::to_value(answer.data.unwrap()).unwrap();
    assert_eq!(waiting["statuses"][0]["state"], "generating");
    assert_eq!(waiting["statuses"][0]["stage"], "waiting_for_channels");
    drop(building);
    server.wait_idle_async().await;

    // More pictures than one call takes are refused whole.
    let many = (0..=routes::MAX_STATUS_REQUESTS)
        .map(|_| item(&rendered))
        .collect();
    assert_eq!(
        code(batch(many).await.map(|_| Response::default())),
        StatusCode::BAD_REQUEST
    );
}
