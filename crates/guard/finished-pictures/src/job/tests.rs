use super::*;
use crate::host::FinishedPictures;
use crate::view::FinishedPictureView;
use psf_guard_quality::astrometry::{AstrometryConfig, AstrometryContext};
use psf_guard_stack_preview::test_host::{TestCatalog, TestHost};
use psf_stacking::ids::DatabaseId;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

/// The test host is another crate's, so its pictures are kept here. Each
/// lives as long as the tests do.
static PICTURES: Mutex<Vec<(usize, &'static FinishedPictures<TestHost>)>> = Mutex::new(Vec::new());

fn key(state: &TestHost) -> usize {
    Arc::as_ptr(&state.shutdown) as usize
}

impl PictureHost for TestHost {
    fn finished_pictures(&self) -> &FinishedPictures<Self> {
        let pictures = PICTURES.lock().unwrap();
        pictures
            .iter()
            .rev()
            .find(|(host, _)| *host == key(self))
            .expect("a host made by `server`")
            .1
    }

    fn fused_from(&self, _: &str) -> Vec<ProjectRow> {
        Vec::new()
    }
}

/// The middle of the project's target, in degrees.
pub(crate) const FIELD: (f64, f64) = (83.0, 22.0);
pub(crate) const SIZE: (u32, u32) = (1200, 900);

/// Stars around the field, with their magnitudes.
fn stars() -> Vec<(f64, f64, f32)> {
    let mut seed = 7_u64;
    let mut random = move || {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) as f64 / (1_u64 << 31) as f64
    };
    (0..420)
        .map(|_| {
            (
                FIELD.0 + (random() - 0.5) * 3.4,
                FIELD.1 + (random() - 0.5) * 3.2,
                (6.0 + 5.0 * random().sqrt()) as f32,
            )
        })
        .collect()
}

/// A server with one project of the field, whose files are in `folder`,
/// with or without a star catalog.
pub(crate) fn server(folder: &Path, star_catalog: bool) -> Arc<TestHost> {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    psf_stacking::ts_schema::apply_schema(&conn).unwrap();
    conn.execute_batch(
        "INSERT INTO project(Id,name,profileId,guid) VALUES(1,'Field','profile','one');
         INSERT INTO project(Id,name,profileId,guid) VALUES(2,'Unknown','profile',NULL);
         INSERT INTO target(Id,name,projectId,active,ra,dec,epochcode,rotation,roi,guid)
             VALUES(1,'Target',1,1,5.53333,22,2,0,100,'target');",
    )
    .unwrap();
    let mut catalog = TestCatalog::new_for_test(conn);
    catalog.catalog.id = DatabaseId::from("rig");
    catalog.use_storage_for_test(&folder.join("rig"));
    let mut state = TestHost::new_for_test(rusqlite::Connection::open_in_memory().unwrap());
    *state.databases.write().unwrap() = [(DatabaseId::from("rig"), Arc::new(catalog))].into();
    let seiza = folder.join("seiza");
    std::fs::create_dir_all(&seiza).unwrap();
    if star_catalog {
        let mut builder = seiza::catalog::TileSetBuilder::new(45, 2016.0, "made up");
        for (ra, dec, mag) in stars() {
            builder.add(ra, dec, mag);
        }
        builder.write_to(&seiza.join("stars.bin")).unwrap();
    }
    state.astrometry = Arc::new(AstrometryContext::new(AstrometryConfig {
        data_dir: Some(seiza.to_string_lossy().into_owned()),
        stars: Some("stars.bin".into()),
        ..Default::default()
    }));
    std::fs::write(folder.join("config.json"), "{}").unwrap();
    state.registry.set_path(Some(folder.join("config.json")));
    let state = Arc::new(state);
    PICTURES
        .lock()
        .unwrap()
        .push((key(&state), Box::leak(Box::default())));
    state
}

/// The stars as a picture shows them, as the bytes of a PNG.
pub(crate) fn picture_of(wcs: &seiza::Wcs) -> Vec<u8> {
    let mut image = image::RgbImage::from_pixel(SIZE.0, SIZE.1, image::Rgb([18, 14, 22]));
    for (ra, dec, mag) in stars() {
        let Some((x, y)) = wcs.world_to_pixel(ra, dec) else {
            continue;
        };
        let height = 235.0 * 10.0_f64.powf(-0.16 * (f64::from(mag) - 6.0));
        for dy in -6..=6 {
            for dx in -6..=6 {
                let (px, py) = (x.round() as i64 + dx, y.round() as i64 + dy);
                if px < 0 || py < 0 || px >= i64::from(SIZE.0) || py >= i64::from(SIZE.1) {
                    continue;
                }
                let away = (px as f64 - x).powi(2) + (py as f64 - y).powi(2);
                let light = height * (-away / 4.0).exp();
                for channel in &mut image.get_pixel_mut(px as u32, py as u32).0 {
                    *channel = (f64::from(*channel) + light).min(255.0) as u8;
                }
            }
        }
    }
    let mut bytes = std::io::Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    bytes.into_inner()
}

/// The sky of a picture that is turned, and mirrored if asked.
pub(crate) fn sky(mirrored: bool) -> seiza::Wcs {
    let center = (
        (f64::from(SIZE.0) - 1.0) / 2.0,
        (f64::from(SIZE.1) - 1.0) / 2.0,
    );
    seiza::Wcs::from_center_scale_rotation(FIELD, center, 5.0, 37.0, mirrored)
}

fn new_file(store: &PictureStore, name: &str, bytes: &[u8]) -> NewFile {
    let incoming = store.incoming().unwrap();
    std::fs::write(incoming.path(), bytes).unwrap();
    NewFile {
        incoming,
        name: name.into(),
        extension: "png",
    }
}

