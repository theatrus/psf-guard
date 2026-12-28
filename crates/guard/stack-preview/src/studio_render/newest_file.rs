//! A picture's newest revision as one JPEG, PNG or TIFF file, for a feature
//! that keeps a copy of the finished picture.

use super::picture::{self, ExportFormat, Output, Wanted};
use super::{routes, Asked, Request, StatusQuery};
use crate::catalog::StackCatalog;
use crate::StackHost;
use psf_guard_core::preview_generation::GenerationState;
use psf_stacking::concurrency::Priority;
use psf_stacking::ids::ProjectId;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// How often the render is looked at while it is made.
const POLL: Duration = Duration::from_millis(500);

/// The file of a picture's newest revision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewestFile {
    pub path: PathBuf,
    /// A name with the file's extension: `path` may have none.
    pub name: String,
    pub revision: u32,
    /// What the document asks for that the server could not draw. Empty for
    /// an export that PSF Studio made.
    pub left_out: Vec<String>,
}

/// The newest revision of the picture `document_id` as a file: the export
/// PSF Studio saved of that revision when there is one, and otherwise the
/// server's own JPEG, which is rendered now. Blocks until it is ready.
/// `None` when `stopped` turns true first. `doing` is told how far the
/// render is.
pub fn newest_file<S: StackHost>(
    state: &Arc<S>,
    ctx: &Arc<dyn StackCatalog>,
    document_id: &str,
    by: &str,
    stopped: impl Fn() -> bool,
    doing: impl Fn(&str),
) -> Result<Option<NewestFile>, String> {
    let failed = |error: psf_guard_api::error::AppError| error.message();
    let newest = picture::load(&**state, &**ctx, document_id, &Wanted::Newest).map_err(failed)?;
    let picture::Source::Revision(revision) = newest.source else {
        return Err("The picture has no saved revision".into());
    };
    let store = picture::documents(&**state, &**ctx).map_err(failed)?;
    let exported = newest
        .exports
        .iter()
        .rev()
        .filter(|export| export.revision == revision && is_ordinary_image(&export.name))
        .filter_map(|export| Some((store.file_path(&export.sha256).ok()?, &export.name)))
        .find(|(path, _)| path.is_file());
    if let Some((path, name)) = exported {
        return Ok(Some(NewestFile {
            path,
            name: name.clone(),
            revision,
            left_out: Vec::new(),
        }));
    }
    let line = &state.stack_previews().studio_renders;
    let wanted = Wanted::Revision(revision);
    let output = Output::Export(ExportFormat::Jpeg);
    let place = routes::parse_place(None).map_err(failed)?;
    let ask = || {
        line.ask(
            state,
            ctx,
            Request {
                document_id: document_id.to_owned(),
                wanted: wanted.clone(),
                output,
                save_to_project: false,
                place: place.clone(),
                priority: Priority::Interactive,
                by: by.to_owned(),
            },
        )
        .map_err(failed)
    };
    loop {
        // The first request queues the render. One made after it is ready
        // answers with the file.
        if let Asked::Ready(artifact) = ask()? {
            let mut left_out = artifact.sidecar.not_drawn;
            left_out.extend(artifact.sidecar.tools_unavailable);
            return Ok(Some(NewestFile {
                path: artifact.path,
                name: format!("{}.{}", newest.name, ExportFormat::Jpeg.extension()),
                revision,
                left_out,
            }));
        }
        loop {
            if stopped() {
                return Ok(None);
            }
            let status = line
                .status(
                    state,
                    ctx,
                    StatusQuery {
                        document_id,
                        wanted: &wanted,
                        output,
                        place: &place,
                        save_to_project: false,
                    },
                    false,
                )
                .map_err(failed)?;
            match status.state {
                GenerationState::Ready => break,
                GenerationState::Error => {
                    return Err(status
                        .error
                        .unwrap_or_else(|| "The picture could not be rendered".into()))
                }
                _ => {
                    doing(status.detail.as_deref().unwrap_or_default());
                    std::thread::sleep(POLL);
                }
            }
        }
    }
}

/// The name of a project's picture. Not found when the project has no
/// picture with this id.
pub fn picture_name<S: StackHost>(
    state: &S,
    ctx: &dyn StackCatalog,
    document_id: &str,
    project: ProjectId,
) -> Result<String, psf_guard_api::error::AppError> {
    let picture = picture::load(state, ctx, document_id, &Wanted::Newest)?;
    if picture.project_id != project {
        return Err(psf_guard_api::error::AppError::NotFound);
    }
    Ok(picture.name)
}

/// Whether a file of this name is a JPEG, PNG or TIFF.
fn is_ordinary_image(name: &str) -> bool {
    std::path::Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            ["jpg", "jpeg", "png", "tif", "tiff"]
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        })
}

#[cfg(test)]
mod tests {
    use super::is_ordinary_image;

    #[test]
    fn only_ordinary_images_can_stand_for_the_picture() {
        for name in ["a.jpg", "b.JPEG", "c.v2.png", "d.tif", "e.TIFF"] {
            assert!(is_ordinary_image(name), "{name}");
        }
        for name in ["a.avif", "b.fits", "c.xisf", "jpg", ""] {
            assert!(!is_ordinary_image(name), "{name}");
        }
    }
}
