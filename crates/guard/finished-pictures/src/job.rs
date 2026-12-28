//! The job that reads the finished pictures people add and finds their
//! places on the sky. One runner takes them in turn.

use crate::host::{existing, PictureHost, ProjectRow};
use crate::model::{
    Drawn, FinishedPicture, FinishedPictureId, Place, PlacedBy, ProjectKey, StudioSource,
};
use crate::store::{NewFile, PictureStore, StoreError};
use crate::view::projects_of;
use psf_guard_core::job_line::catalog::{CatalogJob, CatalogWork, Step};
use psf_guard_core::sky_preview::SkyTanWcs;
use psf_guard_quality::astrometry::picture::{ExpectedSky, PictureUnsolved};
use psf_stacking::concurrency::{ComputePool, Priority, Stop};
use serde::Serialize;
use std::collections::VecDeque;
use std::marker::PhantomData;
use std::sync::Arc;
use std::time::Instant;

/// The job has one runner, kept under this name.
pub(crate) const RUNNER: &str = "finished-pictures";
const OPENING: &str = "Opening the picture";
/// How far outside its project's targets a picture's center is looked for
/// when it cannot be found anywhere, in degrees.
const AROUND_TARGETS: f64 = 1.5;
/// The widest search around the targets, in degrees.
const WIDEST_SEARCH: f64 = 8.0;

pub struct PlaceWork<H>(PhantomData<fn() -> H>);

#[derive(Default)]
pub struct Queue {
    waiting: VecDeque<FinishedPictureId>,
    /// The picture the runner took last, until its work ends.
    current: Option<FinishedPictureId>,
}

impl Queue {
    pub(crate) fn is_empty(&self) -> bool {
        self.waiting.is_empty() && self.current.is_none()
    }
}

/// What the job does.
#[derive(Debug, Clone, Default)]
pub struct Status {
    pub(crate) running: Option<Running>,
}

#[derive(Debug, Clone)]
pub(crate) struct Running {
    pub picture: FinishedPictureId,
    pub doing: String,
    pub stopping: bool,
}

/// The work a picture has, running or waiting for its turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
pub struct FinishedPictureJob {
    pub queued: bool,
    /// What it does now, such as `Matching its stars`.
    pub doing: String,
    pub stopping: bool,
}

impl<H: PictureHost> CatalogWork for PlaceWork<H> {
    type Host = H;
    type Key = String;
    type Queue = Queue;
    type Status = Status;
    type Item = FinishedPictureId;
    const RUNNER: &'static str = RUNNER;
    const SHUTDOWN_WAITS_FOR: Option<&'static str> = None;

    fn next(_: &H, _: &String, queue: &mut Queue, _: Instant) -> Step<FinishedPictureId> {
        queue.current = queue.waiting.pop_front();
        queue.current.map_or(Step::Exit, Step::Run)
    }

    fn has_work(queue: &Queue) -> bool {
        !queue.waiting.is_empty()
    }

    fn run(
        state: &Arc<H>,
        _: &String,
        job: &CatalogJob<Self>,
        picture: FinishedPictureId,
        stop: &Stop,
    ) {
        run(state, job, picture, stop);
        job.update(|status| status.running = None);
        job.queue().current = None;
    }

    fn runner_failed(queue: &mut Queue, status: &mut Status) {
        *queue = Queue::default();
        status.running = None;
    }
}

/// Reads a picture and finds its place, after those that wait already.
pub(crate) fn ask<H: PictureHost>(state: &Arc<H>, picture: FinishedPictureId) {
    state
        .finished_pictures()
        .jobs
        .request(state, RUNNER, |queue| {
            if !queue.waiting.contains(&picture) {
                queue.waiting.push_back(picture);
            }
        });
}

/// Stops the work on a picture, running or waiting. Returns whether it had
/// any.
pub(crate) fn stop<H: PictureHost>(state: &H, picture: FinishedPictureId) -> bool {
    let Some(job) = state.finished_pictures().jobs.existing(RUNNER) else {
        return false;
    };
    let (mut runs, mut waited) = (false, false);
    job.stop_if(|queue| {
        runs = queue.current == Some(picture);
        let before = queue.waiting.len();
        queue.waiting.retain(|waiting| *waiting != picture);
        waited = queue.waiting.len() != before;
        runs
    });
    job.update(|status| {
        if let Some(running) = &mut status.running
            && running.picture == picture
        {
            running.stopping = true;
        }
    });
    runs || waited
}

