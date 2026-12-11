use super::edge_match::{match_at_edge, match_at_edge_of_open_picture, EDGE};
use super::render::{NoFiles, RenderDocument, Rendered, ResultsBeside};
use super::render_tests::{bare, document, noise, render, write_store};
use crate::canvas::WORKING_SPACE;
use crate::store_tiles::{open_store, Bands};
use crate::studio_model::{flow_operations, Document, PartKind, Place, StageKind};
use serde_json::json;
use std::path::Path;
use std::sync::Arc;
use uuid::Uuid;

const SIZE: (usize, usize) = (400, 300);
const LRGB: [&str; 4] = ["luminance", "red", "green", "blue"];

/// A sky with a faint wide nebula and, in its middle, a core a hundred
/// times as bright, which a stretch that shows the nebula turns white.
fn core_field(channel: usize, x: usize, y: usize) -> f32 {
    let (dx, dy) = (x as f32 - 200.0, y as f32 - 150.0);
    let distance = dx * dx + dy * dy;
    let nebula = 600.0 * (-distance / 30_000.0).exp();
    // The core has structure of its own: rings the second stretch shows.
    let rings = 1.0 + 0.3 * (distance.sqrt() / 3.0).sin();
    let core = 30_000.0 * rings * (-distance / 4_000.0).exp();
    200.0 + 20.0 * noise(channel, x, y) + nebula + core
}

/// An LRGB picture of [`core_field`]: a Color part and a Luminance part,
/// every input with a strong first stretch.
fn picture(folder: &Path) -> (Document, std::path::PathBuf) {
    let store = write_store(folder, SIZE.0, SIZE.1, &LRGB, &core_field);
    let mut document = bare(document(&LRGB));
    let inputs: Vec<String> = LRGB.iter().map(|name| name.to_string()).collect();
    let old: Vec<Uuid> = document.layers().iter().map(|layer| layer.id).collect();
    for id in old {
        document.remove_layer(id);
    }
    document.add_part(PartKind::Color, &inputs).unwrap();
    document.add_part(PartKind::Luminance, &inputs).unwrap();
    let stretches: Vec<Uuid> = document
        .stage(StageKind::Stretch)
        .steps
        .iter()
        .filter(|step| step.kind.name() == flow_operations::STRETCH)
        .map(|step| step.id)
        .collect();
    let mut model = crate::scene::new_stretch("asinh");
    model["strength"] = json!(1000.0);
    for id in stretches {
        assert!(document.set_step_settings(
            id,
            json!({ "color_strategy": "linked", "model": model.clone() })
        ));
    }
    (document, store)
}

fn brightness(rendered: &Rendered) -> Vec<f32> {
    rendered
        .image
        .data
        .as_chunks::<3>()
        .0
        .iter()
        .map(|pixel| WORKING_SPACE.luma([pixel[0], pixel[1], pixel[2]]))
        .collect()
}

/// The bands of `store`, analysed from the whole image, as a canvas has
/// them once it has read it.
fn read_whole(store: &Path) -> Bands {
    let (tiles, bands) = open_store(store).unwrap();
    let whole = tiles
        .whole_samples(bands.automatic_crop, &|| false)
        .unwrap();
    let mut bands = bands.with_whole_samples(&whole);
    bands.store = Some(Arc::new(tiles));
    bands
}

fn median(mut values: Vec<f32>) -> f32 {
    values.sort_by(f32::total_cmp);
    values[values.len() / 2]
}