fn add(state: &Arc<TestHost>, bytes: &[u8]) -> FinishedPictureId {
    let store = existing(&**state).unwrap();
    let picture = FinishedPicture {
        id: FinishedPictureId::new(),
        of: ProjectKey {
            catalog: DatabaseId::from("rig"),
            project: "one".into(),
        },
        revision: 1,
        name: "Final".into(),
        file: None,
        studio: None,
        added_at: 1_767_232_800,
        added_by: "this computer".into(),
        drawn: None,
        place: None,
        problem: None,
    };
    let file = new_file(&store, "Final.png", bytes);
    store.add(picture, Some(file)).unwrap().id
}

/// The picture once the job has nothing left to do for it.
pub(crate) fn settled(state: &Arc<TestHost>, id: FinishedPictureId) -> FinishedPictureView {
    for _ in 0..600 {
        if job_of(&**state, id).is_none() {
            let picture = existing(&**state).unwrap().picture(id).unwrap();
            return crate::view::view(&**state, picture).unwrap();
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("the picture was not placed in time");
}

#[test]
fn a_turned_or_mirrored_picture_finds_its_place_from_its_stars() {
    let folder = tempfile::tempdir().unwrap();
    let state = server(folder.path(), true);
    for mirrored in [false, true] {
        let truth = sky(mirrored);
        let id = add(&state, &picture_of(&truth));
        ask(&state, id);
        let picture = settled(&state, id);
        assert_eq!(picture.problem, None);
        let image = picture.image.unwrap();
        assert_eq!((image.width, image.height), SIZE);
        let place = picture.place.unwrap();
        let PlacedBy::Stars { away_deg: None, .. } = place.placed else {
            panic!("{:?}", place.placed);
        };
        let found = seiza::Wcs {
            crval: (place.wcs.crval1, place.wcs.crval2),
            crpix: (place.wcs.crpix1, place.wcs.crpix2),
            cd: [
                [place.wcs.cd11, place.wcs.cd12],
                [place.wcs.cd21, place.wcs.cd22],
            ],
            sip: None,
        };
        for corner in [(0.0, 0.0), (1199.0, 0.0), (0.0, 899.0), (1199.0, 899.0)] {
            let off = apart(
                truth.pixel_to_world(corner.0, corner.1),
                found.pixel_to_world(corner.0, corner.1),
            );
            assert!(off * 3600.0 < 10.0, "{corner:?} is {}″ off", off * 3600.0);
        }
    }
}

#[test]
fn a_replacement_of_the_same_size_keeps_a_place_its_stars_do_not_give() {
    let folder = tempfile::tempdir().unwrap();
    let state = server(folder.path(), false);
    let store = existing(&*state).unwrap();
    let bytes = picture_of(&sky(false));
    let id = add(&state, &bytes);
    ask(&state, id);
    let picture = settled(&state, id);
    assert!(picture.place.is_none() && picture.image.is_some());
    assert!(picture.problem.unwrap().contains("not installed"));

    let wcs = SkyTanWcs {
        crpix1: 600.0,
        crpix2: 450.0,
        crval1: FIELD.0,
        crval2: FIELD.1,
        cd11: -0.0014,
        cd12: 0.0,
        cd21: 0.0,
        cd22: -0.0014,
    };
    store
        .change(id, None, |picture| {
            picture.place = Some(Place {
                wcs,
                width: SIZE.0,
                height: SIZE.1,
                by: PlacedBy::Hand,
            });
        })
        .unwrap();
    let replace = |bytes: &[u8]| {
        store
            .change(id, Some(new_file(&store, "Second.png", bytes)), |picture| {
                picture.drawn = None;
                picture.problem = None;
            })
            .unwrap();
        assert!(store.picture(id).unwrap().is_unfinished());
        ask(&state, id);
        settled(&state, id)
    };
    let same = replace(&bytes);
    assert_eq!(same.place.unwrap().placed, PlacedBy::Hand);
    assert!(same.problem.is_some());

    let mut other = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(300, 300)
        .write_to(&mut other, image::ImageFormat::Png)
        .unwrap();
    assert!(replace(&other.into_inner()).place.is_none());
}

#[test]
fn a_file_that_cannot_be_read_says_so() {
    let folder = tempfile::tempdir().unwrap();
    let state = server(folder.path(), false);
    let id = add(&state, b"not a picture");
    ask(&state, id);
    let picture = settled(&state, id);
    assert!(picture.image.is_none());
    assert!(picture.problem.unwrap().contains("could not be opened"));
}

#[test]
fn pictures_whose_work_was_lost_are_taken_up_when_the_server_starts() {
    let folder = tempfile::tempdir().unwrap();
    let state = server(folder.path(), false);
    let store = existing(&*state).unwrap();
    let id = add(&state, &picture_of(&sky(false)));
    let left = store.incoming().unwrap();
    std::fs::write(left.path(), b"half a file").unwrap();
    server_started(&state);
    assert!(!left.path().exists());
    assert!(settled(&state, id).problem.is_some());
}

#[test]
fn the_sky_expected_covers_the_targets_across_the_start_of_right_ascension() {
    let sky = expected_sky(&[(359.0, 10.0), (1.0, 10.0)]).unwrap();
    assert!(apart(sky.center, (0.0, 10.0)) < 0.01, "{:?}", sky.center);
    assert!((sky.radius_deg - 2.485).abs() < 0.01, "{}", sky.radius_deg);
    assert_eq!(expected_sky(&[]), None);
}
