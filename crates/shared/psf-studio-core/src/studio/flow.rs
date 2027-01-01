//! PSF Guard's color processing flow as a Studio document, and back.
//!
//! A new document starts as the steps PSF Guard's color previews apply. Each
//! step keeps the settings PSF Guard saved, untouched, so the document turns
//! back into the same settings and the existing pipeline gives the same
//! result from them.
//!
//! The settings are those of a Color processing setup: the JSON form of
//! `StackColorProcessing`. This module reads and writes them as JSON, so it
//! does not depend on the preview pipeline. PSF Guard's own tests hold it to
//! the typed form.

use super::InputName;
use super::{Document, LayerRecord, LayerSource, StageKind, StepKind, StepRecord, StudioError};
use crate::image_steps::Accepts;
use serde_json::{Map, Value};

/// The names of the steps a flow is made of, as a person reads them. They
/// follow the order of PSF Guard's color pipeline.
pub mod flow_operations {
    /// A channel's stack: the source of one band.
    pub const CHANNEL_STACK: &str = "Channel stack";
    /// Smooth background correction of each channel.
    pub const BACKGROUND: &str = "Background extraction";
    /// The inputs take their deconvolution and RC-Astro steps from each
    /// channel's card.
    pub const FOLLOW_CHANNELS: &str = "Inputs follow their channel cards";
    /// Deconvolution of one input channel.
    pub const DECONVOLUTION: &str = "Deconvolution";
    /// One processing tool that sharpens, by a provider such as RC-Astro's
    /// BlurXTerminator or Seiza's sharpen model. Its settings are one step of PSF Guard's tool
    /// chains: `{"provider": "bxt", "parameters": {...}}`. A tool step's
    /// band is an input, or a group of inputs ([`super::stack_groups`]), whose
    /// registered inputs it runs on combined into one color image.
    pub const SHARPENING: &str = "Sharpening";
    /// One processing tool that reduces noise, such as RC-Astro's
    /// NoiseXTerminator or Seiza's noise model.
    pub const NOISE_REDUCTION: &str = "Noise reduction";
    /// One processing tool that removes the stars, such as RC-Astro's
    /// StarXTerminator. The stars it removes are kept as an input.
    pub const STAR_REMOVAL: &str = "Star removal";
    /// One processing tool whose provider this build does not know.
    pub const PROCESSING_TOOL: &str = "Processing tool";
    /// Every tool step's name.
    pub const TOOLS: [&str; 4] = [SHARPENING, NOISE_REDUCTION, STAR_REMOVAL, PROCESSING_TOOL];
    /// Documents written before each tool was a step of its own kept an
    /// input's tools in one step of this name, as a chain
    /// (`{"steps": [...]}`). Opening such a document splits it into one
    /// step per tool.
    pub const RC_ASTRO_INPUT: &str = "Processing tools";
    /// Continuum subtraction and emission amounts.
    pub const EMISSION: &str = "Subtract continuum";
    /// The older step of a color group's tools, or with no band of PSF
    /// Guard's color tools, as a chain. Opening a document splits it into
    /// one tool step per tool, with the group's band.
    pub const RC_ASTRO_COLOR: &str = "Processing tools on color";
    /// Photometric color calibration against Gaia.
    pub const COLOR_CALIBRATION: &str = "Color calibration";
    /// The inputs of a group brought to the levels of one of them, by an
    /// offset and a gain each ([`crate::linear_fit`]), so they combine
    /// while still linear without one tinting the picture. Its band is the
    /// group's; the reference is [`super::fit_reference`].
    pub const LINEAR_FIT: &str = "Linear fit";
    /// The narrowband lines of a set of stacks added together into an
    /// input of its own, the picture's synthetic luminance
    /// ([`crate::line_sum`]). Its band is the input it makes
    /// ([`super::line_sum_input`]).
    pub const LINE_SUM: &str = "Weighted sum";
    /// One display stretch of one channel.
    pub const STRETCH: &str = "Stretch";
    /// The stretch of the stars of red, green and blue, as one linked
    /// display layer: Seiza's star stretch, as PSF Guard's RGB stars use.
    /// Its `amount` is from 0 to 8.
    pub const STAR_STRETCH: &str = "Star stretch";
    /// Narrowband stretches, balance, star masks and green reduction.
    pub const NARROWBAND: &str = "Narrowband balance and stars";
    /// Green down toward the brighter of red and blue, as a narrowband
    /// palette's green excess is taken out: an adjustment layer.
    pub const GREEN_REDUCTION: &str = "Green reduction";
    /// One display stretch of the composed image.
    pub const OUTPUT_STRETCH: &str = "Output stretch";
    /// Settings this build does not know, kept so they are not lost.
    pub const OTHER: &str = "Other settings";
}
use flow_operations as op;

/// The name of the channel that holds `channel` after one Linear step
/// that changes its samples, in a store prepared with that step: a tool, a
/// deconvolution, or a background extraction, which is kept corrected in
/// full. The store's record lists each channel's planes in the order the
/// steps ran.
pub fn step_channel(channel: &str, step: uuid::Uuid) -> String {
    format!("{channel}@step-{step}")
}

/// The step each provider of a processing tool makes, by the provider's
/// key. PSF Guard's providers (`remote_work::steps::PROVIDERS`) list the
/// same, and a test there holds the two together. The order is the order
/// one chain runs its tools in.
pub const TOOL_PROVIDERS: [(&str, &str); 7] = [
    ("graxpert", op::BACKGROUND),
    ("bxt", op::SHARPENING),
    ("sharpen-model", op::SHARPENING),
    ("nxt", op::NOISE_REDUCTION),
    ("noise-model", op::NOISE_REDUCTION),
    ("sxt", op::STAR_REMOVAL),
    ("starless-model", op::STAR_REMOVAL),
];

/// The name of the step that runs a provider's tool.
pub fn tool_operation(provider: &str) -> &'static str {
    TOOL_PROVIDERS
        .iter()
        .find(|(key, _)| *key == provider)
        .map_or(op::PROCESSING_TOOL, |(_, operation)| operation)
}

/// The key of a tool step's setting that runs the tool a second time on the
/// input shifted by half a tile and averages the two, against the seams
/// BlurXTerminator leaves between its tiles. Studio's own: PSF Guard's
/// settings read past it.
pub const SHIFTED_PASS_KEY: &str = "shifted_pass";

/// The key of a star removal step's setting that adds the stars it took
/// out back right after the step, as a layer screened over its result. On
/// unless set to false. A Linear star removal keeps its stars as an input
/// of their own instead.
pub const STARS_SHOWN_KEY: &str = "stars_shown";

/// A layer of the stars the star removal step `step` takes out, screened
/// over what is beneath it, as a stars layer of an input is.
pub fn stars_layer(step: uuid::Uuid) -> LayerRecord {
    let mut layer = LayerRecord::new(
        "Stars it took out",
        LayerSource::Step {
            step,
            frozen: false,
        },
    );
    layer.blend = super::BlendMode::Screen;
    layer
}

/// An adjustment layer that does what `step` does.
pub fn adjustment_layer(step: StepRecord) -> LayerRecord {
    let name = step.kind.name().to_string();
    LayerRecord::new(&name, LayerSource::Adjust { step })
}

/// Whether a step runs one processing tool.
pub fn is_tool_step(step: &StepRecord) -> bool {
    op::TOOLS.contains(&step.kind.name())
}

