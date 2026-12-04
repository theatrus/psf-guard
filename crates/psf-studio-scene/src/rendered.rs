//! How a render draws each operation a document's step can have.
//!
//! PSF Studio's export and PSF Guard's server render a document through
//! [`crate::render::render_document`]. The core crate's table of
//! operations ([`crate::studio_model::STEP_OPERATIONS`]) says what a render
//! does for each one PSF Studio can put in a document, so no operation
//! reaches a release without a decision about how the server draws it. A second test renders a document for each operation marked
//! [`Drawing::Drawn`] and checks that the step changes the picture.
//!
//! A document may also hold an operation this build does not list, when a
//! newer PSF Studio wrote it. A render lists each such step in
//! [`crate::render::Rendered::not_drawn`] ([`unknown_steps`]), so the
//! picture is never taken for the document's in full.

use crate::studio_model::{flow_operations as op, Document, StepKind, StepRecord};

pub use crate::studio_model::Drawing;

/// Every operation PSF Studio can put in a document, with what a render
/// does for it, as the core crate's one table of operations lists them
/// ([`crate::studio_model::STEP_OPERATIONS`]).
pub fn rendered() -> impl Iterator<Item = (&'static str, Drawing)> {
    crate::studio_model::STEP_OPERATIONS
        .iter()
        .map(|operation| (operation.name, operation.drawing))
}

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
    rendered()
        .chain(std::iter::once(BEFORE_TOOL_STEPS))
        .find(|(name, _)| *name == operation)
        .map(|(_, drawing)| drawing)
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

    /// Every tool step is drawn as a tool, and nothing else is; the
    /// operation of documents from before tool steps has a drawing too,
    /// and an operation no build lists has none.
    #[test]
    fn every_operation_of_a_document_has_a_drawing() {
        assert!(drawing_of(op::RC_ASTRO_COLOR).is_some());
        // Every tool step is a tool, and nothing else is.
        for (operation, drawing) in rendered() {
            assert_eq!(
                op::TOOLS.contains(&operation),
                drawing == Drawing::LateTool,
                "{operation}"
            );
        }
        assert_eq!(drawing_of("An operation of a later version"), None);
    }
}
