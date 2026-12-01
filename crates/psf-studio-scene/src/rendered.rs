//! How a render draws each operation a document's step can have.
//!
//! PSF Studio's export and PSF Guard's server render a document through
//! [`crate::render::render_document`]. [`RENDERED`] lists every operation
//! PSF Studio can put in a document
//! ([`crate::studio_model::STEP_OPERATIONS`]) with what a render does for
//! it. A test fails when an operation is added there and not here, so no
//! operation reaches a release without a decision about how the server
//! draws it. A second test renders a document for each operation marked
//! [`Drawing::Drawn`] and checks that the step changes the picture.
//!
//! A document may also hold an operation this build does not list, when a
//! newer PSF Studio wrote it. A render lists each such step in
//! [`crate::render::Rendered::not_drawn`] ([`unknown_steps`]), so the
//! picture is never taken for the document's in full.

use crate::studio_model::{
    flow_operations as op, step_operations as own, Document, StepKind, StepRecord,
};

/// What a render does for a step of one operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drawing {
    /// The scene draws the step from its settings, each time the picture
    /// is rendered.
    Drawn,
    /// A step of the Linear stage. Preparing the store runs it, and the
    /// store holds the input as the step left it. A render reads the
    /// store and runs nothing.
    Prepared,
    /// A processing tool. In the Linear stage the store holds its result,
    /// as for [`Drawing::Prepared`]. On a layer or on the picture, a
    /// render reads the result the tool left
    /// ([`crate::render::LateResults`]) and lists the step as not drawn
    /// when the tool has not run on what the step reads now.
    LateTool,
    /// The step changes no pixel of a render, for the reason given.
    NotDrawn(&'static str),
}

/// Every operation a document's step can have, with what a render does
/// for it.
pub const RENDERED: [(&str, Drawing); 29] = [
    (own::TONE, Drawing::Drawn),
    (own::TONE_CURVE, Drawing::Drawn),
    (own::COLOR_MIXER, Drawing::Drawn),
    (own::COLOR_GRADING, Drawing::Drawn),
    (own::MULTISCALE_HDR, Drawing::Drawn),
    (own::HDR_TO_SDR, Drawing::Drawn),
    (own::WHITE_BALANCE, Drawing::Drawn),
    (own::UNSHARP_MASK, Drawing::Drawn),
    (own::EXPOSURE, Drawing::Drawn),
    (own::CURVES, Drawing::Drawn),
    (own::SATURATION, Drawing::Drawn),
    (op::GREEN_REDUCTION, Drawing::Drawn),
    (op::STAR_STRETCH, Drawing::Drawn),
    (op::STRETCH, Drawing::Drawn),
    (op::OUTPUT_STRETCH, Drawing::Drawn),
    (op::NARROWBAND, Drawing::Drawn),
    (op::DECONVOLUTION, Drawing::Prepared),
    (op::LINEAR_FIT, Drawing::Prepared),
    (op::BACKGROUND, Drawing::Prepared),
    (op::COLOR_CALIBRATION, Drawing::Prepared),
    (op::EMISSION, Drawing::Prepared),
    (op::SHARPENING, Drawing::LateTool),
    (op::NOISE_REDUCTION, Drawing::LateTool),
    (op::STAR_REMOVAL, Drawing::LateTool),
    (op::PROCESSING_TOOL, Drawing::LateTool),
    (
        op::CHANNEL_STACK,
        Drawing::NotDrawn("it is the source of an input, which the store holds"),
    ),
    (
        op::FOLLOW_CHANNELS,
        Drawing::NotDrawn(
            "it says where the inputs' Linear steps come from when the store is prepared",
        ),
    ),
    (
        op::RC_ASTRO_INPUT,
        Drawing::NotDrawn("opening a document splits it into one tool step for each tool"),
    ),
    (
        op::OTHER,
        Drawing::NotDrawn("it keeps settings this build does not know, and draws nothing"),
    ),
];

/// The operation of documents written before each tool was a step of its
/// own, which PSF Studio no longer offers and
/// [`crate::studio_model::STEP_OPERATIONS`] does not list: a color group's
/// tools as one chain.
pub const BEFORE_TOOL_STEPS: (&str, Drawing) = (
    op::RC_ASTRO_COLOR,
    Drawing::NotDrawn("opening a document splits it into one tool step for each tool"),
);

/// What a render does for a step of `operation`. `None` for an operation
/// this build does not list.
pub fn drawing_of(operation: &str) -> Option<Drawing> {
    RENDERED
        .iter()
        .chain(std::iter::once(&BEFORE_TOOL_STEPS))
        .find(|(name, _)| *name == operation)
        .map(|(_, drawing)| *drawing)
}

/// The steps of `document` that are on and whose operation this build
/// does not list, each as a line for
/// [`crate::render::Rendered::not_drawn`]. A newer PSF Studio may have
/// written such a step; this build cannot draw it.
pub fn unknown_steps(document: &Document) -> Vec<String> {
    let mut unknown = Vec::new();
    let mut note = |step: &StepRecord| {
        let known = match &step.kind {
            StepKind::Operation { operation, .. } => drawing_of(operation).is_some(),
            StepKind::Heal { .. } => true,
        };
        if step.enabled && !known {
            let words = format!("{} (this version does not know the step)", step.kind.name());
            if !unknown.contains(&words) {
                unknown.push(words);
            }
        }
    };
    for stage in document.stages() {
        stage.steps.iter().for_each(&mut note);
    }
    for layer in document.layers().iter().filter(|layer| layer.visible) {
        layer.steps.iter().for_each(&mut note);
        if let Some(step) = layer.source.adjustment_step() {
            note(step);
        }
    }
    unknown
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio_model::STEP_OPERATIONS;

    /// Adding an operation to PSF Studio without deciding how a render
    /// draws it fails here.
    #[test]
    fn every_operation_of_a_document_has_a_drawing() {
        let mut listed: Vec<&str> = RENDERED.iter().map(|(name, _)| *name).collect();
        let mut offered: Vec<&str> = STEP_OPERATIONS.iter().map(|(name, _)| *name).collect();
        listed.sort_unstable();
        offered.sort_unstable();
        assert_eq!(
            listed, offered,
            "RENDERED lists what a render does for each of STEP_OPERATIONS, once"
        );
        // Every operation the color flow names is among them.
        for operation in [
            op::CHANNEL_STACK,
            op::BACKGROUND,
            op::FOLLOW_CHANNELS,
            op::DECONVOLUTION,
            op::SHARPENING,
            op::NOISE_REDUCTION,
            op::STAR_REMOVAL,
            op::PROCESSING_TOOL,
            op::RC_ASTRO_INPUT,
            op::RC_ASTRO_COLOR,
            op::EMISSION,
            op::COLOR_CALIBRATION,
            op::LINEAR_FIT,
            op::STRETCH,
            op::STAR_STRETCH,
            op::NARROWBAND,
            op::GREEN_REDUCTION,
            op::OUTPUT_STRETCH,
            op::OTHER,
        ] {
            assert!(drawing_of(operation).is_some(), "{operation}");
        }
        // Every tool step is a tool, and nothing else is.
        for (operation, drawing) in RENDERED {
            assert_eq!(
                op::TOOLS.contains(&operation),
                drawing == Drawing::LateTool,
                "{operation}"
            );
        }
        assert_eq!(drawing_of("An operation of a later version"), None);
    }
}
