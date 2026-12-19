//! The server's render of a picture is `render_document`'s, bit for bit.
//!
//! PSF Studio's export and the server both call
//! `psf_studio_scene::render::render_document`. These tests hold the
//! server to it for a document that uses what a picture can hold: the
//! server must prepare the same store and hand the render the same
//! document, files and results, for the final picture and for a row of
//! the tree.
//!
//! `psf_studio_scene`'s own tests hold `render_document` to its pixels:
//! see `parity_tests.rs` there, and the Parity section of
//! `docs/design/psf-studio.md`.

use super::*;
use psf_studio_core::image_steps::Accepts;
use psf_studio_core::studio::{
    adjustment_layer, flow_operations, step_operations, BlendMode, CropRecord, FileStamp,
    HealSurface, LayerFile, LayerSource, MaskRecord, SharedMask, StepKind, StepRecord, Stroke,
    StrokeMode,
};
use psf_studio_scene::render::{render_document, RenderDocument, ResultsBeside};
use serde_json::json;

fn step(operation: &str, settings: serde_json::Value) -> StepRecord {
    StepRecord::new(StepKind::Operation {
        operation: operation.to_string(),
        accepts: Accepts::Display,
        settings,
    })
}

fn stroke(points: &[[f32; 2]], radius: f32, mode: StrokeMode, opacity: Option<f32>) -> Stroke {
    Stroke {
        points: points.to_vec(),
        radius,
        hardness: 0.5,
        mode,
        opacity,
    }
}