/// The tool a tool step runs, as one step of PSF Guard's tool chains:
/// `{"provider": ..., "parameters": {...}}`.
pub fn tool_of(step: &StepRecord) -> Option<&Value> {
    match &step.kind {
        StepKind::Operation { settings, .. } if is_tool_step(step) => {
            settings.get("provider").is_some().then_some(settings)
        }
        _ => None,
    }
}

/// A step that runs `tool`, one step of PSF Guard's tool chains. A tool
/// with no settings gets an empty set, so every tool step reads alike. A
/// tool step can go in any stage: in the Linear stage it runs on its
/// input when the store is prepared; as a layer's own step or a Finish
/// step it runs on that layer, or on the picture up to it, as Studio
/// renders them.
///
/// A tool that extracts the background, such as GraXpert, makes a
/// Background extraction step with the tool as its method
/// ([`crate::background_method`]), so the step has a strength and its
/// place in the order as any background extraction has.
pub fn tool_step(mut tool: Value) -> StepRecord {
    // Chains written by older builds name the provider `tool`.
    if tool.get("provider").is_none()
        && let Some(provider) = tool.get("tool").cloned()
    {
        tool["provider"] = provider;
    }
    if let Some(tool) = tool.as_object_mut() {
        tool.remove("tool");
        tool.entry("parameters")
            .or_insert_with(|| Value::Object(Map::new()));
    }
    let provider = tool["provider"].as_str().unwrap_or_default().to_string();
    if tool_operation(&provider) == op::BACKGROUND {
        let mut settings = serde_json::json!({ "config": {} });
        settings[crate::background_method::TOOL_KEY] = tool;
        return operation(op::BACKGROUND, Accepts::Linear, &settings);
    }
    operation(tool_operation(&provider), Accepts::Either, &tool)
}

/// Whether a Linear step changes the samples of `channel` when a store is
/// prepared: a tool step or a deconvolution of the input, of its group or
/// of every input, or a Background extraction step for every input or for
/// this one. The stars a star removal took out are an input like any other,
/// though no background is extracted from them; a line with its continuum
/// subtracted is changed by none, and neither is a part a star removal
/// kept apart from the stars, such as their halos.
pub fn changes_input(step: &StepRecord, channel: &str) -> bool {
    // A line with its continuum subtracted is made after the Linear steps,
    // from its input's last state.
    if channel.is_line() {
        return false;
    }
    // A sum is made after the Linear steps too, by its own step, and no
    // tool runs on it.
    if channel.is_sum() || step.kind.name() == op::LINE_SUM {
        return step.kind.name() == op::LINE_SUM && step.band.as_deref() == Some(channel);
    }
    // A part a star removal kept apart from the stars is made by that
    // removal, and no Linear step runs on it.
    if channel.is_star_part() {
        return false;
    }
    let stars = channel.is_stars();
    let band = step.band.as_deref();
    let of_group =
        |band: &str| super::input_group_of(channel).is_some_and(|(group, _)| group == band);
    if step.kind.name() == op::BACKGROUND {
        // Preparing a store extracts the background of the stacks only.
        return !stars && band.is_none_or(|band| band == channel || of_group(band));
    }
    if step.kind.name() == op::LINEAR_FIT {
        // Each stack of the group, the reference among them: its samples
        // stay, and the others are read against it.
        return !stars && band.is_some_and(of_group);
    }
    if !is_tool_step(step) && step.kind.name() != op::DECONVOLUTION {
        return false;
    }
    // A tool or a deconvolution for every input runs on each input, the
    // stars taken out of each among them.
    band.is_none_or(|band| band == channel || of_group(band))
}

/// What the document asks of color calibration, as preparing a store reads
/// it: `Null` when it asks for the default (no Color calibration step, or
/// one that is on with the default settings), `"off"` when the step is off,
/// and else the step's settings. A store prepared for one value is out of
/// date for another. The default is `Null` so that stores prepared before
/// this was recorded are not taken for out of date.
pub fn calibration_settings(document: &Document) -> Value {
    let Some(step) = document
        .stage(StageKind::Linear)
        .steps
        .iter()
        .find(|step| step.kind.name() == op::COLOR_CALIBRATION)
    else {
        return Value::Null;
    };
    if !step.enabled {
        return Value::from("off");
    }
    let StepKind::Operation { settings, .. } = &step.kind else {
        return Value::Null;
    };
    // Each setting the step leaves out has its starting value, as
    // preparing reads it.
    let asked = super::filled_settings(op::COLOR_CALIBRATION, settings);
    if asked == super::filled_settings(op::COLOR_CALIBRATION, &Value::Null) {
        Value::Null
    } else {
        asked
    }
}

/// The Star stretch step that stretches the stars `stars`, such as
/// `red@stars`: a Star stretch of those stars alone, or else one of their
/// group, which stretches the group's stars together so each star keeps its
/// color. An enabled step comes before a disabled one.
pub fn star_stretch_step<'a>(document: &'a Document, stars: &str) -> Option<&'a StepRecord> {
    let group = super::input_group_of(stars).map(|(group, _)| group);
    let steps = &document.stage(StageKind::Stretch).steps;
    let of = |band: &str| -> Vec<&'a StepRecord> {
        steps
            .iter()
            .filter(|step| {
                step.kind.name() == op::STAR_STRETCH && step.band.as_deref() == Some(band)
            })
            .collect()
    };
    let mut found = of(stars);
    if let Some(group) = &group {
        found.extend(of(group));
    }
    found
        .iter()
        .find(|step| step.enabled)
        .or(found.first())
        .copied()
}

/// The stars a Star stretch step stretches together, by their names: the
/// stars its band names, or each of the group its band names.
pub fn star_stretch_members(step: &StepRecord) -> Vec<String> {
    match step.band.as_deref() {
        Some(band) => super::input_group_members(band).unwrap_or_else(|| vec![band.to_string()]),
        None => Vec::new(),
    }
}

/// Whether the stars a star removal takes out of `channel` are kept linear
/// in the store, for PSF Studio to stretch with a Star stretch as it draws:
/// an enabled Star stretch stretches them ([`star_stretch_step`]), and an
/// enabled star removal changes the channel. Otherwise a channel stretched
/// by the layered stretch has its stars stretched with it when the store is
/// prepared.
pub fn stars_follow_star_stretch(document: &Document, channel: &str) -> bool {
    star_stretch_step(document, &stars_channel(channel)).is_some_and(|step| step.enabled)
        && document.stage(StageKind::Linear).steps.iter().any(|step| {
            step.enabled && step.kind.name() == op::STAR_REMOVAL && changes_input(step, channel)
        })
}

