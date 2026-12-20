use super::*;
use crate::test_host::{TestFileCatalog, TestHost};
use psf_guard_core::preview_format::{PreviewEncoding, PreviewFormat};
use std::io::Write;

fn write_fits(path: &std::path::Path) {
    let mut header = Vec::new();
    for card in [
        "SIMPLE  =                    T",
        "BITPIX  =                   16",
        "NAXIS   =                    2",
        "NAXIS1  =                   16",
        "NAXIS2  =                   16",
        "IMAGETYP= 'LIGHT'",
        "END",
    ] {
        let mut bytes = card.as_bytes().to_vec();
        bytes.resize(80, b' ');
        header.extend_from_slice(&bytes);
    }
    header.resize(header.len().div_ceil(2880) * 2880, b' ');
    let mut data = (0..256i16)
        .flat_map(|value| (value * 37).to_be_bytes())
        .collect::<Vec<_>>();
    data.resize(2880, 0);
    let mut file = std::fs::File::create(path).unwrap();
    file.write_all(&header).unwrap();
    file.write_all(&data).unwrap();
}

/// A catalog with one light frame on disk, and a server that pre-generates
/// screen previews as JPEG.
fn catalog(temp: &std::path::Path) -> (Arc<TestHost>, Arc<TestFileCatalog>) {
    let database = temp.join("scheduler.sqlite");
    psf_stacking::ts_schema::create_fresh_db(&database).unwrap();
    let images = temp.join("images");
    std::fs::create_dir_all(&images).unwrap();
    write_fits(&images.join("frame.fits"));
    let ctx = TestFileCatalog::open(&database, &temp.join("cache")).with_images(vec![images]);
    {
        let connection = ctx.catalog.db();
        let connection = connection.lock().unwrap();
        connection
            .execute_batch(
                "INSERT INTO project (Id, profileId, name, isMosaic, flatsHandling)
                     VALUES (1, 'profile', 'Project', 0, 0);
                 INSERT INTO target (Id, name, active, epochcode, projectId)
                     VALUES (1, 'Target', 1, 0, 1);
                 INSERT INTO acquiredimage
                    (Id, projectId, targetId, acquireddate, filtername, gradingStatus,
                     metadata, profileId)
                 VALUES (1, 1, 1, 1700000000, 'L', 0,
                         '{\"FileName\": \"C:\\\\lights\\\\frame.fits\"}', 'profile');",
            )
            .unwrap();
    }
    let mut state = TestHost::new_for_test(rusqlite::Connection::open_in_memory().unwrap());
    state.image_previews.pregeneration.screen_enabled = true;
    state.image_previews.set_encoding(PreviewEncoding {
        format: PreviewFormat::Jpeg,
        ..PreviewEncoding::default()
    });
    let state = Arc::new(state);
    let ctx = Arc::new(ctx);
    state.add_file_catalog(Arc::clone(&ctx));
    (state, ctx)
}

/// The images a pass would write previews for, with no frames remembered
/// as missing.
fn listed(state: &TestHost, ctx: &TestFileCatalog) -> Vec<Pending> {
    pending_images(state, ctx, &std::collections::HashMap::new())
        .unwrap()
        .pending
}

fn written(ctx: &TestFileCatalog) -> Vec<String> {
    std::fs::read_dir(ctx.catalog.cache_dir_path.join("previews"))
        .map(|entries| {
            entries
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .filter(|name| !name.contains(".tmp."))
                .collect()
        })
        .unwrap_or_default()
}

