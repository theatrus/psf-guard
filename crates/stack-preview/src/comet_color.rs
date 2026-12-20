//! Color pictures of a comet over its star field.
//!
//! Each channel of a comet target has two stacks of the same frames: one made
//! on the stars, in which the comet smears along its path, and one made on
//! the comet, in which the stars trail. A comet picture joins them channel
//! by channel before the channels are registered:
//!
//! 1. StarXTerminator removes the stars from both stacks. The star stack's
//!    stars image is its star layer.
//! 2. The starless comet stack moves by the comet's motion from its own
//!    reference frame's time to the reference channel's. Each channel's
//!    reference frame was taken at another time, so without this the
//!    channels' comets would lie apart.
//! 3. `seiza_compose::compose_comet` puts the star layer over the starless
//!    comet, keeping the comet stack's own pixels about the nucleus and
//!    leaving the star layer out along the comet's path.
//!
//! The joined channel has the star stack's sharp stars, so registration,
//! background extraction, color calibration and the stretches run on it as
//! on any channel.
use super::inputs::load_source_frame;
use super::tools::ColorStep;
use super::*;
use crate::host::StackHost;
use psf_stacking::ids::DatabaseId;

/// What a color build joins for a comet picture.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, ts_rs::TS)]
#[ts(rename = "StackColorComet")]
pub struct ColorComet {
    /// The comet, as the minor-body catalog names it.
    pub name: String,
    /// The moment every channel's comet is moved to: the reference
    /// channel's reference frame's mid-exposure, as a Julian date in UTC.
    pub julian_date: f64,
    /// Each channel's stack made on the comet, beside the channel's source,
    /// which is the stack of the same frames made on the stars.
    pub stacks: Vec<ColorCometStack>,
}

/// A channel's stack made on the comet, and where the comet lies in it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, ts_rs::TS)]
#[ts(rename = "StackColorCometStack")]
pub struct ColorCometStack {
    #[serde(flatten)]
    pub source: StackColorSource,
    /// The comet's name, as the stack's card gives it.
    pub name: String,
    pub stacked: psf_stacking::comet::StackedComet,
}

/// The star removals a comet picture runs: one on each channel's star
/// stack and one on its comet stack, each cached under its own source.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct CometJoinPlan {
    config: super::super::rc_astro::RcAstroProcessing,
    schemas: Vec<(String, seiza_stacking::ExternalToolSchema)>,
    chains: BTreeMap<StackColorRole, CometChains>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CometChains {
    stars: Vec<String>,
    comet: Vec<String>,
}

impl CometJoinPlan {
    /// Every cache id the plan's star removals use, in a fixed order, for
    /// the build's identity.
    pub(super) fn identity(&self) -> Vec<&str> {
        self.chains
            .values()
            .flat_map(|chains| chains.stars.iter().chain(&chains.comet))
            .map(String::as_str)
            .collect()
    }

    /// How many star removals the plan runs.
    pub(super) fn units(&self) -> usize {
        self.chains.len() * 2
    }
}

/// How a message names a channel: its label, or its filter.
fn channel_name(source: &StackColorSource) -> &str {
    if source.label.is_empty() {
        &source.filter_name
    } else {
        &source.label
    }
}

