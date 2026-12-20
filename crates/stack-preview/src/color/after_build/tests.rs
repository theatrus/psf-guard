//! Tests of the color previews composed after a build.

use super::*;
use crate::color::prepare::select_sources;
use crate::color::tests::*;
use crate::color::*;

#[test]
fn a_composed_preview_follows_its_newest_channels_and_keeps_its_family() {
    use StackColorRole::{Blue, Green, Red};
    let mut previous = running_color_job("old-rgb", StackJobState::Completed);
    previous.kind = StackColorKind::Rgb;
    previous.palette = None;
    previous.target_id = psf_stacking::ids::StackTarget(7);
    previous.sources = vec![
        channel(Red, "R", "old-r", false),
        channel(Green, "G", "g", false),
        channel(Blue, "B", "b", false),
    ];
    // R was stacked again; WBPP also made an R, which is another family.
    let target = sources(vec![
        channel(Red, "R", "new-r", false),
        channel(Red, "R", "wbpp-r", true),
        channel(Green, "G", "g", false),
        channel(Blue, "B", "b", false),
    ]);
    let requests = plan_after_build(
        psf_stacking::ids::StackTarget(7),
        &target,
        std::slice::from_ref(&previous),
        Some(&defaults()),
    );
    assert_eq!(
        requests.len(),
        1,
        "only the remembered preview, no first composite"
    );
    let request = &requests[0];
    assert_eq!(request.kind, StackColorKind::Rgb);
    assert_eq!(request.input_sources[&Red].job_id, "new-r");
    assert_eq!(request.input_sources[&Green].job_id, "g");

    // Nothing changed: nothing to compose.
    previous.sources[0] = channel(Red, "R", "new-r", false);
    assert!(plan_after_build(
        psf_stacking::ids::StackTarget(7),
        &target,
        &[previous],
        Some(&defaults())
    )
    .is_empty());
}

#[test]
fn a_refreshed_color_preview_still_follows_the_cards() {
    use StackColorRole::{Blue, Green, Red};
    let mut previous = running_color_job("old-rgb", StackJobState::Completed);
    previous.kind = StackColorKind::Rgb;
    previous.palette = None;
    previous.target_id = psf_stacking::ids::StackTarget(7);
    previous.sources = vec![
        channel(Red, "R", "old-r", false),
        channel(Green, "G", "g", false),
        channel(Blue, "B", "b", false),
    ];
    previous.processing = Some(StackColorProcessing {
        input_processing: ColorInputProcessing::Channels,
        ..defaults()
    });
    let target = sources(vec![
        channel(Red, "R", "new-r", false),
        channel(Green, "G", "g", false),
        channel(Blue, "B", "b", false),
    ]);
    let requests = plan_after_build(
        psf_stacking::ids::StackTarget(7),
        &target,
        &[previous],
        Some(&defaults()),
    );
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].processing.as_ref().unwrap().input_processing,
        ColorInputProcessing::Channels,
        "the refresh reads the cards again when it is prepared"
    );
}