/// The Linear steps that preparing a store runs for `channel`, in order:
/// each that is on and [`changes_input`]. Each is listed with its id,
/// name, band and settings, so a store's record of them tells whether the
/// document has moved on since. The strength of a Background extraction
/// step is left out when no step after it changes the input and the store
/// bakes nothing from the input's last state: the canvas then applies that
/// strength itself. A layered stretch or continuum subtraction is made from
/// the last state when the store is prepared ([`bakes_last_state`]), so a
/// change of strength needs the store prepared again.
pub fn input_program(document: &Document, channel: &str) -> Vec<Value> {
    let steps: Vec<&StepRecord> = document
        .stage(StageKind::Linear)
        .steps
        .iter()
        .filter(|step| step.enabled && changes_input(step, channel))
        .collect();
    let baked = bakes_last_state(document, channel);
    // A stack read with its empty edges kept gives other samples than one
    // read without them, so the store records the choice. A stack read
    // the usual way has no entry, as before the choice existed.
    let kept = (channel.is_stack() && keeps_empty_edges(document, channel)).then(|| {
        serde_json::json!({
            "operation": op::CHANNEL_STACK,
            "settings": "empty edges kept",
        })
    });
    // The stack of short exposures joined into this one, which the store's
    // key counts as well ([`short_exposures`]).
    let short = channel
        .is_stack()
        .then(|| short_exposures(document, channel))
        .flatten()
        .map(|from| {
            serde_json::json!({
                "operation": op::CHANNEL_STACK,
                SHORT_EXPOSURES_KEY: from,
            })
        });
    kept.into_iter()
        .chain(short)
        .chain(
            steps
                .iter()
                .enumerate()
                .map(|(at, step)| program_entry(step, at + 1 == steps.len(), baked)),
        )
        // Whether the stars are kept linear for the Star stretch decides
        // how the store holds them, so turning the Star stretch on or off
        // asks for the store to be prepared again. Its amount is drawn
        // live, so it is left out.
        .chain(stars_follow_star_stretch(document, channel).then(|| {
            serde_json::json!({
                "operation": op::STAR_STRETCH,
                "settings": "stars kept linear",
            })
        }))
        .collect()
}

/// One step of an input's program, as [`input_program`] lists it. `last`
/// says the step is the last that changes the input, and `baked` that the
/// store bakes a plane from the input's last state.
fn program_entry(step: &StepRecord, last: bool, baked: bool) -> Value {
    let mut settings = match &step.kind {
        StepKind::Operation { settings, .. } => settings.clone(),
        StepKind::Heal { .. } => Value::Null,
    };
    // A strength in full is left out too: stores prepared before the
    // strength was recorded made their planes at it, so they are not
    // asked to run again for it.
    if step.kind.name() == op::BACKGROUND
        && last
        && (!baked
            || settings["strength"]
                .as_f64()
                .is_none_or(|strength| strength >= 1.0))
        && let Some(settings) = settings.as_object_mut()
    {
        settings.remove("strength");
    }
    let mut entry = serde_json::json!({
        "step": step.id.to_string(),
        "operation": step.kind.name(),
        "band": step.band,
        "settings": settings,
    });
    // A tool's or a deconvolution's painted mask changes what the step
    // leaves, so the store records it; with none, the entry is as before
    // masks were kept.
    if let Some(super::MaskRecord::Painted(mask)) = &step.mask
        && !mask.is_empty()
        && (is_tool_step(step) || step.kind.name() == op::DECONVOLUTION)
    {
        entry["mask"] = serde_json::to_value(mask).unwrap_or_default();
    }
    entry
}

/// Whether preparing a store makes a plane from `channel` in its last
/// linear state, with a last background correction at its strength:
///
/// - when one of the channel's stretches is a layered stretch, which is
///   resolved over the whole image and stored stretched;
/// - when continuum subtraction is on and the channel is a line it
///   subtracts, or the broadband under such a line: red under H-alpha and
///   SII, green and blue under OIII. Subtraction by star colors also reads
///   green under H-alpha and SII, and by a galaxy's colors all three;
/// - when the channel is an input that a Weighted sum step that is on adds
///   into a sum of its set.
pub fn bakes_last_state(document: &Document, channel: &str) -> bool {
    use crate::color::{
        role_name, ContinuumMode, EmissionProcessing, StackColorRole, StackStretchRequest,
    };
    let channels = document.channels();
    let summed = document.stage(StageKind::Linear).steps.iter().any(|step| {
        step.enabled
            && step.kind.name() == op::LINE_SUM
            && step.band.as_deref().is_some_and(|sum| {
                sum_inputs(sum, &channels)
                    .is_some_and(|inputs| inputs.iter().any(|input| input == channel))
            })
    });
    if summed {
        return true;
    }
    let settings_of = |step: &StepRecord| match &step.kind {
        StepKind::Operation { settings, .. } if step.enabled => Some(settings.clone()),
        _ => None,
    };
    let layered = document
        .stage(StageKind::Stretch)
        .steps
        .iter()
        .filter(|step| step.kind.name() == op::STRETCH && step.band.as_deref() == Some(channel))
        .filter_map(settings_of)
        .filter_map(|settings| serde_json::from_value::<StackStretchRequest>(settings).ok())
        .any(|stretch| {
            matches!(
                stretch.model,
                seiza_stretch::StretchModel::Layered(_)
                    | seiza_stretch::StretchModel::LayeredHdr(_)
            )
        });
    if layered {
        return true;
    }
    // The last continuum subtraction that is on, as the store's settings
    // take it.
    let Some(emission) = document
        .stage(StageKind::Linear)
        .steps
        .iter()
        .rev()
        .filter(|step| step.kind.name() == op::EMISSION)
        .filter_map(settings_of)
        .find_map(|settings| serde_json::from_value::<EmissionProcessing>(settings).ok())
    else {
        return false;
    };
    if emission.mode == ContinuumMode::Off {
        return false;
    }
    emission.lines.keys().any(|line| {
        let Ok(name) = role_name(*line) else {
            return false;
        };
        if !channels.contains(&name) {
            return false;
        }
        let under = match emission.by_color() {
            Some(color) => color.references(*line),
            None if *line == StackColorRole::Oiii => {
                vec![StackColorRole::Green, StackColorRole::Blue]
            }
            None => vec![StackColorRole::Red],
        };
        name == channel
            || under
                .iter()
                .any(|role| role_name(*role).is_ok_and(|under| under == channel))
    })
}

/// The color group PSF Guard's color tools run on in a document with
/// `channels`: red, green and blue when it has two of them, else the
/// narrowband lines.
fn color_tools_group(channels: &[String]) -> &'static str {
    let present = |members: &[&str]| {
        members
            .iter()
            .filter(|member| channels.iter().any(|channel| channel == *member))
            .count()
    };
    let mut groups = super::stack_groups();
    let first = groups.next().map_or("rgb", |(group, _)| group);
    super::stack_groups()
        .find(|(_, members)| present(members) >= 2)
        .map_or(first, |(group, _)| group)
}