/// The work `picture` has.
pub(crate) fn job_of<H: PictureHost>(
    state: &H,
    picture: FinishedPictureId,
) -> Option<FinishedPictureJob> {
    let job = state.finished_pictures().jobs.existing(RUNNER)?;
    if let Some(running) = job
        .status()
        .running
        .filter(|running| running.picture == picture)
    {
        return Some(FinishedPictureJob {
            queued: false,
            doing: running.doing,
            stopping: running.stopping,
        });
    }
    let queue = job.queue();
    let starts = queue.current == Some(picture);
    (starts || queue.waiting.contains(&picture)).then(|| FinishedPictureJob {
        queued: !starts,
        doing: if starts {
            OPENING.into()
        } else {
            "Waiting for another picture".into()
        },
        stopping: false,
    })
}

/// The server started: pictures whose work it lost are taken up again, and
/// uploads that never ended are removed. Call it before the server takes
/// requests. Blocks while it reads the pictures' records.
pub fn server_started<H: PictureHost>(state: &Arc<H>) {
    let Some(store) = existing(&**state) else {
        return;
    };
    store.remove_unfinished_uploads();
    match store.pictures() {
        Ok(pictures) => pictures
            .iter()
            .filter(|picture| picture.is_unfinished())
            .for_each(|picture| ask(state, picture.id)),
        Err(error) => tracing::warn!("The finished pictures could not be listed: {error}"),
    }
}

/// Why work on a picture ended without its place.
enum Ended {
    /// The server is stopping, or a person changed or removed the picture.
    Dropped,
    /// Why, as the picture's page shows it.
    Failed(String),
}

impl From<StoreError> for Ended {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::NotFound => Self::Dropped,
            _ => Self::Failed(error.to_string()),
        }
    }
}

struct Work<'a, H: PictureHost> {
    state: &'a Arc<H>,
    job: &'a CatalogJob<PlaceWork<H>>,
    store: &'a PictureStore,
    stop: &'a Stop,
}

fn run<H: PictureHost>(
    state: &Arc<H>,
    job: &CatalogJob<PlaceWork<H>>,
    id: FinishedPictureId,
    stop: &Stop,
) {
    let Some(store) = existing(&**state) else {
        return;
    };
    // Removed while it waited.
    let Ok(picture) = store.picture(id) else {
        return;
    };
    job.update(|status| {
        status.running = Some(Running {
            picture: id,
            doing: OPENING.into(),
            stopping: false,
        });
    });
    let _interactive =
        state.begin_named_interactive_job(format!("finding the place of {}", picture.name));
    let revision = picture.revision;
    let work = Work {
        state,
        job,
        store: &store,
        stop,
    };
    if let Err(Ended::Failed(why)) = work.place(picture) {
        tracing::info!(picture = %id, "A finished picture was not placed: {why}");
        if let Err(error) = store.finish(id, revision, None, |picture| {
            picture.problem = Some(why);
        }) {
            tracing::warn!("Could not record why a picture was not placed: {error}");
        }
    }
}