/// A picture file of the frame's size, kept in the server's files as an
/// upload is, and the record a layer shows it by.
fn kept_file(server: &Server) -> LayerFile {
    use sha2::Digest;
    let written = server.temp.path().join("Retouched.tif");
    let rgb: Vec<f32> = (0..WIDTH * HEIGHT)
        .flat_map(|at| {
            let across = (at % WIDTH) as f32 / WIDTH as f32;
            [0.9 - 0.3 * across, 0.7, 0.5 + 0.3 * across]
        })
        .collect();
    psf_studio_scene::export::save(&written, WIDTH, HEIGHT, &rgb, None, &[]).unwrap();
    let bytes = std::fs::read(&written).unwrap();
    let sha256: String = sha2::Sha256::digest(&bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let documents = server.documents();
    let incoming = documents.incoming_file().unwrap();
    std::fs::write(&incoming, &bytes).unwrap();
    documents.keep_file(&incoming, &sha256).unwrap();
    LayerFile {
        name: "Retouched.tif".into(),
        stamp: FileStamp {
            bytes: bytes.len() as u64,
            modified_nanos: 0,
            sha256,
        },
        follows: None,
        origin: None,
    }
}

/// The picture PSF Studio starts for H-alpha and OIII, with what a person
/// may add to it: steps of every kind on the picture, one with a range
/// mask; an Output stretch resolved from the picture and Texture, which
/// both measure the whole picture; a painted mask; a shared mask and its
/// inverse; a group with a clipped layer and a group that passes through;
/// heals of a layer and of the picture, one with a stored match; a file
/// layer; headroom; and a turned crop. Returns the document, the shared
/// mask and the layer with the painted mask.
fn full_document(server: &Server) -> (Document, uuid::Uuid, uuid::Uuid) {
    let mut document = document();
    let band = |document: &Document, name: &str| {
        document
            .layers()
            .iter()
            .find(|layer| matches!(&layer.source, LayerSource::Band { band } if band == name))
            .map(|layer| layer.id)
            .unwrap_or_else(|| panic!("a layer of {name}"))
    };
    let (ha, oiii) = (band(&document, "ha"), band(&document, "oiii"));
    for painted in [
        stroke(&[[60.0, 50.0], [130.0, 80.0]], 45.0, StrokeMode::Add, None),
        stroke(&[[96.0, 64.0]], 12.0, StrokeMode::Subtract, Some(0.6)),
    ] {
        document.paint_layer_mask(ha, painted).unwrap();
    }
    document
        .insert_layer_step(
            ha,
            StepRecord::new(StepKind::Heal {
                stroke: stroke(&[[40.0, 30.0], [48.0, 34.0]], 5.0, StrokeMode::Add, None),
                offset: [12, 6],
                shift: vec![0.01, 0.0, 0.0],
                matched: None,
            }),
        )
        .unwrap();
    document
        .insert_layer_step(
            oiii,
            step(step_operations::EXPOSURE, json!({ "amount": 0.7 })),
        )
        .unwrap();

    // H-alpha again, clipped to a layer of OIII in a group of their own.
    let base = document.add_layer_showing("oiii", None, 200.0, 0.6, BlendMode::Screen);
    let clipped = document.add_layer_showing("ha", None, 20.0, 0.7, BlendMode::Multiply);
    let group = document.group_layer(base).unwrap();
    let at = document
        .layers()
        .iter()
        .position(|layer| layer.id == group)
        .unwrap();
    assert!(document.place_layer(clipped, at, Some(group)));
    document
        .paint_layer_mask(base, stroke(&[[150.0, 40.0]], 40.0, StrokeMode::Add, None))
        .unwrap();
    document.layer_mut(clipped).unwrap().clipped = true;
    document.layer_mut(group).unwrap().opacity = 0.8;

    // OIII again in a group that passes through, behind a shared mask.
    let through_member = document.add_layer_showing("oiii", None, 160.0, 0.5, BlendMode::Lighten);
    let through = document.group_layer(through_member).unwrap();
    document.layer_mut(through).unwrap().pass_through = true;
    let mut shared = SharedMask::new(vec!["ha".to_string()]);
    shared.touch_ups = vec![stroke(&[[30.0, 100.0]], 15.0, StrokeMode::Add, None)];
    let shared = document.add_mask(shared);
    assert!(document.set_layer_shared_mask(through_member, Some((shared, false))));

    // The picture's steps.
    let mut exposure = step(step_operations::EXPOSURE, json!({ "amount": 0.6 }));
    exposure.mask = Some(MaskRecord::Range {
        low: 0.0,
        high: 0.4,
        feather: 0.1,
    });
    document.add_picture_step(exposure);
    document.add_picture_step(step(step_operations::CURVES, json!({ "amount": 0.4 })));
    document.add_picture_step(step(step_operations::SATURATION, json!({ "amount": 1.5 })));
    document.add_picture_step(step(
        flow_operations::GREEN_REDUCTION,
        json!({ "amount": 0.7 }),
    ));
    document.add_picture_step(StepRecord::new(StepKind::Heal {
        stroke: stroke(&[[100.0, 90.0], [108.0, 92.0]], 6.0, StrokeMode::Add, None),
        offset: [-20, -8],
        shift: vec![0.0; 3],
        matched: Some(HealSurface {
            origin: [100.0, 90.0],
            axis: [0.97, 0.24],
            length: 8.2,
            half_width: 6.0,
            left: vec![[0.01, 0.0, 0.0], [0.0, 0.01, 0.0]],
            right: vec![[0.0, 0.0, 0.01], [0.01, 0.01, 0.0]],
        }),
    }));
    document.add_picture_step(step(
        flow_operations::OUTPUT_STRETCH,
        json!({
            "color_strategy": "linked",
            "model": psf_studio_core::studio::starting_stretch("auto-mtf"),
        }),
    ));
    let filled = |operation: &str, changes: serde_json::Value| {
        let mut settings = psf_studio_core::studio::starting_settings(operation);
        for (key, value) in changes.as_object().unwrap() {
            settings[key] = value.clone();
        }
        step(operation, settings)
    };
    document.add_picture_step(filled(
        step_operations::TONE,
        json!({ "exposure": 0.2, "texture": 0.5, "contrast": 0.2 }),
    ));
    document.add_picture_step(filled(
        step_operations::TONE_CURVE,
        json!({ "lights": 0.3 }),
    ));
    document.add_picture_step(filled(
        step_operations::COLOR_MIXER,
        json!({ "red_saturation": -0.3, "aqua_luminance": 0.2 }),
    ));
    document.add_picture_step(filled(
        step_operations::COLOR_GRADING,
        json!({ "shadows_hue": 220.0, "shadows_saturation": 0.4 }),
    ));
    document.add_picture_step(filled(
        step_operations::MULTISCALE_HDR,
        json!({ "amount": 0.7, "scale": 16.0 }),
    ));
    let to_sdr = document.add_picture_step(filled(
        step_operations::HDR_TO_SDR,
        json!({ "starts_at": 0.7, "detail": 0.3 }),
    ));
    document.layer_mut(to_sdr).unwrap().opacity = 0.5;

    // An Output stretch with layers above it: on top of H-alpha and OIII,
    // beneath the groups.
    let above = document
        .layers()
        .iter()
        .position(|layer| layer.id == ha.max(oiii) || layer.id == ha.min(oiii))
        .unwrap();
    let above = document.layers()[above..]
        .iter()
        .position(|layer| layer.id == group || layer.group == Some(group))
        .map(|offset| above + offset)
        .unwrap();
    document
        .insert_layer(
            above,
            adjustment_layer(step(
                flow_operations::OUTPUT_STRETCH,
                json!({
                    "color_strategy": "linked",
                    "model": psf_studio_core::studio::starting_stretch("auto-mtf"),
                }),
            )),
        )
        .unwrap();

    let file = document.add_file_layer("Retouched", kept_file(server));
    {
        let layer = document.layer_mut(file).unwrap();
        layer.blend = BlendMode::Multiply;
        layer.opacity = 0.4;
    }
    assert!(document.set_layer_shared_mask(file, Some((shared, true))));

    document.headroom = Some(1.5);
    document.crop = CropRecord::Region {
        x: 24,
        y: 16,
        width: 136,
        height: 88,
        angle: 5.0,
    };
    (document, shared, ha)
}

/// The server's render of a document that uses everything a picture can
/// hold is what `render_document` gives for the same store and document,
/// bit for bit: as a FITS at full size and as a preview, for the final
/// picture, an input after a Linear step, a layer, a shared mask and a
/// layer's mask. Nothing the document asks for is left out.
#[test]
fn the_server_renders_a_full_document_as_render_document_does() {
    let server = Server::new(Tools::None);
    let (document, shared, masked) = full_document(&server);
    let id = server.save(&document);
    // Ha's first step, as the tree lists it.
    let linear = psf_studio_core::studio::input_steps(&document, "ha")[0].id;
    let places = [
        Place::Final,
        Place::Input {
            channel: "ha".into(),
            after: Some(linear),
        },
        Place::Layer {
            layer: masked,
            alone: false,
        },
        Place::Mask(shared),
        Place::LayerMask(masked),
    ];
    // The server prepares the store with the first render.
    let first = server.rendered(&id, Output::Export(ExportFormat::Fits));
    assert_eq!(first.sidecar.not_drawn, Vec::<String>::new());
    let stores = server.stores(&id);
    assert_eq!(stores.len(), 1, "{stores:?}");
    let store = &stores[0];
    let files = picture::StoredFiles {
        store: server.documents(),
        cache: server.document_cache(&id),
    };
    for (at, place) in places.iter().enumerate() {
        let direct = render_document(
            &document,
            store,
            &files,
            &ResultsBeside(store.clone()),
            place,
            &RenderDocument::default(),
        )
        .unwrap_or_else(|error| panic!("{place:?}: {error}"));
        assert!(
            direct.not_drawn.is_empty(),
            "{place:?}: {:?}",
            direct.not_drawn
        );

        let export = server.rendered_at(&id, Output::Export(ExportFormat::Fits), place);
        let written = server.temp.path().join(format!("direct-{at}.fits"));
        psf_studio_scene::export::write_file(&direct, &written, &Default::default()).unwrap();
        assert!(
            samples(&export.path) == samples(&written),
            "{place:?}: the server's FITS differs from render_document's"
        );
        assert_eq!(
            (export.sidecar.width, export.sidecar.height),
            (direct.image.width, direct.image.height),
            "{place:?}"
        );
        assert_eq!(export.sidecar.not_drawn, direct.not_drawn, "{place:?}");

        let preview = server.rendered_at(&id, PREVIEW, place);
        let direct_preview = server.temp.path().join(format!("direct-{at}.png"));
        psf_studio_scene::export::write_preview(
            &direct_preview,
            direct.image.width,
            direct.image.height,
            &direct.image.data,
            direct.peak,
        )
        .unwrap();
        assert!(
            std::fs::read(&preview.path).unwrap() == std::fs::read(&direct_preview).unwrap(),
            "{place:?}: the server's preview differs from render_document's"
        );
    }
    // The picture is the crop, turned; a row of one input is gray.
    assert_eq!((first.sidecar.width, first.sidecar.height), (136, 88));
    // Every place was rendered from the one store.
    assert_eq!(server.stores(&id).len(), 1);
}

/// How the planes of two tile stores differ, a line for each difference:
/// the shape, the channels, and for each channel of each level how many
/// samples differ and by how much at most. Empty when the stores hold the
/// same samples, bit for bit.
fn planes_that_differ(first: &Path, second: &Path) -> Vec<String> {
    use psf_studio_core::image_steps::Region;
    use psf_studio_core::studio::{RegionReader, TileStore};
    let (first, second) = (
        TileStore::open(first).unwrap(),
        TileStore::open(second).unwrap(),
    );
    let mut lines = Vec::new();
    if first.shape() != second.shape() {
        lines.push(format!(
            "the shape: {:?} and {:?}",
            first.shape(),
            second.shape()
        ));
    }
    if first.channel_names() != second.channel_names() {
        lines.push(format!(
            "the channels: {:?} and {:?}",
            first.channel_names(),
            second.channel_names()
        ));
    }
    if first.key() != second.key() {
        lines.push(format!("the key: {} and {}", first.key(), second.key()));
    }
    if first.levels() != second.levels() {
        lines.push(format!(
            "the levels: {} and {}",
            first.levels(),
            second.levels()
        ));
    }
    if !lines.is_empty() {
        return lines;
    }
    let channels = first.shape().channels;
    for level in 0..first.levels() {
        let (a, b) = (first.level(level).unwrap(), second.level(level).unwrap());
        let shape = a.shape();
        // How many samples of each channel differ, and the largest
        // difference. A few hundred rows at a time, so a large store is
        // not held in memory.
        let mut differing = vec![(0_u64, 0.0_f32); channels];
        let rows = 256;
        let mut y = 0;
        while y < shape.height {
            let region = Region {
                x: 0,
                y,
                width: shape.width,
                height: rows.min(shape.height - y),
            };
            let (a, b) = (a.read(region).unwrap(), b.read(region).unwrap());
            for (at, (a, b)) in a.iter().zip(&b).enumerate() {
                if a.to_bits() != b.to_bits() {
                    let channel = &mut differing[at % channels];
                    channel.0 += 1;
                    channel.1 = channel.1.max((a - b).abs());
                }
            }
            y += rows;
        }
        for (channel, (count, largest)) in differing.into_iter().enumerate() {
            if count > 0 {
                lines.push(format!(
                    "level {level}, {}: {count} of {} samples differ, by {largest:e} at most",
                    first
                        .channel_names()
                        .get(channel)
                        .map_or("a channel", String::as_str),
                    shape.width * shape.height
                ));
            }
        }
    }
    lines
}

/// The server prepares `document` twice, as two pictures of the same
/// stacks, each into a store of its own. Returns the two stores.
fn prepared_twice(server: &Server, document: &Document) -> [PathBuf; 2] {
    [(); 2].map(|()| {
        let id = server.save(document);
        server.rendered(&id, PREVIEW);
        let mut stores = server.stores(&id);
        assert_eq!(stores.len(), 1, "{stores:?}");
        stores.remove(0)
    })
}

/// The same stacks and the same document prepare the same store: two
/// preparations hold the same samples in every plane of every level, bit
/// for bit, under the same key. The render's parity rests on this.
#[test]
fn a_store_prepared_twice_holds_the_same_planes() {
    let server = Server::new(Tools::None);
    let (document, _, _) = full_document(&server);
    let [first, second] = prepared_twice(&server, &document);
    assert_ne!(first, second);
    let differing = planes_that_differ(&first, &second);
    assert!(differing.is_empty(), "{differing:#?}");
}

/// [`a_store_prepared_twice_holds_the_same_planes`] on real channel
/// stacks, with what differs printed. Not run by default: set
/// `PSF_GUARD_STUDIO_RENDER_STACKS` to a folder of stack files, one per
/// channel, and optionally `PSF_GUARD_STUDIO_RENDER_DOCUMENT` to a Studio
/// document for them, as for `a_real_picture_is_prepared_and_rendered`.
/// The files are copied into a temporary stack store; nothing else is
/// read or written.
#[test]
#[ignore = "needs real stacks: set PSF_GUARD_STUDIO_RENDER_STACKS"]
fn a_real_store_prepared_twice_holds_the_same_planes() {
    let Some(folder) = std::env::var_os("PSF_GUARD_STUDIO_RENDER_STACKS") else {
        return;
    };
    let (server, roles, files) = server_of_real_stacks(Path::new(&folder));
    let document = match std::env::var_os("PSF_GUARD_STUDIO_RENDER_DOCUMENT") {
        Some(path) => Document::from_json(&std::fs::read_to_string(path).unwrap()).unwrap(),
        None => psf_studio_core::prepare::new_document("Real picture", &roles).unwrap(),
    };
    let started = Instant::now();
    let [first, second] = prepared_twice(&server, &document);
    println!(
        "prepared {files} stacks twice in {:.1} s",
        started.elapsed().as_secs_f64()
    );
    let store = psf_studio_core::studio::TileStore::open(&first).unwrap();
    println!(
        "store: {:?}, {} levels, channels {:?}",
        store.shape(),
        store.levels(),
        store.channel_names()
    );
    let differing = planes_that_differ(&first, &second);
    // The records beside the stores, apart from when they were written.
    let record = |store: &Path| psf_studio_core::prepare::read_prepared_record(store).unwrap();
    let (a, b) = (record(&first), record(&second));
    let mut record_differs: Vec<String> = Vec::new();
    if let (Some(a), Some(b)) = (a.as_object(), b.as_object()) {
        for key in a.keys().chain(b.keys()) {
            if a.get(key) != b.get(key) && !record_differs.contains(key) {
                record_differs.push(key.clone());
            }
        }
    }
    println!("fields of the prepared record that differ: {record_differs:?}");
    if differing.is_empty() {
        println!("the two stores hold the same samples in every plane of every level");
    } else {
        println!("the two stores differ:");
        for line in &differing {
            println!("  {line}");
        }
    }
    assert!(differing.is_empty(), "{differing:#?}");
}