/// The comet stack beside each of `sources`, its star stacks: the stack of
/// the same target and filter made on the comet, of the same exposure group
/// when the project splits them, and from the same reference frame when
/// several qualify. Fails, naming the channel, when one has none.
pub(super) fn comet_stacks(
    target: &TargetSources,
    sources: &[StackColorSource],
) -> Result<ColorComet, AppError> {
    let mut stacks = Vec::with_capacity(sources.len());
    for source in sources {
        let source_key = source
            .exposure_group
            .as_ref()
            .map(|group| group.key.as_str());
        let mut candidates =
            target
                .comets
                .iter()
                .filter(|comet| comet.source.filter_name == source.filter_name)
                .filter(|comet| {
                    match comet.source.exposure_group.as_ref().and_then(|group| {
                        psf_guard_core::exposure_groups::comet_base_key(&group.key)
                    }) {
                        // A project that splits exposure groups keys the comet
                        // stack by its star stack's group.
                        Some(Some(base)) => Some(base) == source_key,
                        Some(None) => true,
                        None => false,
                    }
                })
                .collect::<Vec<_>>();
        if candidates.len() > 1 {
            candidates.retain(|comet| comet.source.reference_image_id == source.reference_image_id);
        }
        let comet = match candidates.as_slice() {
            [comet] => (*comet).clone(),
            [] => {
                return Err(AppError::BadRequest(format!(
                    "{} has no stack made on the comet. Build the channel's stacks again: a comet target's channels stack on the comet as well as on the stars.",
                    channel_name(source)
                )))
            }
            _ => {
                return Err(AppError::BadRequest(format!(
                    "{} has several stacks made on the comet. Choose one stack for the channel.",
                    channel_name(source)
                )))
            }
        };
        if comet.stacked.motion.is_none() {
            return Err(AppError::BadRequest(format!(
                "The comet stack of {} does not record the comet's motion. Build the channel's stacks again.",
                channel_name(source)
            )));
        }
        stacks.push(ColorCometStack {
            source: StackColorSource {
                role: source.role,
                ..comet.source
            },
            ..comet
        });
    }
    let first = stacks
        .first()
        .ok_or_else(|| AppError::BadRequest("A comet picture needs channel stacks".into()))?;
    let name = first.name.clone();
    if let Some(other) = stacks.iter().find(|stack| stack.name != name) {
        return Err(AppError::BadRequest(format!(
            "The channels were stacked on different comets: {name} and {}.",
            other.name
        )));
    }
    Ok(ColorComet {
        name,
        julian_date: 0.0,
        stacks,
    })
}

/// The comet picture for `sources`: the comet stack beside each, the
/// moment the comets move to (the reference role's), and the star removals.
pub(super) fn plan(
    database_id: &DatabaseId,
    workers: &psf_guard_workers::workers::Workers,
    target: &TargetSources,
    sources: &[StackColorSource],
    reference_role: StackColorRole,
) -> Result<(ColorComet, CometJoinPlan), AppError> {
    let mut comet = comet_stacks(target, sources)?;
    comet.julian_date = comet
        .stacks
        .iter()
        .find(|stack| stack.source.role == reference_role)
        .and_then(|stack| stack.stacked.motion)
        .map(|motion| motion.julian_date)
        .ok_or_else(|| {
            AppError::BadRequest("A comet picture needs its reference channel".into())
        })?;
    let sxt = super::super::rc_astro::RcAstroProcessing {
        steps: vec![super::super::rc_astro::RcAstroStep {
            provider: "sxt".into(),
            parameters: BTreeMap::new(),
        }],
    };
    let schemas = super::super::rc_astro::schemas_for(workers, &sxt).map_err(|error| {
        AppError::BadRequest(format!(
            "A comet picture removes the stars from each channel's stacks with StarXTerminator, which cannot run: {error}"
        ))
    })?;
    let config = narrowband::separation_config(None, &schemas).map_err(AppError::BadRequest)?;
    let chain = |source: &StackColorSource| {
        super::super::rc_astro::rc_astro_chain_ids(
            database_id,
            &format!(
                "comet-join:{}",
                super::super::stretch::mono_source_key(&source.job_id, source.group_index)
            ),
            &source.artifact_revision,
            &config,
            &schemas,
            None,
        )
    };
    let mut chains = BTreeMap::new();
    for source in sources {
        let stack = comet
            .stacks
            .iter()
            .find(|stack| stack.source.role == source.role)
            .expect("one comet stack for each source");
        chains.insert(
            source.role,
            CometChains {
                stars: chain(source)?,
                comet: chain(&stack.source)?,
            },
        );
    }
    Ok((
        comet,
        CometJoinPlan {
            config,
            schemas,
            chains,
        },
    ))
}

