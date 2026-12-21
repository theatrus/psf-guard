//! An automatic import of a renamed file, run on the server's own catalog
//! context.

use crate::databases::database_context::DatabaseContext;
use psf_guard_catalog::import_run::run_import_blocking;
use std::io::Write;
use std::path::Path;

fn card(output: &mut Vec<u8>, text: &str) {
    let mut bytes = text.as_bytes().to_vec();
    bytes.resize(80, b' ');
    output.extend_from_slice(&bytes);
}

fn write_light(path: &Path) {
    let mut header = Vec::new();
    for text in [
        "SIMPLE  =                    T",
        "BITPIX  =                   16",
        "NAXIS   =                    2",
        "NAXIS1  =                   10",
        "NAXIS2  =                   10",
        "IMAGETYP= 'LIGHT'",
        "OBJECT  = 'Jellyfish Nebula SHO'",
        "FILTER  = 'SII'",
        "DATE-OBS= '2026-10-27T23:06:46'",
        "EXPTIME =                300.0",
        "END",
    ] {
        card(&mut header, text);
    }
    header.resize(header.len().div_ceil(2880) * 2880, b' ');
    let mut file = std::fs::File::create(path).unwrap();
    file.write_all(&header).unwrap();
    file.write_all(&[0u8; 2880]).unwrap();
}

/// #1020: the automatic import walks every image folder, so a file
/// renamed after it was imported keeps its light instead of making a
/// second one.
#[test]
fn an_automatic_import_gives_a_renamed_file_its_light() {
    let temp = tempfile::tempdir().unwrap();
    let database = temp.path().join("catalog.sqlite");
    psf_stacking::ts_schema::create_fresh_db(&database).unwrap();
    let images = temp.path().join("images");
    std::fs::create_dir_all(&images).unwrap();
    let ctx = DatabaseContext::new(
        "test".into(),
        "Test".into(),
        database.to_string_lossy().into_owned(),
        crate::databases::database_context::DatabaseFolders::images(vec![images
            .to_string_lossy()
            .into_owned()]),
        temp.path().join("cache").to_string_lossy().into_owned(),
    )
    .unwrap();
    let options = psf_guard_import::commands::import::ImportOptions {
        only_new: true,
        ..Default::default()
    };
    let scheduler = psf_guard_catalog::autoimport::AutoImportScheduler::default();
    let run = || {
        let claim = psf_guard_catalog::import_job::try_begin(
            &ctx.jobs.import_job,
            ctx.image_dirs.clone(),
            false,
        )
        .unwrap();
        let outcome = run_import_blocking(
            &scheduler,
            &ctx,
            &ctx.image_dir_paths,
            &options,
            claim,
            &psf_stacking::concurrency::Stop::new(),
            &|| false,
        )
        .unwrap();
        psf_guard_catalog::import_job::finish(&ctx.jobs.import_job, claim, None);
        outcome
    };
    let old = images.join("Jellyfish_Session_2026-10-27_0051.fits");
    let new = images.join("Jellyfish_Session_2026-10-27A_0051.fits");
    write_light(&old);
    assert_eq!(run().imported, 1);

    std::fs::rename(&old, &new).unwrap();
    let outcome = run();

    assert_eq!((outcome.renamed, outcome.imported), (1, 0));
    let conn = rusqlite::Connection::open(&database).unwrap();
    let names: Vec<String> = conn
        .prepare("SELECT json_extract(metadata, '$.FileName') FROM acquiredimage")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(names, vec![new.to_string_lossy().into_owned()]);
}
