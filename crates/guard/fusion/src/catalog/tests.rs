use super::*;
use crate::host::projects_to_change;
use crate::job::tests::{draft, fuse, server, stacked};
use psf_guard_stack_preview::finished::finished_stacks;
use psf_stacking::ids::TargetId;

#[test]
fn the_catalog_has_a_row_for_each_project_and_target() {
    let folder = tempfile::tempdir().unwrap();
    let state = server(folder.path());
    let projects = projects_to_change(&*state).unwrap();
    let first = projects.create(&draft()).unwrap();
    let second = projects.create(&draft()).unwrap();
    let rows = || {
        projects
            .catalog
            .catalog
            .read_blocking(|conn| {
                Ok::<_, FusionError>(
                    conn.prepare(
                        "SELECT project.Id, project.name, target.Id FROM project
                         JOIN target ON target.projectid = project.Id ORDER BY project.Id",
                    )?
                    .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
                    .collect::<rusqlite::Result<Vec<(ProjectId, String, TargetId)>>>()?,
                )
            })
            .unwrap()
    };
    let of = |project: &FusedProject| {
        (
            project.number,
            project.name.clone(),
            project.targets[0].number,
        )
    };
    assert_eq!(rows(), [of(&first), of(&second)]);
    projects.delete(second.id).unwrap();
    assert_eq!(rows(), [of(&first)]);
}

#[test]
fn fused_stacks_are_listed_as_a_catalog_lists_its_own() {
    let folder = tempfile::tempdir().unwrap();
    let state = server(folder.path());
    let projects = projects_to_change(&*state).unwrap();
    let project = projects.create(&draft()).unwrap();
    stacked(&state, "long", "a", &["Ha", "OIII"]);
    stacked(&state, "short", "b", &["Ha"]);
    fuse(&state, project.id, true);

    let listed = finished_stacks(&*projects.catalog, project.number).unwrap();
    let seen: Vec<_> = listed
        .iter()
        .map(|stack| {
            (
                stack.target,
                stack.target_name.as_str(),
                stack.filter.as_str(),
            )
        })
        .collect();
    let target = StackTarget::from(project.targets[0].number);
    let name = project.targets[0].name.as_str();
    assert_eq!(seen, [(target, name, "H-alpha"), (target, name, "OIII")]);
    assert!(listed.iter().all(|stack| stack.path.is_file()));

    // No frame has a fused stack's grid: its place on the sky is its
    // canvas's.
    let drawn = psf_guard_stack_preview::sky::stacks_for(&*projects.catalog);
    let canvas = psf_studio_core::shared_canvas::canvas_solution(&listed[0].path).unwrap();
    let place = drawn[&target][0].wcs.as_ref().unwrap();
    assert!((place.crval1 - canvas.crval.0).abs() < 1e-9);
    assert!((place.crpix2 - canvas.crpix.1).abs() < 1e-9);

    projects.delete(project.id).unwrap();
    assert!(finished_stacks(&*projects.catalog, project.number)
        .unwrap()
        .is_empty());
}