#[test]
fn a_target_without_color_gets_its_richest_first_composite() {
    use StackColorRole::{Blue, Green, Ha, Luminance, Oiii, Red};
    let rgb = || {
        vec![
            channel(Red, "R", "r", false),
            channel(Red, "R", "wbpp-r", true),
            channel(Green, "G", "g", false),
            channel(Blue, "B", "b", false),
        ]
    };
    // R, G and B from PSF Guard's own stacks, beside a WBPP R.
    let requests = plan_after_build(
        psf_stacking::ids::StackTarget(7),
        &sources(rgb()),
        &[],
        Some(&defaults()),
    );
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].kind, StackColorKind::Rgb);
    assert_eq!(requests[0].input_sources[&Red].job_id, "r");
    let stretches = &requests[0].processing.as_ref().unwrap().input_stretches;
    assert_eq!(
        stretches.keys().copied().collect::<Vec<_>>(),
        [Red, Green, Blue]
    );

    // With L too, LRGB comes first.
    let mut lrgb = rgb();
    lrgb.push(channel(Luminance, "L", "l", false));
    let requests = plan_after_build(
        psf_stacking::ids::StackTarget(7),
        &sources(lrgb),
        &[],
        Some(&defaults()),
    );
    assert_eq!(requests[0].kind, StackColorKind::Lrgb);

    // Ha and OIII alone make a narrowband preview.
    let requests = plan_after_build(
        psf_stacking::ids::StackTarget(7),
        &sources(vec![
            channel(Ha, "Ha", "ha", false),
            channel(Oiii, "OIII", "o", false),
        ]),
        &[],
        Some(&defaults()),
    );
    assert_eq!(requests[0].kind, StackColorKind::Narrowband);
    assert!(requests[0].palette.is_some());

    // Without a color pipeline, no first composite; and a role with two
    // of PSF Guard's own stacks is a choice left to the person.
    assert!(plan_after_build(
        psf_stacking::ids::StackTarget(7),
        &sources(rgb()),
        &[],
        None
    )
    .is_empty());
    let mut two_reds = rgb();
    two_reds.push(channel(Red, "R", "r-300s", false));
    assert!(plan_after_build(
        psf_stacking::ids::StackTarget(7),
        &sources(two_reds),
        &[],
        Some(&defaults())
    )
    .is_empty());
}

#[test]
fn a_composition_that_waited_takes_the_newest_stack_of_each_family() {
    let cache = tempfile::tempdir().unwrap();
    let exposed = |filter: &str, index: usize, seconds: f64| {
        let mut group = source_group(filter, index);
        group.group.exposure_group = Some(psf_guard_core::exposure_groups::ExposureGroup {
            key: format!("{seconds}"),
            label: format!("{seconds} s"),
            min_seconds: Some(seconds),
            max_seconds: Some(seconds),
        });
        let path = crate::fits_path(cache.path(), &group.job_id, group.group.index);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"fixture").unwrap();
        group
    };
    let latest = LatestStackPreviews {
        schema_version: 1,
        database_id: "db".into(),
        project_id: psf_stacking::ids::ProjectId(1),
        updated_unix_seconds: 1,
        groups: vec![
            exposed("R", 0, 30.0),
            exposed("R", 1, 300.0),
            exposed("G", 2, 300.0),
            exposed("B", 3, 300.0),
        ],
    };
    // A person picked the 300 s stacks while their channels were queued
    // to rebuild.
    let mut request: StackColorRequest = serde_json::from_value(serde_json::json!({
        "target_id": 7, "kind": "rgb"
    }))
    .unwrap();
    for (role, index) in [
        (StackColorRole::Red, 1),
        (StackColorRole::Green, 2),
        (StackColorRole::Blue, 3),
    ] {
        let group = &latest.groups[index];
        request.input_sources.insert(
            role,
            StackColorSourceRef {
                job_id: group.job_id.clone(),
                group_index: group.group.index,
                artifact_revision: group.artifact_revision.clone(),
            },
        );
    }
    let families = families_in(cache.path(), &latest, &request);
    assert_eq!(families.len(), 3);

    // The 300 s red stack was rebuilt, and green's build left it with no
    // stack at all.
    let mut rebuilt = latest.clone();
    rebuilt.groups[1] = exposed("R", 9, 300.0);
    rebuilt.groups.remove(2);
    let moved = newest_sources_in(cache.path(), &rebuilt, &request, &families);
    let red = &moved.input_sources[&StackColorRole::Red];
    assert_eq!(
        (red.job_id.as_str(), red.artifact_revision.as_str()),
        (rebuilt.groups[1].job_id.as_str(), "rev-9"),
        "the newest stack of the same filter and exposure, not the 30 s one"
    );
    assert_eq!(
        moved.input_sources[&StackColorRole::Blue].job_id,
        latest.groups[3].job_id,
        "a stack still current stays"
    );
    assert_eq!(
        moved.input_sources[&StackColorRole::Green].job_id,
        latest.groups[2].job_id,
        "a family with no stack keeps what it named, and preparing says so"
    );
    let targets = collect_sources(cache.path(), &rebuilt);
    assert!(select_sources(&targets[&psf_stacking::ids::StackTarget(7)], &moved).is_err());
}