/// The tool steps one chain of PSF Guard's settings makes, in its order.
fn tool_steps(chain: &Value, band: Option<&str>) -> Vec<StepRecord> {
    chain["steps"]
        .as_array()
        .map(|tools| {
            tools
                .iter()
                .map(|tool| {
                    let step = tool_step(tool.clone());
                    match band {
                        Some(band) => step.for_band(band),
                        None => step,
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The id of the `index`th tool step split from the step `old`: the old
/// id for the first, and for each later one the old id with its last bytes
/// changed by the index. Every program that opens the document gives the
/// split steps the same ids, so a store prepared from a document finds the
/// steps the app split from it.
fn split_id(old: uuid::Uuid, index: usize) -> uuid::Uuid {
    if index == 0 {
        return old;
    }
    let mut bytes = *old.as_bytes();
    bytes[14] ^= 0xa5;
    bytes[15] ^= index as u8;
    uuid::Uuid::from_bytes(bytes)
}

/// Splits each step that kept a chain of tools, as documents did before
/// each tool was a step, into one step per tool, in its place and in the
/// chain's order. The first keeps the old step's id, so a selection or a
/// record of it still finds it, and the others get ids made from it
/// ([`split_id`]); each keeps whether it was on. PSF Guard's
/// color tools, which had no band, take the color group they run on.
pub fn split_tool_chains(document: &mut Document) {
    let channels = document.channels();
    let legacy: Vec<(usize, StepRecord)> = document
        .stage(StageKind::Linear)
        .steps
        .iter()
        .enumerate()
        .filter(|(_, step)| [op::RC_ASTRO_INPUT, op::RC_ASTRO_COLOR].contains(&step.kind.name()))
        .map(|(at, step)| (at, step.clone()))
        .collect();
    for (at, old) in legacy.into_iter().rev() {
        let StepKind::Operation { settings, .. } = &old.kind else {
            continue;
        };
        let band = match (&old.band, old.kind.name()) {
            (Some(band), _) => band.clone(),
            (None, _) => color_tools_group(&channels).to_string(),
        };
        let mut steps = tool_steps(settings, Some(&band));
        for (index, step) in steps.iter_mut().enumerate() {
            step.enabled = old.enabled;
            step.id = split_id(old.id, index);
        }
        document.remove_step(old.id);
        for (offset, step) in steps.into_iter().enumerate() {
            let _ = document.insert_step(StageKind::Linear, at + offset, step);
        }
    }
}

/// The places, in their stage, of the steps listed for `channel` in the
/// stage `step` is in, and the place of `step` among them.
fn places_in_stage(
    document: &Document,
    step: uuid::Uuid,
    channel: &str,
) -> Option<(StageKind, Vec<usize>, usize)> {
    let (stage, _) = document.step(step)?;
    let listed: Vec<uuid::Uuid> = super::input_steps(document, channel)
        .into_iter()
        .map(|listed| listed.id)
        .collect();
    let steps = &document.stage(stage).steps;
    let positions: Vec<usize> = steps
        .iter()
        .enumerate()
        .filter(|(_, other)| listed.contains(&other.id))
        .map(|(at, _)| at)
        .collect();
    let here = positions.iter().position(|at| steps[*at].id == step)?;
    Some((stage, positions, here))
}

/// Moves a step one place earlier or later among the steps listed for
/// `channel` in its stage: past the step before or after it there. A Linear
/// step stays among the Linear steps and a Stretch step among the
/// stretches, since every Linear step runs before any stretch. A store
/// prepared after the move runs the steps in the new order, so a tool can
/// run before or after the background extraction. Returns whether the step
/// moved; the first step does not move earlier, nor the last later.
pub fn move_linear_step(
    document: &mut Document,
    step: uuid::Uuid,
    channel: &str,
    later: bool,
) -> bool {
    let Some((_, positions, here)) = places_in_stage(document, step, channel) else {
        return false;
    };
    let target = if later {
        positions.get(here + 1).copied()
    } else {
        here.checked_sub(1).map(|before| positions[before])
    };
    match target {
        Some(target) => document.move_step(step, target),
        None => false,
    }
}

/// Where in its stage `step` goes when dropped beside `target` among the
/// steps listed for `channel`: right after `target` in the order the steps
/// run when `after`, else right before it. The tree lists the last step to
/// run on top, so `after` is a drop in the gap above `target`'s row.
///
/// Returns `None` when the drop is refused or would change nothing: both
/// steps must be listed for `channel` in one stage, and `step` must not
/// already be in that place.
pub fn input_step_drop_index(
    document: &Document,
    step: uuid::Uuid,
    channel: &str,
    target: uuid::Uuid,
    after: bool,
) -> Option<usize> {
    if step == target {
        return None;
    }
    let (stage, positions, here) = places_in_stage(document, step, channel)?;
    let (target_stage, _, there) = places_in_stage(document, target, channel)?;
    if stage != target_stage {
        return None;
    }
    // Already next to `target` on that side.
    if (after && here == there + 1) || (!after && here + 1 == there) {
        return None;
    }
    // `move_step` takes the index in the stage once `step` is taken out.
    let target_at = positions[there] - usize::from(positions[here] < positions[there]);
    Some(target_at + usize::from(after))
}

/// Moves `step` beside `target` among the steps listed for `channel`, as a
/// drop in the gap above or below `target`'s row does: right after `target`
/// in the order the steps run when `after`, else right before it. See
/// [`input_step_drop_index`]. Returns whether the step moved.
pub fn move_input_step_beside(
    document: &mut Document,
    step: uuid::Uuid,
    channel: &str,
    target: uuid::Uuid,
    after: bool,
) -> bool {
    match input_step_drop_index(document, step, channel, target, after) {
        Some(index) => document.move_step(step, index),
        None => false,
    }
}

/// The order of what tools do, as one chain runs them: sharpening, noise
/// reduction, star removal.
fn tool_rank(operation: &str) -> usize {
    op::TOOLS
        .iter()
        .position(|other| *other == operation)
        .unwrap_or(op::TOOLS.len())
}

/// Where a new tool step of `operation` for `band` goes in the Linear
/// stage. Among the band's tool steps, it goes before the first that does
/// something later in a chain's order, and else after the last. A band with
/// none takes it after its deconvolution, and else before the first
/// Background extraction step, so a new tool runs on the stack as it came,
/// as PSF Guard's color previews run them. A person can move it after.
pub fn new_tool_step_index(document: &Document, band: &str, operation: &str) -> usize {
    let steps = &document.stage(StageKind::Linear).steps;
    let own: Vec<usize> = steps
        .iter()
        .enumerate()
        .filter(|(_, step)| is_tool_step(step) && step.band.as_deref() == Some(band))
        .map(|(at, _)| at)
        .collect();
    if let Some(later) = own
        .iter()
        .find(|at| tool_rank(steps[**at].kind.name()) > tool_rank(operation))
    {
        return *later;
    }
    if let Some(last) = own.last() {
        return last + 1;
    }
    // A tool on stars follows the last star removal that takes them out:
    // of the input, or of its color group.
    if let Some(of) = band.stars_of() {
        let takes_out = |other: &str| {
            other == of
                || super::input_group_of(of).is_some_and(|(group, _)| group == other)
                || super::input_group_members(of)
                    .is_some_and(|members| members.iter().any(|member| member == other))
        };
        return steps
            .iter()
            .rposition(|step| {
                step.kind.name() == op::STAR_REMOVAL && step.band.as_deref().is_some_and(takes_out)
            })
            .map_or(steps.len(), |at| at + 1);
    }
    // A group's tool follows its members' own tools.
    let members = super::input_group_members(band).unwrap_or_else(|| vec![band.to_string()]);
    let after_members = steps
        .iter()
        .rposition(|step| {
            (is_tool_step(step) || step.kind.name() == op::DECONVOLUTION)
                && step
                    .band
                    .as_deref()
                    .is_some_and(|other| members.iter().any(|member| member == other))
        })
        .map(|at| at + 1);
    let background = steps
        .iter()
        .position(|step| step.kind.name() == op::BACKGROUND);
    match (after_members, background) {
        (Some(after), _) => after,
        (None, Some(background)) => background,
        (None, None) => steps
            .iter()
            .position(|step| [op::EMISSION, op::COLOR_CALIBRATION].contains(&step.kind.name()))
            .unwrap_or(steps.len()),
    }
}

/// The setting of a Linear fit step that names the input the group's
/// others are fitted to, by the stack's role: `ha`, or `green`. A step
/// without it fits to the group's usual reference ([`usual_fit_reference`]).
pub const FIT_REFERENCE_KEY: &str = "reference";

/// The input a group of stacks is fitted to unless a person chooses
/// another: the middle of the group's inputs, which is green for red,
/// green and blue and H-alpha for the lines. `None` for a name that is no
/// group of stacks.
pub fn usual_fit_reference(group: &str) -> Option<&'static str> {
    let (_, members) = super::stack_groups().find(|(name, _)| *name == group)?;
    Some(members[members.len() / 2])
}

/// The input a Linear fit step for the group `band` with `settings` fits
/// the group's others to, among `channels`. It is the input the step's
/// **Fit to** setting names ([`FIT_REFERENCE_KEY`]) when the picture has
/// it, or else the group's usual reference ([`usual_fit_reference`]), or
/// else the first of the group's inputs the picture has. `None` for a band
/// that is no group of stacks, or with fewer than two of its inputs.
pub fn fit_reference(band: &str, settings: &Value, channels: &[String]) -> Option<String> {
    let (group, number) = band.role_and_number();
    let usual = usual_fit_reference(group)?;
    let present: Vec<String> = super::input_group_members(band)?
        .into_iter()
        .filter(|member| channels.contains(member))
        .collect();
    if present.len() < 2 {
        return None;
    }
    let chosen = settings[FIT_REFERENCE_KEY].as_str();
    chosen
        .into_iter()
        .chain([usual])
        .map(|role| super::numbered(role, number))
        .find(|input| present.contains(input))
        .or_else(|| present.first().cloned())
}

/// The setting of an input's Channel stack step that says what preparing
/// the picture does with the stack's empty edges
/// ([`crate::empty_edges`]): [`EMPTY_EDGES_LEFT_OUT`], or
/// [`EMPTY_EDGES_KEPT`]. A step without it leaves them out.
pub const EMPTY_EDGES_KEY: &str = "empty_edges";
/// The empty edges of the stack are given no sample, so no measurement
/// reads them and the automatic crop removes them.
pub const EMPTY_EDGES_LEFT_OUT: &str = "leave_out";
/// The stack is read as it is: its zeros are pixels of the picture.
pub const EMPTY_EDGES_KEPT: &str = "keep";

/// The Channel stack step of the input `channel`, or of the input its
/// stars or its line were taken from.
pub fn source_step<'a>(document: &'a Document, channel: &str) -> Option<&'a StepRecord> {
    let stack = channel.stack();
    document
        .stage(StageKind::Sources)
        .steps
        .iter()
        .find(|step| step.kind.name() == op::CHANNEL_STACK && step.band.as_deref() == Some(stack))
}

/// Whether the stack of the input `channel` is read with its empty edges
/// as they are ([`EMPTY_EDGES_KEPT`]), which a person chose for it.
pub fn keeps_empty_edges(document: &Document, channel: &str) -> bool {
    source_step(document, channel).is_some_and(|step| match &step.kind {
        StepKind::Operation { settings, .. } => settings[EMPTY_EDGES_KEY] == EMPTY_EDGES_KEPT,
        StepKind::Heal { .. } => false,
    })
}

/// The setting of an input's Channel stack step that names another stack
/// of the same channel, made of shorter exposures. Preparing the picture
/// fills this stack's saturated parts from it
/// ([`crate::short_exposures`]). A step without it joins nothing.
pub const SHORT_EXPOSURES_KEY: &str = "short_exposures";

/// The input whose shorter exposures fill the saturated parts of the stack
/// `channel` ([`SHORT_EXPOSURES_KEY`]): another of the picture's stacks of
/// the same channel.
pub fn short_exposures(document: &Document, channel: &str) -> Option<String> {
    let StepKind::Operation { settings, .. } = &source_step(document, channel)?.kind else {
        return None;
    };
    let from = settings[SHORT_EXPOSURES_KEY].as_str()?;
    short_exposures_offered(document, channel)
        .into_iter()
        .find(|input| input == from)
}

/// The inputs that may fill the saturated parts of the stack `channel`:
/// the picture's other stacks of the same channel, but not the set made on
/// a comet, where the stars are trails.
pub fn short_exposures_offered(document: &Document, channel: &str) -> Vec<String> {
    let stack = channel.stack();
    let on_comet = |input: &str| document.comet_set == Some(input.role_and_number().1);
    if on_comet(stack) {
        return Vec::new();
    }
    document
        .channels()
        .into_iter()
        .filter(|input| {
            input.is_stack() && input != stack && input.role() == stack.role() && !on_comet(input)
        })
        .collect()
}

/// The line a sum of lines is named for and brought to the level of:
/// H-alpha.
pub const LINE_SUM_LEVEL: &str = "ha";

/// The stack a super luminance is named for and fitted to: luminance. The
/// sum adds luminance, red, green and blue.
pub const SUPER_LUMINANCE_LEVEL: &str = "luminance";

/// The stack a sum of red, green and blue is named for and fitted to, in a
/// picture with no luminance stack: red.
pub const COLOR_SUM_LEVEL: &str = "red";

/// The name of the sum named for the stack with the role `level`, of set
/// `number` of a picture's stacks, counted from 1: `luminance@sum`,
/// `luminance.2@sum`.
pub fn sum_input(level: &str, number: u32) -> String {
    super::made_input(&super::numbered(level, number), super::Made::Sum)
}

/// The name of the input that holds the sum of the narrowband lines of set
/// `number` of a picture's stacks, counted from 1: `ha@sum`, `ha.2@sum`.
pub fn line_sum_input(number: u32) -> String {
    sum_input(LINE_SUM_LEVEL, number)
}

/// The sum of the broadband stacks of set `number` that `channels` can
/// fill: the super luminance, `luminance@sum`, when the set has a
/// luminance stack and a color stack, and otherwise the sum of red, green
/// and blue, `red@sum`, when it has red and another color.
pub fn broadband_sum_input(channels: &[String], number: u32) -> Option<String> {
    [SUPER_LUMINANCE_LEVEL, COLOR_SUM_LEVEL]
        .into_iter()
        .map(|level| sum_input(level, number))
        .find(|sum| sum_inputs(sum, channels).is_some())
}

/// The inputs the sum `sum` adds together, among `channels`, the stacks of
/// its set that the picture has:
///
/// - `ha@sum`: the narrowband lines, in the order of their group;
/// - `luminance@sum`: luminance, then red, green and blue;
/// - `red@sum`: red, green and blue.
///
/// `None` for a name that is no sum, and when the picture lacks the stack
/// the sum is named for or has no second stack to add to it.
pub fn sum_inputs(sum: &str, channels: &[String]) -> Option<Vec<String>> {
    if !sum.is_sum() {
        return None;
    }
    let level = sum.made_from()?;
    let (role, number) = level.role_and_number();
    let members: Vec<String> = match role {
        LINE_SUM_LEVEL | COLOR_SUM_LEVEL => super::input_group_of(level)?.1,
        SUPER_LUMINANCE_LEVEL => {
            let color = super::numbered(COLOR_SUM_LEVEL, number);
            std::iter::once(level.to_string())
                .chain(super::input_group_of(&color)?.1)
                .collect()
        }
        _ => return None,
    };
    let inputs: Vec<String> = members
        .into_iter()
        .filter(|member| channels.contains(member))
        .collect();
    (inputs.len() >= 2 && inputs.iter().any(|input| input == level)).then_some(inputs)
}

/// The name of the channel that holds `channel` after its stretches, for a
/// channel whose stretches need the whole image, as the layered stretch
/// does. A store holds it so a canvas can draw the result as it is.
pub fn stretched_channel(channel: &str) -> String {
    format!("{channel}@stretched")
}

/// The name of the channel that holds the stars a star removal tool took
/// out of `channel`.
pub fn stars_channel(channel: &str) -> String {
    super::made_input(channel, super::Made::Stars)
}

/// The settings keys this module turns into steps.
const KNOWN_KEYS: [&str; 11] = [
    "input_processing",
    "background_extraction",
    "input_deconvolutions",
    "input_rc_astro",
    "emission",
    "color_rc_astro",
    "color_calibration",
    "input_stretches",
    "narrowband",
    "output_stretches",
    "__unused",
];

fn refuse(reason: impl Into<String>) -> StudioError {
    StudioError::Document(reason.into())
}

fn operation(name: &str, accepts: Accepts, settings: &Value) -> StepRecord {
    StepRecord::new(StepKind::Operation {
        operation: name.to_string(),
        accepts,
        settings: settings.clone(),
    })
}

/// The stretches a channel that the setup did not save gets: the treatment
/// every saved channel shares, when they share one.
fn shared_stretches(stretches: &Map<String, Value>) -> Option<&Value> {
    let mut values = stretches.values();
    let first = values.next()?;
    values.all(|other| other == first).then_some(first)
}

/// Builds a document from a Color processing setup's settings, for the
/// channels of one color card.
///
/// `channels` are the card's channels by PSF Guard's role names, such as
/// `luminance` or `ha`, in the order the layers stack, bottom first.
pub fn document_from_color_setup(
    name: &str,
    settings: &Value,
    channels: &[&str],
) -> Result<Document, StudioError> {
    let settings = settings
        .as_object()
        .ok_or_else(|| refuse("a processing setup's settings are a JSON object"))?;
    let mut document = Document::new(name);
    let mut add = |stage: StageKind, step: StepRecord| {
        document
            .insert_step(stage, usize::MAX, step)
            .map_err(|error| refuse(format!("a setup step does not fit its stage: {error}")))
    };
    let per_channel = |key: &str| -> Result<Vec<(&String, &Value)>, StudioError> {
        match settings.get(key) {
            None | Some(Value::Null) => Ok(Vec::new()),
            Some(Value::Object(map)) => {
                // Sorted by channel, so the order of the steps does not
                // follow the order the settings happened to be written in.
                let mut entries: Vec<_> = map.iter().collect();
                entries.sort_by(|a, b| a.0.cmp(b.0));
                Ok(entries)
            }
            Some(_) => Err(refuse(format!("{key} is a map from channel to settings"))),
        }
    };

    for channel in channels {
        add(
            StageKind::Sources,
            operation(op::CHANNEL_STACK, Accepts::Linear, &Value::Null).for_band(channel),
        )?;
    }

    // The Linear stage, in the order the pipeline's phases run: each
    // input's own tools first, then the background, which is fitted on
    // their result.
    if let Some(mode) = settings.get("input_processing").filter(|v| !v.is_null()) {
        add(
            StageKind::Linear,
            operation(op::FOLLOW_CHANNELS, Accepts::Linear, mode),
        )?;
    }
    for (channel, config) in per_channel("input_deconvolutions")? {
        add(
            StageKind::Linear,
            operation(op::DECONVOLUTION, Accepts::Linear, config).for_band(channel),
        )?;
    }
    for (channel, config) in per_channel("input_rc_astro")? {
        for step in tool_steps(config, Some(channel)) {
            add(StageKind::Linear, step)?;
        }
    }
    if let Some(background) = settings
        .get("background_extraction")
        .filter(|v| !v.is_null())
    {
        add(
            StageKind::Linear,
            operation(op::BACKGROUND, Accepts::Linear, background),
        )?;
    }
    if let Some(value) = settings.get("emission").filter(|v| !v.is_null()) {
        add(
            StageKind::Linear,
            operation(op::EMISSION, Accepts::Linear, value),
        )?;
    }
    // PSF Guard's color tools run on the color channels together: a color
    // group's tool steps.
    if let Some(chain) = settings.get("color_rc_astro").filter(|v| !v.is_null()) {
        let names: Vec<String> = channels.iter().map(|channel| channel.to_string()).collect();
        for step in tool_steps(chain, Some(color_tools_group(&names))) {
            add(StageKind::Linear, step)?;
        }
    }
    if let Some(value) = settings.get("color_calibration").filter(|v| !v.is_null()) {
        add(
            StageKind::Linear,
            operation(op::COLOR_CALIBRATION, Accepts::Linear, value),
        )?;
    }

    // The Stretch stage: each channel's stretches in order, then the
    // narrowband balance, which works on the stretched channels.
    let stretches = match settings.get("input_stretches") {
        None | Some(Value::Null) => None,
        Some(Value::Object(map)) => Some(map),
        Some(_) => return Err(refuse("input_stretches is a map from channel to stretches")),
    };
    if let Some(stretches) = stretches {
        let shared = shared_stretches(stretches);
        // A saved channel that this card lacks keeps its stretches, so the
        // setup is not changed by being opened on another card.
        let mut saved: Vec<&str> = stretches
            .keys()
            .map(String::as_str)
            .filter(|channel| !channels.contains(channel))
            .collect();
        saved.sort_unstable();
        let listed: Vec<&str> = channels.iter().copied().chain(saved).collect();
        for channel in listed {
            let Some(list) = stretches.get(channel).or(shared) else {
                continue;
            };
            let list = list
                .as_array()
                .ok_or_else(|| refuse(format!("the stretches of {channel} are a list")))?;
            for (index, stretch) in list.iter().enumerate() {
                // The first stretch takes linear samples. A later one takes
                // what the one before it gave.
                let accepts = if index == 0 {
                    Accepts::Linear
                } else {
                    Accepts::Either
                };
                add(
                    StageKind::Stretch,
                    operation(op::STRETCH, accepts, stretch).for_band(channel),
                )?;
            }
        }
    }
    // The narrowband step keeps the settings Studio has no step of its own
    // for; its green reduction is an adjustment layer, drawn live.
    let mut green_reduction = None;
    if let Some(narrowband) = settings.get("narrowband").filter(|v| !v.is_null()) {
        let mut narrowband = narrowband.clone();
        if let Some(object) = narrowband.as_object_mut() {
            green_reduction = object
                .remove("green_reduction")
                .and_then(|amount| amount.as_f64())
                .filter(|amount| *amount > 0.0);
        }
        add(
            StageKind::Stretch,
            operation(op::NARROWBAND, Accepts::Either, &narrowband),
        )?;
    }

    // Stretches of the composed image, added as adjustment layers on top
    // of the stack once its layers are there.
    let output_stretches: Vec<Value> = match settings.get("output_stretches") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(list)) => list.clone(),
        Some(_) => return Err(refuse("output_stretches is a list")),
    };

    // Settings from a newer PSF Guard are kept, so opening and saving a
    // document here does not drop them.
    let other: Map<String, Value> = settings
        .iter()
        .filter(|(key, _)| !KNOWN_KEYS.contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    if !other.is_empty() {
        add(
            StageKind::Export,
            operation(op::OTHER, Accepts::Either, &Value::Object(other)),
        )?;
    }

    // Combine: one layer per channel of the card.
    for channel in channels {
        let layer = LayerRecord::new(
            channel,
            LayerSource::Band {
                band: channel.to_string(),
            },
        );
        document.insert_layer(usize::MAX, layer)?;
    }
    // The layers get the colors of the palette that uses the most of the
    // card's channels. A card no palette fits keeps one plain layer per
    // channel.
    let names: Vec<String> = channels.iter().map(|channel| channel.to_string()).collect();
    if let Some(palette) = super::default_palette(&names) {
        document.apply_palette(palette);
    }
    // The green reduction acts on the mapped colors, beneath the output
    // stretches.
    if let Some(amount) = green_reduction {
        let layer = adjustment_layer(operation(
            op::GREEN_REDUCTION,
            Accepts::Display,
            &serde_json::json!({ "amount": amount }),
        ));
        document.insert_layer(usize::MAX, layer)?;
    }
    for stretch in &output_stretches {
        let layer = adjustment_layer(operation(op::OUTPUT_STRETCH, Accepts::Display, stretch));
        document.insert_layer(usize::MAX, layer)?;
    }
    Ok(document)
}

/// The Color processing setup's settings that a document's steps hold.
///
/// A step that is off is left out, as PSF Guard leaves out a tool that is
/// off. Steps this module did not make, such as a heal stroke or a curve,
/// have no place in PSF Guard's settings and are left out too.
pub fn color_setup_from_document(document: &Document) -> Result<Value, StudioError> {
    let mut settings = Map::new();
    let mut per_channel: Map<String, Value> = Map::new();
    let mut stretches: Map<String, Value> = Map::new();
    let mut output_stretches = Vec::new();

    let steps = document
        .stages()
        .iter()
        .flat_map(|stage| &stage.steps)
        .filter(|step| step.enabled)
        // A channel that is another's in another state, such as the stars
        // a tool took out of it, is Studio's: PSF Guard's settings have no
        // place for it.
        .filter(|step| step.band.as_deref().is_none_or(|band| band.is_stack()));
    for step in steps {
        let StepKind::Operation {
            operation,
            settings: value,
            ..
        } = &step.kind
        else {
            continue;
        };
        let channel = || {
            step.band.clone().ok_or_else(|| {
                refuse(format!(
                    "{operation} applies to one channel, but no channel is set"
                ))
            })
        };
        let mut into_channel_map = |key: &str| -> Result<(), StudioError> {
            let map = per_channel
                .entry(key.to_string())
                .or_insert_with(|| Value::Object(Map::new()));
            if let Value::Object(map) = map {
                map.insert(channel()?, value.clone());
            }
            Ok(())
        };
        match operation.as_str() {
            // A background a tool extracts is the first step of each
            // channel's chain in PSF Guard, where the tool is a provider
            // like any other.
            op::BACKGROUND if crate::background_method::tool(value).is_some() => {
                let tool = &value[crate::background_method::TOOL_KEY];
                // Every input, one input, or each input of a color group.
                let inputs = document.channels();
                let group = step.band.as_deref().and_then(super::input_group_members);
                let bands: Vec<String> = match (&step.band, group) {
                    (None, _) => inputs,
                    (Some(_), Some(members)) => inputs
                        .into_iter()
                        .filter(|input| members.contains(input))
                        .collect(),
                    (Some(band), None) => vec![band.clone()],
                };
                let map = per_channel
                    .entry("input_rc_astro".to_string())
                    .or_insert_with(|| Value::Object(Map::new()));
                for band in bands.into_iter().filter(|band| band.is_stack()) {
                    let Value::Object(map) = &mut *map else {
                        break;
                    };
                    let chain = map
                        .entry(band)
                        .or_insert_with(|| serde_json::json!({ "steps": [] }));
                    if let Some(tools) = chain["steps"].as_array_mut()
                        && !tools.iter().any(|other| {
                            tool_operation(other["provider"].as_str().unwrap_or(""))
                                == op::BACKGROUND
                        })
                    {
                        tools.insert(0, tool.clone());
                    }
                }
            }
            // PSF Guard's settings hold one background for every channel. A
            // channel's own background step is Studio's, and so is a
            // reference image.
            op::BACKGROUND if step.band.is_none() => {
                let mut value = value.clone();
                if let Some(map) = value.as_object_mut() {
                    map.remove(crate::background_method::REFERENCE_KEY);
                }
                settings.insert("background_extraction".to_string(), value);
            }
            op::BACKGROUND => {}
            op::FOLLOW_CHANNELS => {
                settings.insert("input_processing".to_string(), value.clone());
            }
            // A deconvolution for every input is Studio's own.
            op::DECONVOLUTION if step.band.is_none() => {}
            op::DECONVOLUTION => into_channel_map("input_deconvolutions")?,
            // An input's tool steps are its chain, in their order; a color
            // group's are PSF Guard's color tools, except star removal,
            // which PSF Guard runs on channel stacks only.
            // A tool for every input is Studio's own.
            name if op::TOOLS.contains(&name) && step.band.is_none() => {}
            name if op::TOOLS.contains(&name) => {
                let band = channel()?;
                let group = super::stack_groups().any(|(group, _)| group == band);
                if group && name == op::STAR_REMOVAL {
                    continue;
                }
                let chain = if group {
                    settings
                        .entry("color_rc_astro".to_string())
                        .or_insert_with(|| serde_json::json!({ "steps": [] }))
                } else {
                    let map = per_channel
                        .entry("input_rc_astro".to_string())
                        .or_insert_with(|| Value::Object(Map::new()));
                    match map {
                        Value::Object(map) => map
                            .entry(band)
                            .or_insert_with(|| serde_json::json!({ "steps": [] })),
                        _ => continue,
                    }
                };
                // A chain of PSF Guard's runs one tool of each kind, so a
                // second of a kind is Studio's alone.
                if let Some(tools) = chain["steps"].as_array_mut() {
                    let kind =
                        |tool: &Value| tool_operation(tool["provider"].as_str().unwrap_or(""));
                    if !tools.iter().any(|tool| kind(tool) == kind(value)) {
                        tools.push(value.clone());
                    }
                }
            }
            op::EMISSION => {
                settings.insert("emission".to_string(), value.clone());
            }
            op::COLOR_CALIBRATION => {
                settings.insert("color_calibration".to_string(), value.clone());
            }
            op::NARROWBAND => {
                settings.insert("narrowband".to_string(), value.clone());
            }
            op::STRETCH => {
                let list = stretches
                    .entry(channel()?)
                    .or_insert_with(|| Value::Array(Vec::new()));
                if let Value::Array(list) = list {
                    list.push(value.clone());
                }
            }
            op::OUTPUT_STRETCH => output_stretches.push(value.clone()),
            op::OTHER => {
                if let Value::Object(other) = value {
                    settings.extend(other.clone());
                }
            }
            _ => {}
        }
    }

    // A narrowband picture's green reduction: its shown layer at the top
    // level, as PSF Guard reduces the mapped colors.
    if let Some(Value::Object(narrowband)) = settings.get_mut("narrowband") {
        let amount = document.layers().iter().find_map(|layer| {
            let step = layer.source.adjustment_step()?;
            (layer.visible && layer.group.is_none() && step.kind.name() == op::GREEN_REDUCTION)
                .then(|| match &step.kind {
                    StepKind::Operation { settings, .. } => settings["amount"].as_f64(),
                    StepKind::Heal { .. } => None,
                })
                .flatten()
        });
        if let Some(amount) = amount {
            narrowband.insert("green_reduction".to_string(), amount.into());
        }
    }

    // The output stretches: the shown output stretch layers of the stack,
    // bottom first, as PSF Guard runs them on the composed image.
    for layer in document.layers() {
        if let (true, None, Some(step)) =
            (layer.visible, layer.group, layer.source.adjustment_step())
            && step.kind.name() == op::OUTPUT_STRETCH
            && let StepKind::Operation {
                settings: value, ..
            } = &step.kind
        {
            output_stretches.push(value.clone());
        }
    }

    settings.extend(per_channel);
    settings.insert("input_stretches".to_string(), Value::Object(stretches));
    settings.insert(
        "output_stretches".to_string(),
        Value::Array(output_stretches),
    );
    Ok(Value::Object(settings))
}

impl Document {
    /// Gives every input the stretch a new Stretch step starts as, Layered,
    /// HDR, in place of the automatic midtones stretch of PSF Guard's
    /// default setup. A stretch a person chose, of any other kind, is left
    /// as it is.
    pub fn use_starting_stretch(&mut self) {
        let automatic: Vec<(uuid::Uuid, Value)> = self
            .stage(StageKind::Stretch)
            .steps
            .iter()
            .filter(|step| step.kind.name() == flow_operations::STRETCH)
            .filter_map(|step| match &step.kind {
                StepKind::Operation { settings, .. } if settings["model"]["type"] == "auto-mtf" => {
                    Some((step.id, settings.clone()))
                }
                _ => None,
            })
            .collect();
        for (id, mut settings) in automatic {
            // Every setting written out, so the step holds what it runs
            // with.
            settings["model"] = super::new_stretch(super::starting_stretch_kind());
            self.set_step_settings(id, settings);
        }
    }

    /// Says whether the stack of the input `channel` is read with its
    /// empty edges kept ([`EMPTY_EDGES_KEPT`]) or left out, which is how a
    /// stack starts. It takes effect when the store is prepared again.
    /// `false` when the picture has no such input, or nothing changed.
    pub fn keep_empty_edges(&mut self, channel: &str, keep: bool) -> bool {
        if keeps_empty_edges(self, channel) == keep {
            return false;
        }
        let Some(step) = source_step(self, channel) else {
            return false;
        };
        let id = step.id;
        let mut settings = match &step.kind {
            StepKind::Operation { settings, .. } if settings.is_object() => settings.clone(),
            _ => serde_json::json!({}),
        };
        settings[EMPTY_EDGES_KEY] = if keep {
            EMPTY_EDGES_KEPT
        } else {
            EMPTY_EDGES_LEFT_OUT
        }
        .into();
        self.set_step_settings(id, settings);
        true
    }

    /// Says which of the picture's stacks fills the saturated parts of the
    /// stack `channel` ([`short_exposures`]), or that none does. It takes
    /// effect when the store is prepared again. `false` when `from` is not
    /// offered for the stack, or nothing changed.
    pub fn set_short_exposures(&mut self, channel: &str, from: Option<&str>) -> bool {
        if short_exposures(self, channel).as_deref() == from
            || from.is_some_and(|from| {
                !short_exposures_offered(self, channel)
                    .iter()
                    .any(|input| input == from)
            })
        {
            return false;
        }
        let Some(step) = source_step(self, channel) else {
            return false;
        };
        let id = step.id;
        let mut settings = match &step.kind {
            StepKind::Operation { settings, .. } if settings.is_object() => settings.clone(),
            _ => serde_json::json!({}),
        };
        match (from, settings.as_object_mut()) {
            (Some(from), _) => settings[SHORT_EXPOSURES_KEY] = from.into(),
            (None, Some(settings)) => {
                settings.remove(SHORT_EXPOSURES_KEY);
            }
            (None, None) => {}
        }
        self.set_step_settings(id, settings);
        true
    }

    /// Gives the picture a sum of the narrowband lines of set `number` of
    /// its stacks, counted from 1, as an input of its own
    /// ([`line_sum_input`]), as [`Self::add_sum`] adds any sum. Returns the
    /// input's name, or `None` when the set lacks H-alpha or a second line.
    pub fn add_line_sum(&mut self, number: u32) -> Option<String> {
        self.add_sum(&line_sum_input(number))
    }

    /// Gives the picture the sum `sum` ([`sum_inputs`]) as an input of its
    /// own: a Weighted sum step that makes it when the picture is
    /// prepared, and a Stretch step of its own, of the kind every input
    /// starts with, so the sum's sky is as bright as the colors' beneath
    /// it. Each is added only when the picture lacks it, so a sum a person
    /// has set up stays as it is. Returns the input's name, or `None` when
    /// the picture lacks the stack the sum is named for or a second stack
    /// to add to it.
    ///
    /// The store has no samples for the input until the picture is
    /// prepared again; a layer that shows it draws nothing until then.
    pub fn add_sum(&mut self, sum: &str) -> Option<String> {
        let sum = sum.to_string();
        sum_inputs(&sum, &self.channels())?;
        let has =
            |document: &Self, stage: StageKind, name: &str| {
                document.stage(stage).steps.iter().any(|step| {
                    step.kind.name() == name && step.band.as_deref() == Some(sum.as_str())
                })
            };
        if !has(self, StageKind::Sources, op::CHANNEL_STACK) {
            let source = operation(op::CHANNEL_STACK, Accepts::Linear, &Value::Null).for_band(&sum);
            self.insert_step(StageKind::Sources, usize::MAX, source)
                .ok()?;
        }
        if !has(self, StageKind::Linear, op::LINE_SUM) {
            let step = operation(
                op::LINE_SUM,
                Accepts::Linear,
                &super::starting_settings(op::LINE_SUM),
            )
            .for_band(&sum);
            self.insert_step(StageKind::Linear, usize::MAX, step).ok()?;
        }
        if !has(self, StageKind::Stretch, op::STRETCH) {
            let settings = super::starting_settings(op::STRETCH);
            let step = operation(op::STRETCH, Accepts::Linear, &settings).for_band(&sum);
            self.insert_step(StageKind::Stretch, usize::MAX, step)
                .ok()?;
        }
        Some(sum)
    }

    /// Takes the sum of the lines of set `number` out of the picture, as
    /// [`Self::remove_sum`] takes any sum out.
    pub fn remove_line_sum(&mut self, number: u32) -> bool {
        self.remove_sum(&line_sum_input(number))
    }

    /// Takes the sum `sum` out of the picture: its Weighted sum step, its
    /// other steps, and the input. The layers that show it stay for the
    /// caller to remove; with the input gone they draw nothing. Returns
    /// whether the picture had the sum.
    pub fn remove_sum(&mut self, sum: &str) -> bool {
        let steps: Vec<uuid::Uuid> = self
            .stages()
            .iter()
            .flat_map(|stage| stage.steps.iter())
            .filter(|step| step.band.as_deref() == Some(sum))
            .map(|step| step.id)
            .collect();
        for id in &steps {
            self.remove_step(*id);
        }
        !steps.is_empty()
    }

    /// The settings a new Stretch step of `band` starts with. The first
    /// stretch of an input starts as Layered, HDR. A layered stretch reads
    /// maps of the input as stacked, so a stretch added to an input that
    /// already has one starts as a kind that is drawn from samples of what
    /// the stretch before it left.
    pub fn new_stretch_settings(&self, band: Option<&str>) -> Value {
        let has_stretch = self.stage(StageKind::Stretch).steps.iter().any(|step| {
            step.kind.name() == flow_operations::STRETCH && step.band.as_deref() == band
        });
        if has_stretch {
            super::starting_later_stretch_settings()
        } else {
            super::starting_settings(flow_operations::STRETCH)
        }
    }
}