fn wait_until(what: &str, done: impl Fn() -> bool) {
    let began = Instant::now();
    while !done() {
        assert!(began.elapsed() < Duration::from_secs(20), "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A pass writes the file name the viewer asks for. With JPEG configured,
/// pre-generation once wrote `.png`, so the viewer missed and rendered every
/// image again. A second pass finds the preview and has nothing to do.
#[test]
fn a_pass_writes_the_preview_the_viewer_asks_for_once() {
    let temp = tempfile::tempdir().unwrap();
    let (state, ctx) = catalog(temp.path());

    let pending = listed(&state, &ctx);
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].file_only, "frame.fits");
    let rows = image_rows(&ctx, &pending).unwrap();
    let rendered = render(
        &*state,
        &*ctx,
        &pending[0],
        &rows[&psf_stacking::ids::ImageId(1)],
    );
    assert_eq!((rendered.written, rendered.failed), (1, 0));
    let names = written(&ctx);
    assert_eq!(names.len(), 1, "{names:?}");
    assert!(names[0].ends_with(".jpg"), "{names:?}");

    assert!(listed(&state, &ctx).is_empty());
}

/// A frame whose file is gone is counted as missing, not as failed
/// previews. Later passes skip it until the folder index lists its file
/// name, and then try it again.
#[test]
fn a_frame_with_no_file_is_skipped_until_the_folder_index_lists_it() {
    let temp = tempfile::tempdir().unwrap();
    let (state, ctx) = catalog(temp.path());
    let frame = temp.path().join("images").join("frame.fits");
    std::fs::remove_file(&frame).unwrap();

    let pending = listed(&state, &ctx);
    let rows = image_rows(&ctx, &pending).unwrap();
    let rendered = render(
        &*state,
        &*ctx,
        &pending[0],
        &rows[&psf_stacking::ids::ImageId(1)],
    );
    assert!(rendered.missing);
    assert_eq!((rendered.written, rendered.failed), (0, 0));

    let missing = std::collections::HashMap::from([(
        psf_stacking::ids::ImageId(1),
        "frame.fits".to_string(),
    )]);
    let later = pending_images(&*state, &*ctx, &missing).unwrap();
    assert!(later.pending.is_empty(), "the missing frame is skipped");
    assert_eq!(later.still_missing, missing);

    write_fits(&frame);
    ctx.files.clear_directory_tree_cache(&ctx.catalog.id);
    let found = pending_images(&*state, &*ctx, &missing).unwrap();
    assert_eq!(found.pending.len(), 1, "the index lists the file again");
    assert!(found.still_missing.is_empty());
}

/// The runner counts a frame with no file in its status across passes.
#[test]
fn the_runner_counts_frames_with_no_file_across_passes() {
    let temp = tempfile::tempdir().unwrap();
    let (state, ctx) = catalog(temp.path());
    std::fs::remove_file(temp.path().join("images").join("frame.fits")).unwrap();

    request(&state, &ctx.catalog.key());
    wait_until("the pass finishes", || {
        let status = status(&*state, &ctx.catalog.key());
        !status.active && status.done == 1
    });
    let status = status(&*state, &ctx.catalog.key());
    assert_eq!(
        (status.total, status.written, status.failed, status.missing),
        (1, 0, 0, 1)
    );
    let job = state.pregeneration_jobs().job(&ctx.catalog.key());
    assert_eq!(job.queue().missing.len(), 1);
    assert_eq!(job.queue().missing_logged, 1, "the count was logged");
}

/// A quality scan rewrites an image's metadata, which the cache key
/// includes. A batch builds the key from the row it reads, so a preview
/// listed before the scan lands under the key the viewer asks for after it.
#[test]
fn a_batch_writes_under_the_key_of_the_current_row() {
    let temp = tempfile::tempdir().unwrap();
    let (state, ctx) = catalog(temp.path());
    let pending = listed(&state, &ctx);
    assert_eq!(pending.len(), 1);

    ctx.catalog
        .db()
        .lock()
        .unwrap()
        .execute(
            "UPDATE acquiredimage SET metadata = ?1 WHERE Id = 1",
            [r#"{"FileName": "C:\\lights\\frame.fits", "StarCount": 412, "HFR": 2.1}"#],
        )
        .unwrap();
    let rows = image_rows(&ctx, &pending).unwrap();
    let rendered = render(
        &*state,
        &*ctx,
        &pending[0],
        &rows[&psf_stacking::ids::ImageId(1)],
    );
    assert_eq!((rendered.written, rendered.failed), (1, 0));
    assert!(
        listed(&state, &ctx).is_empty(),
        "the preview is under the key of the rewritten row"
    );
}

/// The runner writes the catalog's previews and reports them in its status.
#[test]
fn a_requested_pass_runs_on_the_catalog_runner() {
    let temp = tempfile::tempdir().unwrap();
    let (state, ctx) = catalog(temp.path());

    request(&state, &ctx.catalog.key());
    wait_until("the pass finishes", || {
        let status = status(&*state, &ctx.catalog.key());
        !status.active && status.done == 1
    });
    let status = status(&*state, &ctx.catalog.key());
    assert_eq!((status.total, status.written, status.failed), (1, 1, 0));
    assert_eq!(written(&ctx).len(), 1);
}
