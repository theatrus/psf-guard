//! A small flat library for tests: two rigs, each with two mornings of
//! flats, and new dust on rig A's second morning.

use psf_stacking::calibration::flat_groups::store;
use psf_stacking::calibration::import_calibration_frames;
use psf_stacking::frame_headers::{read_frame_meta, FrameMeta};
use psf_stacking::test_support::write_frame_with;
use rusqlite::Connection;
use std::path::{Path, PathBuf};

pub const SIZE: (usize, usize) = (240, 160);
/// A shadow some mornings carry.
const DUST: (f32, f32, f32, f32) = (120.0, 70.0, 16.0, 0.03);

/// One morning's three flats on a camera, dusty or not.
pub fn session(
    dir: &Path,
    name: &str,
    camera: &str,
    captured: &str,
    dusty: bool,
    seed: u64,
) -> Vec<FrameMeta> {
    let dust: &[(f32, f32, f32, f32)] = if dusty { &[DUST] } else { &[] };
    (0..3)
        .map(|index| {
            let path = dir.join(format!("{name}-{index}.fits"));
            let plane = psf_stacking::calibration::flat_groups::testing::synthetic(
                SIZE.0,
                SIZE.1,
                dust,
                0.0,
                &[],
                0.0005,
                seed * 10 + index as u64,
            );
            let at = format!("{captured}:0{index}");
            write_frame_with(&path, "FLAT", SIZE, &at, &["ROTATANG= 0.0"], |x, y| {
                30_000.0 * f64::from(plane.data[y * SIZE.0 + x])
            });
            let mut meta = read_frame_meta(&path);
            meta.filter = Some("Ha".into());
            meta.rotator_position = Some(0.0);
            meta.camera = Some(camera.into());
            meta
        })
        .collect()
}

pub fn import(conn: &mut Connection, frames: &[FrameMeta]) {
    let tx = conn.transaction().unwrap();
    import_calibration_frames(&tx, frames, Some("profile")).unwrap();
    tx.commit().unwrap();
}

pub fn rig_of(conn: &Connection, camera: &str) -> String {
    conn.query_row(
        "SELECT rig_uuid FROM psf_guard_rig WHERE camera = ?1",
        [camera],
        |row| row.get(0),
    )
    .unwrap()
}

/// A catalog with two rigs, two mornings each: new dust on rig A's second.
pub struct Library {
    pub _temp: tempfile::TempDir,
    pub root: PathBuf,
    pub path: String,
    pub dir: PathBuf,
    pub conn: Connection,
    pub a: String,
    pub b: String,
}

pub fn library() -> Library {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().to_path_buf();
    let path = root.join("catalog.sqlite");
    let mut conn = Connection::open(&path).unwrap();
    let mut frames = session(&root, "a1", "CamA", "2026-09-10T14:00", false, 1);
    frames.extend(session(&root, "a2", "CamA", "2026-09-14T14:00", true, 2));
    frames.extend(session(&root, "b1", "CamB", "2026-09-10T14:30", false, 3));
    frames.extend(session(&root, "b2", "CamB", "2026-09-14T14:30", false, 4));
    import(&mut conn, &frames);
    store::add_tables(&conn).unwrap();
    let (a, b) = (rig_of(&conn, "CamA"), rig_of(&conn, "CamB"));
    assert_ne!(a, b);
    Library {
        dir: root.join("responses"),
        path: path.to_string_lossy().into_owned(),
        _temp: temp,
        root,
        conn,
        a,
        b,
    }
}