impl<H: PictureHost> Work<'_, H> {
    fn doing(&self, doing: impl Into<String>) {
        let doing = doing.into();
        self.job.update(|status| {
            if let Some(running) = &mut status.running {
                running.doing = doing;
            }
        });
    }

    /// Ends the work when it was stopped.
    fn go_on(&self) -> Result<(), Ended> {
        if self.state.shutdown().is_stopping() {
            return Err(Ended::Dropped);
        }
        if self.stop.requested() {
            return Err(Ended::Failed(
                "Stopped before its place on the sky was found.".into(),
            ));
        }
        Ok(())
    }

    /// Records a step of the work on `picture`.
    fn finish(
        &self,
        picture: &FinishedPicture,
        file: Option<NewFile>,
        change: impl FnOnce(&mut FinishedPicture),
    ) -> Result<FinishedPicture, Ended> {
        self.store
            .finish(picture.id, picture.revision, file, change)?
            .ok_or(Ended::Dropped)
    }

    fn place(&self, mut picture: FinishedPicture) -> Result<(), Ended> {
        if let (None, Some(studio)) = (&picture.file, picture.studio.clone()) {
            picture = self.copy_from_studio(&picture, studio)?;
        }
        self.go_on()?;
        let file = picture
            .file
            .as_ref()
            .ok_or_else(|| Ended::Failed("The picture has no file".into()))?;
        let path = self.store.file(picture.id, &file.stored);
        let budget = psf_stacking::concurrency::plan_workers(
            None,
            &self.state.worker_policy(),
            Priority::Interactive,
            None,
        );
        let lease = self
            .state
            .lease_workers(Priority::Interactive, budget.workers);
        let pool = ComputePool::take("finished-picture", lease.workers)
            .map_err(|error| Ended::Failed(error.to_string()))?;
        self.doing(OPENING);
        let original = pool
            .install(|| crate::read::original(&path))
            .map_err(|error| Ended::Failed(format!("The file could not be opened: {error}")))?;
        self.go_on()?;
        if picture.drawn.is_none() {
            self.doing("Drawing it smaller");
            let smaller = pool
                .install(|| original.smaller())
                .map_err(|error| Ended::Failed(format!("It could not be drawn: {error}")))?;
            let stored = self
                .store
                .write_drawn(picture.id, picture.revision, &smaller.jpeg)?;
            picture = self.finish(&picture, None, |picture| {
                picture.drawn = Some(Drawn {
                    stored,
                    width: smaller.width,
                    height: smaller.height,
                    full_width: original.pixels.width(),
                    full_height: original.pixels.height(),
                });
            })?;
        }
        self.go_on()?;
        self.doing("Matching its stars");
        let grid = original.smaller_size();
        let targets = targets_of(&**self.state, &picture.of);
        let (stop, shutdown) = (self.stop.clone(), Arc::clone(self.state.shutdown()));
        let limits =
            seiza::solve::SolveLimits::default().with_cancel(seiza::CancelSignal::new(move || {
                stop.requested() || shutdown.is_stopping()
            }));
        let solved = pool.install(|| {
            self.state.astrometry().solve_picture(
                &original.pixels,
                grid,
                expected_sky(&targets),
                &limits,
            )
        });
        self.go_on()?;
        let solution = solved.map_err(|unsolved| Ended::Failed(why_unsolved(&unsolved)))?;
        let wcs = SkyTanWcs {
            crpix1: solution.crpix.0,
            crpix2: solution.crpix.1,
            crval1: solution.crval.0,
            crval2: solution.crval.1,
            cd11: solution.cd[0][0],
            cd12: solution.cd[0][1],
            cd21: solution.cd[1][0],
            cd22: solution.cd[1][1],
        };
        self.finish(&picture, None, |picture| {
            picture.problem = None;
            picture.place = Some(Place {
                wcs,
                width: grid.0,
                height: grid.1,
                by: PlacedBy::Stars {
                    matched_stars: solution.matched_stars,
                    rms_arcsec: solution.rms_arcsec,
                    away_deg: away_from(&targets, &wcs, grid),
                },
            });
        })?;
        Ok(())
    }

    /// Copies the newest revision of the PSF Studio picture into the
    /// finished picture's folder.
    fn copy_from_studio(
        &self,
        picture: &FinishedPicture,
        studio: StudioSource,
    ) -> Result<FinishedPicture, Ended> {
        self.doing("Getting the picture from PSF Studio");
        let catalog = self
            .state
            .stacks_of(&picture.of.catalog)
            .ok_or_else(|| Ended::Failed("The project's database is not open".into()))?;
        let newest = psf_guard_stack_preview::studio_render::newest_file::newest_file(
            self.state,
            &catalog,
            &studio.document_id,
            &picture.added_by,
            || self.stop.requested() || self.state.shutdown().is_stopping(),
            |detail| {
                self.doing(match detail {
                    "" => "Rendering the PSF Studio picture".into(),
                    detail => format!("Rendering the PSF Studio picture: {detail}"),
                });
            },
        )
        .map_err(|error| {
            Ended::Failed(format!("The PSF Studio picture could not be used: {error}"))
        })?;
        self.go_on()?;
        let newest = newest.ok_or(Ended::Dropped)?;
        let extension = crate::read::kept_extension(&newest.name)
            .ok_or_else(|| Ended::Failed("The PSF Studio export is not an image".into()))?;
        let incoming = self.store.incoming()?;
        std::fs::copy(&newest.path, incoming.path())
            .map_err(|error| Ended::Failed(format!("Copying the picture: {error}")))?;
        let file = NewFile {
            incoming,
            name: format!("{}.{extension}", picture.name),
            extension,
        };
        self.finish(picture, Some(file), |picture| {
            picture.studio = Some(StudioSource {
                document_id: studio.document_id,
                revision: Some(newest.revision),
                left_out: newest.left_out,
            });
        })
    }
}