/// Join one channel: `star` is the channel's star stack as loaded, with its
/// `headers`. It becomes the comet over the star field.
pub(super) fn join_channel<S: StackHost>(
    step: ColorStep<'_, S>,
    comet: &ColorComet,
    plan: &CometJoinPlan,
    role: StackColorRole,
    star: &mut LinearImage,
    headers: &[(String, seiza_fits::HeaderValue)],
    gpu: &seiza_stacking::GpuOptions,
) -> Result<(), String> {
    let ColorStep {
        job,
        stack_root,
        progress,
        stop,
    } = step;
    let state = progress.state;
    let phase = StackColorProgressPhase::JoiningComet;
    let stack = comet
        .stacks
        .iter()
        .find(|stack| stack.source.role == role)
        .ok_or_else(|| format!("{} has no comet stack", role.label()))?;
    let chains = plan
        .chains
        .get(&role)
        .ok_or_else(|| format!("{} has no star removal planned", role.label()))?;
    let motion = stack
        .stacked
        .motion
        .ok_or_else(|| format!("The {} comet stack has no motion", role.label()))?;
    let comet_frame = load_source_frame(stack_root, &stack.source)?;
    if (comet_frame.image.width, comet_frame.image.height) != (star.width, star.height) {
        return Err(format!(
            "The {} stacks made on the comet ({}x{}) and on the stars ({}x{}) differ in size. Build the channel's stacks again.",
            role.label(),
            comet_frame.image.width,
            comet_frame.image.height,
            star.width,
            star.height
        ));
    }
    let runner = psf_guard_workers::workers::rc_astro::RcAstroRunner {
        workers: state.workers(),
        person: !job.automatic,
    };
    let remove_stars = |chain: &[String],
                        image: &LinearImage,
                        headers: &[(String, seiza_fits::HeaderValue)],
                        what: &str| {
        stop.check()?;
        let label = format!("Removing the stars from the {} stack {what}", role.label());
        progress.begin(phase, &label, Some(role), None);
        let outcome = super::super::rc_astro::apply_rc_astro(
            runner,
            psf_studio_core::tools::chain::ChainSteps {
                stack_root,
                chain_ids: chain,
                config: &plan.config,
                schemas: &plan.schemas,
            },
            image,
            headers,
            &mut |_, fraction| {
                progress.begin(
                    phase,
                    format!("{label} ({:.0}%)", fraction * 100.0),
                    Some(role),
                    None,
                );
                progress.partial(1, fraction);
            },
            Some(&stop.signal()),
            &mut || stop.check(),
        )?;
        progress.advance(phase, 1);
        Ok::<_, String>(outcome)
    };
    let stars = remove_stars(&chains.stars, star, headers, "made on the stars")?;
    let star_layer = match stars.stars {
        Some(layer) => layer,
        // A tool that keeps no stars image leaves them as the difference.
        None => {
            let mut layer = star.clone();
            for (value, starless) in layer.data.iter_mut().zip(&stars.image.data) {
                *value -= starless;
            }
            layer
        }
    };
    let starless = remove_stars(
        &chains.comet,
        &comet_frame.image,
        &comet_frame.headers,
        "made on the comet",
    )?;
    stop.check()?;
    progress.begin(
        phase,
        format!("Joining the {} comet and stars", role.label()),
        Some(role),
        None,
    );
    let shift = motion.shift_to(comet.julian_date);
    let moved = |image: &LinearImage| {
        if shift == (0.0, 0.0) {
            return Ok(image.clone());
        }
        resample_to_reference_with_gpu(
            image,
            image.width,
            image.height,
            seiza_stacking::SimilarityTransform {
                scale: 1.0,
                rotation_radians: 0.0,
                translation_x: shift.0,
                translation_y: shift.1,
            },
            gpu,
        )
        .map_err(|error| {
            format!(
                "Failed to move the {} comet to the reference channel's time: {error}",
                role.label()
            )
        })
    };
    let layers = seiza_compose::CometLayers::new(
        (
            stack.stacked.nucleus.0 + shift.0,
            stack.stacked.nucleus.1 + shift.1,
        ),
        stack.stacked.path.to_vec(),
        star.width,
        star.height,
    );
    *star = seiza_compose::compose_comet(
        &moved(&comet_frame.image)?,
        &moved(&starless.image)?,
        &star_layer,
        &layers,
    )
    .map_err(|error| {
        format!(
            "Failed to join the {} comet and stars: {error}",
            role.label()
        )
    })?;
    tracing::info!(
        "Stack color {}: joined {} comet and stars, comet moved {:.1}, {:.1} px",
        job.job_id,
        role.label(),
        shift.0,
        shift.1
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use psf_stacking::ids::ImageId;

    fn source(role: StackColorRole, filter: &str, key: &str, reference: i32) -> StackColorSource {
        StackColorSource {
            role,
            filter_name: filter.into(),
            label: filter.into(),
            exposure_group: Some(psf_guard_core::exposure_groups::ExposureGroup {
                key: key.into(),
                label: "30 s".into(),
                min_seconds: Some(30.0),
                max_seconds: Some(30.0),
            }),
            job_id: format!("{filter}-{key}"),
            group_index: 0,
            artifact_revision: "r".into(),
            accepted_frames: 30,
            wbpp: false,
            total_exposure_seconds: Some(900.0),
            reference_image_id: Some(ImageId(reference)),
            sky_orientation: None,
            registration_transform: None,
        }
    }

    fn comet_stack(filter: &str, key: &str, reference: i32) -> ColorCometStack {
        ColorCometStack {
            source: source(StackColorRole::Red, filter, key, reference),
            name: "C/2025 A6 (Lemmon)".into(),
            stacked: psf_stacking::comet::StackedComet::of((10.0, 10.0), [(1.0, 0.0)]).moving(
                psf_stacking::comet::CometMotion {
                    pixels_per_hour: (-176.0, 20.0),
                    julian_date: 2_460_960.75,
                },
            ),
        }
    }

    #[test]
    fn each_star_stack_finds_the_comet_stack_of_its_channel() {
        let target = TargetSources {
            comets: vec![
                comet_stack("R", "exposure-71|comet", 7),
                comet_stack("G", "exposure-31|comet", 3),
                comet_stack("B", "comet", 1),
            ],
            ..TargetSources::default()
        };
        let sources = [
            source(StackColorRole::Red, "R", "exposure-71", 7),
            source(StackColorRole::Green, "G", "exposure-31", 3),
            // A project that stacks every exposure together keys the comet
            // stack "comet" alone.
            source(StackColorRole::Blue, "B", "exposure-1", 1),
        ];
        let comet = comet_stacks(&target, &sources).unwrap();
        assert_eq!(comet.name, "C/2025 A6 (Lemmon)");
        let found = comet
            .stacks
            .iter()
            .map(|stack| (stack.source.role, stack.source.job_id.as_str()))
            .collect::<Vec<_>>();
        assert_eq!(
            found,
            [
                (StackColorRole::Red, "R-exposure-71|comet"),
                (StackColorRole::Green, "G-exposure-31|comet"),
                (StackColorRole::Blue, "B-comet"),
            ]
        );

        // Another exposure group's comet stack is not the channel's.
        let error = comet_stacks(
            &target,
            &[source(StackColorRole::Red, "R", "exposure-9", 7)],
        )
        .unwrap_err();
        assert!(
            matches!(error, AppError::BadRequest(message) if message.contains("no stack made on the comet"))
        );
    }

    #[test]
    fn a_comet_stack_without_its_motion_must_be_built_again() {
        let mut stack = comet_stack("R", "comet", 7);
        stack.stacked.motion = None;
        let target = TargetSources {
            comets: vec![stack],
            ..TargetSources::default()
        };
        let error = comet_stacks(
            &target,
            &[source(StackColorRole::Red, "R", "exposure-71", 7)],
        )
        .unwrap_err();
        assert!(matches!(error, AppError::BadRequest(message) if message.contains("motion")));
    }
}