/// Match at the edge finds the Background at which a second stretch is as
/// bright as the picture beneath it where its mask fades out. The join
/// then does not show, and the core keeps its detail.
#[test]
fn a_second_stretch_is_matched_to_the_picture_where_its_mask_fades_out() {
    let folder = tempfile::tempdir().unwrap();
    let (mut document, store) = picture(folder.path());
    let without = brightness(&render(&document, &store, &Place::Final));
    let centre = 150 * SIZE.0 + 200;
    // One stretch takes the core next to white.
    assert!(without[centre] > 0.9, "{}", without[centre]);

    let core = document.add_core_stretch().unwrap();
    let mask = render(&document, &store, &Place::LayerMask(core.layer));
    let edge: Vec<usize> = mask
        .image
        .data
        .as_chunks::<3>()
        .0
        .iter()
        .enumerate()
        .filter(|(_, pixel)| (EDGE.0..=EDGE.1).contains(&pixel[0]))
        .map(|(at, _)| at)
        .collect();
    assert!(edge.len() > 500, "{}", edge.len());
    // The mask is the core: strong in the middle, nothing in the sky.
    assert!(mask.image.data[centre * 3] > 0.5);
    assert!(mask.image.data[0] < 0.01);
    // Selecting the layer's own stretch shows all of the layer, as it is
    // with no mask.
    let step = document.second_stretch(core.layer).unwrap().step;
    let own = Place::LayerEdit {
        layer: core.layer,
        after: Some(step),
    };
    let mut unmasked = document.clone();
    unmasked.layer_mut(core.layer).unwrap().mask = None;
    assert_eq!(
        render(&document, &store, &own).image.data,
        render(&unmasked, &store, &own).image.data
    );
    // How far the picture moves at the edge when the layer is added.
    let moved = |document: &Document| {
        let with = brightness(&render(document, &store, &Place::Final));
        median(
            edge.iter()
                .map(|at| (with[*at] - without[*at]).abs())
                .collect(),
        )
    };
    let before = moved(&document);

    let matching = |document: &Document, layer: Uuid| {
        match_at_edge(
            document,
            &store,
            &NoFiles,
            &ResultsBeside(store.clone()),
            layer,
            &RenderDocument::default(),
        )
    };
    let found = matching(&document, core.layer).unwrap();
    assert!(found.matched(), "{found:?}");
    assert_eq!(found.pixels, edge.len());
    assert!(found.tries <= 8, "{found:?}");
    assert!((found.background - found.was).abs() > 0.01, "{found:?}");
    // A picture open on a canvas is matched the same.
    let bands = read_whole(&store);
    let open = match_at_edge_of_open_picture(
        &document,
        &bands,
        &[],
        core.layer,
        &RenderDocument::default(),
    );
    assert_eq!(open, Ok(found));
    // Nothing was changed.
    assert_eq!(
        document.second_stretch(core.layer).unwrap().background,
        Some(found.was)
    );

    assert!(document.set_second_stretch_background(core.layer, found.background));
    let after = moved(&document);
    // At the edge the mask shows a quarter of the layer at most, and the
    // layer is within one 8-bit step of the picture there.
    assert!(after < 0.002, "{before} then {after}");
    assert!(after < before / 4.0, "{before} then {after}");
    // The core is below white now, and its rings show.
    let with = brightness(&render(&document, &store, &Place::Final));
    assert!(
        with[centre] < without[centre] - 0.02,
        "{} and {}",
        with[centre],
        without[centre]
    );
    let across: Vec<f32> = (0..12).map(|step| with[centre + step]).collect();
    let (least, most) = across
        .iter()
        .fold((f32::MAX, f32::MIN), |(least, most), value| {
            (least.min(*value), most.max(*value))
        });
    assert!(most - least > 0.01, "{across:?}");
    // The sky, far from the core, is as it was.
    assert!((with[0] - without[0]).abs() < 1e-4);
    // Matched once, it is matched: a second run tries the Background it
    // has and stops.
    let again = matching(&document, core.layer).unwrap();
    assert_eq!((again.tries, again.background), (1, found.background));
}

/// Match at the edge is refused, with the reason, for a layer that has
/// no second stretch, no mask, or a mask with no soft edge.
#[test]
fn a_layer_with_nothing_to_match_is_refused() {
    let folder = tempfile::tempdir().unwrap();
    let (mut document, store) = picture(folder.path());
    let matching = |document: &Document, layer: Uuid| {
        match_at_edge(
            document,
            &store,
            &NoFiles,
            &ResultsBeside(store.clone()),
            layer,
            &RenderDocument::default(),
        )
    };
    let core = document.add_core_stretch().unwrap();
    let refused = matching(&document, core.over).unwrap_err();
    assert!(refused.contains("before the input's stretch"), "{refused}");

    let mut unmasked = document.clone();
    unmasked.layer_mut(core.layer).unwrap().mask = None;
    let refused = matching(&unmasked, core.layer).unwrap_err();
    assert!(refused.contains("no mask"), "{refused}");

    // A mask that selects nothing has no edge.
    let mut empty = document.clone();
    assert!(empty.set_mask_expression(core.mask, "0").is_ok());
    let refused = matching(&empty, core.layer).unwrap_err();
    assert!(refused.contains("no soft edge"), "{refused}");
}

/// Times the match on a real picture: `PSF_STUDIO_TIMING_DOC` and
/// `PSF_STUDIO_TIMING_STORE` name a document with a second stretch and its
/// store. Run with `--ignored --nocapture`.
#[test]
#[ignore = "needs a real picture: see its description"]
fn a_real_second_stretch_is_matched() {
    let (Some(document), Some(store)) = (
        std::env::var_os("PSF_STUDIO_TIMING_DOC"),
        std::env::var_os("PSF_STUDIO_TIMING_STORE"),
    ) else {
        return;
    };
    let document = Document::from_json(&std::fs::read_to_string(document).unwrap()).unwrap();
    let store = std::path::PathBuf::from(store);
    for second in document.second_stretches() {
        let started = std::time::Instant::now();
        let found = match_at_edge(
            &document,
            &store,
            &NoFiles,
            &ResultsBeside(store.clone()),
            second.layer,
            &RenderDocument::default(),
        );
        eprintln!("{found:?} in {:.1} s", started.elapsed().as_secs_f64());

        // Again, as on a canvas that has the picture open.
        let bands = read_whole(&store);
        let started = std::time::Instant::now();
        let found = match_at_edge_of_open_picture(
            &document,
            &bands,
            &[],
            second.layer,
            &RenderDocument::default(),
        );
        eprintln!("{found:?} in {:.1} s", started.elapsed().as_secs_f64());
    }
}