fn why_unsolved(unsolved: &PictureUnsolved) -> String {
    match unsolved {
        PictureUnsolved::NoStarCatalog => {
            "The star catalog that finds a picture's place is not installed. Install it under \
             Settings › Storage & backups › Reference catalogs, then try again."
                .into()
        }
        PictureUnsolved::NotMatched { stars, reasons } => {
            tracing::info!("No solve matched a finished picture: {reasons}");
            if *stars < 6 {
                "Too few stars were found in it to tell where it lies on the sky.".into()
            } else {
                "Its stars could not be matched to the star catalog.".into()
            }
        }
    }
}

/// The positions, in degrees, of the targets of a picture's project.
fn targets_of<H: PictureHost>(state: &H, of: &ProjectKey) -> Vec<(f64, f64)> {
    let of_project = |project: ProjectRow| {
        state
            .catalog(&project.catalog)?
            .catalog()
            .read_blocking(|conn| {
                let mut statement = conn
                    .prepare("SELECT ra, dec FROM target WHERE projectid = ?1")
                    .map_err(psf_guard_api::error::AppError::db)?;
                let positions = statement
                    .query_map([project.project_id], |row| {
                        Ok(row
                            .get::<_, Option<f64>>(0)?
                            .zip(row.get::<_, Option<f64>>(1)?))
                    })
                    .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
                    .map_err(psf_guard_api::error::AppError::db)?;
                Ok::<_, psf_guard_api::error::AppError>(positions)
            })
            .ok()
    };
    projects_of(state, of)
        .into_iter()
        .filter_map(of_project)
        .flatten()
        .flatten()
        // Target Scheduler keeps right ascension in hours.
        .map(|(hours, dec)| (hours * 15.0, dec))
        .collect()
}

/// The sky around a project's targets.
fn expected_sky(targets: &[(f64, f64)]) -> Option<ExpectedSky> {
    let sum = targets.iter().fold([0.0; 3], |sum, target| {
        let one = unit(*target);
        [sum[0] + one[0], sum[1] + one[1], sum[2] + one[2]]
    });
    let length = sum.iter().map(|part| part * part).sum::<f64>().sqrt();
    if length < 1e-6 {
        return None;
    }
    let center = (
        sum[1].atan2(sum[0]).to_degrees().rem_euclid(360.0),
        (sum[2] / length).asin().to_degrees(),
    );
    let spread = targets
        .iter()
        .map(|target| apart(center, *target))
        .fold(0.0, f64::max);
    Some(ExpectedSky {
        center,
        radius_deg: (spread + AROUND_TARGETS).min(WIDEST_SEARCH),
    })
}

/// How far a picture's center is from the nearest target, in degrees, when
/// no target is in the picture.
fn away_from(targets: &[(f64, f64)], wcs: &SkyTanWcs, grid: (u32, u32)) -> Option<f64> {
    let wcs = seiza::Wcs {
        crval: (wcs.crval1, wcs.crval2),
        crpix: (wcs.crpix1, wcs.crpix2),
        cd: [[wcs.cd11, wcs.cd12], [wcs.cd21, wcs.cd22]],
        sip: None,
    };
    let center = wcs.pixel_to_world(
        (f64::from(grid.0) - 1.0) / 2.0,
        (f64::from(grid.1) - 1.0) / 2.0,
    );
    let reach = apart(center, wcs.pixel_to_world(-0.5, -0.5));
    targets
        .iter()
        .map(|target| apart(center, *target))
        .min_by(f64::total_cmp)
        .filter(|nearest| *nearest > reach)
}

fn unit((ra, dec): (f64, f64)) -> [f64; 3] {
    let (ra, dec) = (ra.to_radians(), dec.to_radians());
    [dec.cos() * ra.cos(), dec.cos() * ra.sin(), dec.sin()]
}

/// The angle between two positions, in degrees.
fn apart(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (a, b) = (unit(a), unit(b));
    let chord = (0..3).map(|at| (a[at] - b[at]).powi(2)).sum::<f64>().sqrt();
    2.0 * (chord / 2.0).min(1.0).asin().to_degrees()
}

#[cfg(test)]
pub(crate) mod tests;
