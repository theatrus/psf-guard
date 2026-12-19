//! `/api/db/{db}/studio-documents/{id}/tree`, `/edit` and `/save`: a PSF
//! Studio picture's tree, and the edits a person makes to it on the web.
//!
//! - `GET …/{id}/tree?revision=|draft=`: the rows of the picture's tree in
//!   the order PSF Studio lists them (`psf_studio_core::studio::tree_rows`), each
//!   with its name and words, the place the render route takes for it, the
//!   controls it has here with their values, and notes such as a tool the
//!   server cannot run.
//! - `POST …/{id}/edit` `{ base: {revision}|{draft}, commands: [...] }`:
//!   applies edit commands (`psf_studio_core::studio::EditCommand`) to the base
//!   document and keeps the result as a draft, in the store drafts posted
//!   to the render route are kept in. Answers the draft's hash, the
//!   commands as applied, the draft's tree and the rows that changed.
//! - `POST …/{id}/save` `{ draft, base_revision }`: saves the draft as the
//!   revision after `base_revision`, with the files that revision uses.
//!   409 with the record as it is when another save arrived first.
//!
//! The tree is a read. An edit and a save are writes, which the auth
//! middleware allows an editor. No handler renders: applying commands
//! changes a document in memory, and the picture is rendered by the job
//! the render route queues.

use crate::server::stack_preview::catalog::StackCatalog;
use crate::server::stack_preview::host::StackHost;
use std::collections::HashMap;
use std::sync::Arc;

use axum::{
    extract::{Extension, Path, Query, State},
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use super::picture::{self, Draft, Wanted};
use crate::server::stack_preview::catalog::RouteCatalog;
use psf_guard_api::access::RequestAccess;
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_guard_core::auth_registry::unix_now;
use psf_guard_studio_pictures::studio_documents::{DocumentRecord, Save, Saved, SAVED_FROM_WEB};
use psf_studio_core::studio::{
    apply_edits, control_value, palettes_for, recipes_for, shown_controls, step_controls,
    tree_rows, Document, EditCommand, LayerRecord, LayerSource, MaskRecord, Place, Row, StageKind,
    StepControls, StepKind, StepRecord, TreeFolds, TreeSection, DEFAULT_HDR_KNEE, RANGE_BRIGHTEST,
};

/// A control a row has here, by its id in the control schema, with the
/// value it shows.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(rename = "StudioControlValue")]
pub struct ControlValue {
    pub id: String,
    #[ts(type = "number | string | boolean | null")]
    pub value: Value,
    /// For a choice that offers this row only some of its values, such as
    /// a Linear fit's **Fit to**, which offers the inputs of the step's
    /// group: the values offered, in the control's order.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub choices: Option<Vec<String>>,
}

/// The numbers of a mask by brightness, and what it limits.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(rename = "StudioRangeMask")]
pub struct RangeMask {
    /// The layer or the step the mask limits: `of` in `set_range_mask`.
    #[ts(as = "String")]
    pub of: Uuid,
    pub from: f32,
    /// `None` selects up to the brightest.
    pub to: Option<f32>,
    pub softness: f32,
    /// The brightest value From and To take: 1 for an SDR picture, and
    /// the picture's peak above white for an HDR one.
    pub peak: f32,
}

/// The picture's own settings.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(rename = "StudioPictureSettings")]
pub struct PictureSettings {
    pub hdr: bool,
    /// The headroom in stops; the one HDR starts with while it is off.
    pub headroom: f32,
    pub hdr_knee: f32,
}

/// What a person can set on a row here.
#[derive(Debug, Clone, PartialEq, Serialize, Default, ts_rs::TS)]
#[ts(rename = "StudioRowEdit")]
pub struct RowEdit {
    /// The step the row's controls set.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional, as = "Option<String>")]
    pub step: Option<Uuid>,
    /// The layer the row's opacity and blend set.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional, as = "Option<String>")]
    pub layer: Option<Uuid>,
    /// The step's operation: the key of its controls in the schema.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub operation: Option<String>,
    /// The step's controls that are shown, in order.
    pub controls: Vec<ControlValue>,
    /// The opacity of the layer, or of a step that has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub opacity: Option<f32>,
    /// How the layer blends.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub blend: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub range_mask: Option<RangeMask>,
    /// The picture's settings, on the final picture's row.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub picture: Option<PictureSettings>,
    /// Whether the row's step can be removed here.
    pub removable: bool,
    /// The points of a tone curve, each an input and the value it maps
    /// to: shown, and edited in PSF Studio.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub curve_points: Option<Vec<[f64; 2]>>,
    /// The canned expressions a Pixel math step can start from, for the
    /// inputs the picture has: `name` in `use_pixel_math_template`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<_>")]
    pub pixel_math_templates: Vec<PixelMathTemplateAnswer>,
    /// What of the row is edited in PSF Studio and not here, in sentences.
    pub in_studio: Vec<String>,
}

/// One canned Pixel math step: its name, and what it does in a few words.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(rename = "StudioPixelMathTemplate")]
pub struct PixelMathTemplateAnswer {
    pub name: &'static str,
    pub does: &'static str,
}

/// One row of a picture's tree.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(rename = "StudioTreeRow")]
pub struct TreeRowAnswer {
    /// The row as JSON text: its name among the rows.
    pub key: String,
    pub section: TreeSection,
    pub row: Row,
    /// What the render route's `place` takes to show the row.
    pub place: Place,
    pub name: String,
    pub words: String,
    /// How far the row is indented under the row it belongs to.
    pub depth: usize,
    /// The input whose group the row is in.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub input: Option<String>,
    /// Whether the row is on: a step that is on, or a layer that is
    /// shown. `None` for a row with no switch.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub on: Option<bool>,
    pub edit: RowEdit,
    /// What a person should know of the row on this server, such as a
    /// tool the server cannot run.
    pub notes: Vec<String>,
}

/// A recipe or a palette the picture's inputs can fill.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(rename = "StudioOffered")]
pub struct Offered {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub help: Option<String>,
    /// What choosing it changes besides the layers, for a recipe that
    /// changes steps.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub changes: Option<String>,
    /// Whether the picture uses it now.
    pub chosen: bool,
}

/// A partial recipe the picture can take on this page: one thing added to
/// the picture as it is, or some of its steps changed.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(rename = "StudioOfferedPartial")]
pub struct OfferedPartial {
    pub name: String,
    pub help: String,
    /// What choosing it changes in this picture, in the order the changes
    /// are made. Empty when the picture already has what it adds.
    pub changes: Vec<OfferedChange>,
}

/// One change a partial recipe makes, as a sentence.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(rename = "StudioRecipeChange")]
pub struct OfferedChange {
    pub text: String,
    /// Whether the change removes or replaces something the picture has.
    pub replaces: bool,
}

/// Which document a tree is of.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[ts(rename = "StudioPictureSource")]
#[serde(rename_all = "snake_case")]
pub enum Base {
    Revision(u32),
    Draft(String),
}

/// A picture's tree.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(rename = "StudioPictureTree")]
pub struct TreeAnswer {
    pub id: String,
    pub name: String,
    pub project_id: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub target_id: Option<i32>,
    /// The picture's newest saved revision, who saved it and from where.
    pub revision: u32,
    pub saved_at: i64,
    pub saved_by: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub saved_from: Option<String>,
    /// The document the rows are of.
    pub source: Base,
    pub rows: Vec<TreeRowAnswer>,
    pub recipes: Vec<Offered>,
    /// The partial recipes the picture can take. One that shows stars no
    /// tool has taken out yet is left out: PSF Studio adds the tool and
    /// runs it, and this page cannot.
    pub partial_recipes: Vec<OfferedPartial>,
    pub palettes: Vec<Offered>,
    /// Why the rows have no notes on the tools, when the server could not
    /// look at the picture's stacks.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub stacks_note: Option<String>,
}

/// The values a row's choice `control` offers, when they are fewer than
/// the control has in `every`, the step's whole list of controls.
fn offered_choices(
    control: &psf_studio_core::studio::Control,
    every: &[psf_studio_core::studio::Control],
) -> Option<Vec<String>> {
    let psf_studio_core::studio::ControlKind::Choice { choices } = &control.kind else {
        return None;
    };
    let all = every.iter().find(|other| other.id == control.id)?;
    let psf_studio_core::studio::ControlKind::Choice { choices: whole } = &all.kind else {
        return None;
    };
    (choices.len() < whole.len())
        .then(|| choices.iter().map(|choice| choice.value.clone()).collect())
}

/// What a step's row can set, and what of it PSF Studio edits.
fn step_edit(document: &Document, stage: StageKind, step: &StepRecord) -> RowEdit {
    let mut edit = RowEdit {
        step: Some(step.id),
        ..RowEdit::default()
    };
    let StepKind::Operation {
        operation,
        settings,
        ..
    } = &step.kind
    else {
        edit.in_studio
            .push("A heal is made and moved on the canvas, in PSF Studio.".to_string());
        return edit;
    };
    edit.operation = Some(operation.clone());
    let context = document.control_context(step.id);
    let every = step_controls(operation).list();
    edit.controls = shown_controls(operation, settings, &context)
        .into_iter()
        .map(|control| ControlValue {
            value: control_value(operation, settings, &control, &context),
            choices: offered_choices(&control, &every),
            id: control.id,
        })
        .collect();
    if let StepControls::NoControls(reason) = step_controls(operation) {
        edit.in_studio.push(reason.to_string());
    }
    if operation == psf_studio_core::studio::step_operations::TONE_CURVE {
        let points: Vec<[f64; 2]> = settings["points"]
            .as_array()
            .map(|points| {
                points
                    .iter()
                    .filter_map(|point| Some([point.get(0)?.as_f64()?, point.get(1)?.as_f64()?]))
                    .collect()
            })
            .unwrap_or_default();
        edit.in_studio.push(
            "The curve's points are added and moved in PSF Studio. The curve is shown here as it is."
                .to_string(),
        );
        edit.curve_points = Some(points);
    }
    if operation == psf_studio_core::studio::flow_operations::BACKGROUND {
        edit.in_studio
            .push("A reference image and protected regions are chosen in PSF Studio.".to_string());
    }
    if operation == psf_studio_core::studio::step_operations::PIXEL_MATH {
        edit.pixel_math_templates = document
            .pixel_math_templates()
            .into_iter()
            .map(|template| PixelMathTemplateAnswer {
                name: template.name,
                does: template.does,
            })
            .collect();
    }
    // A step of an input is applied in full and everywhere: it has no
    // opacity and no mask.
    if stage == StageKind::Combine {
        edit.opacity = Some(step.opacity);
        edit.range_mask = range_mask(document, step.id, &step.mask);
        mask_note(&step.mask, &mut edit.in_studio);
    }
    edit
}

fn is_addable(operation: &str) -> bool {
    psf_studio_core::studio::web_picture_steps()
        .iter()
        .any(|(name, _)| *name == operation)
}

fn range_mask(document: &Document, of: Uuid, mask: &Option<MaskRecord>) -> Option<RangeMask> {
    match mask {
        Some(MaskRecord::Range { low, high, feather }) => Some(RangeMask {
            of,
            from: *low,
            to: (*high < RANGE_BRIGHTEST).then_some(*high),
            softness: *feather,
            peak: document.peak(),
        }),
        _ => None,
    }
}

/// What PSF Studio edits of a mask.
fn mask_note(mask: &Option<MaskRecord>, notes: &mut Vec<String>) {
    match mask {
        Some(MaskRecord::Painted(_)) => {
            notes.push("Its mask is painted in PSF Studio.".to_string())
        }
        Some(MaskRecord::Shared { .. }) => {
            notes.push("Its mask is chosen and changed in PSF Studio.".to_string())
        }
        Some(MaskRecord::Range { .. }) => {}
        None => notes.push("A mask is added in PSF Studio.".to_string()),
    }
}

/// What a layer's row can set, and what of it PSF Studio edits.
fn layer_edit(document: &Document, layer: &LayerRecord) -> RowEdit {
    let mut edit = match layer.source.adjustment_step() {
        // An adjustment layer's controls are its step's.
        Some(step) => {
            let mut edit = step_edit(document, StageKind::Combine, step);
            edit.in_studio.clear();
            if let StepKind::Operation { operation, .. } = &step.kind {
                if let StepControls::NoControls(reason) = step_controls(operation) {
                    edit.in_studio.push(reason.to_string());
                }
                edit.removable = is_addable(operation);
            }
            edit
        }
        None => RowEdit {
            blend: Some(layer.blend.to_string()),
            ..RowEdit::default()
        },
    };
    edit.layer = Some(layer.id);
    edit.opacity = Some(layer.opacity);
    edit.range_mask = range_mask(document, layer.id, &layer.mask);
    mask_note(&layer.mask, &mut edit.in_studio);
    match &layer.source {
        LayerSource::Band { .. } => edit.in_studio.push(
            "The input a layer shows, its color and its place among the layers are set in PSF Studio."
                .to_string(),
        ),
        LayerSource::Group => edit
            .in_studio
            .push("A group's members are moved in PSF Studio.".to_string()),
        LayerSource::Adjust { .. } => {}
        _ => edit
            .in_studio
            .push("A layer that shows a file is added and placed in PSF Studio.".to_string()),
    }
    edit
}

/// The notes on the tools of a picture's steps, by step: a Linear tool
/// the server cannot run, and a later tool that has not run or cannot.
fn tool_notes<S: StackHost>(
    state: &S,
    ctx: &dyn StackCatalog,
    document_id: &str,
    wanted: &Wanted,
) -> Result<HashMap<Uuid, String>, AppError> {
    let looked = super::look(state, ctx, document_id, wanted)?;
    let mut notes = HashMap::new();
    for (step, why) in picture::unavailable_linear_tools(&looked.picture.document, state.workers())
    {
        notes.insert(
            step,
            format!("Not drawn on the server: it cannot run this tool. {why}"),
        );
    }
    for late in &looked.readiness.late {
        if late.present {
            continue;
        }
        notes.insert(
            late.step.id,
            match &late.unavailable {
                Some(why) => format!("Not drawn on the server: it cannot run this tool. {why}"),
                None => {
                    "Tool not run: the server runs it before it renders the picture.".to_string()
                }
            },
        );
    }
    Ok(notes)
}

/// The rows of `document`'s tree, every input open, in the order PSF
/// Studio lists them.
pub(crate) fn rows_of(document: &Document, notes: &HashMap<Uuid, String>) -> Vec<TreeRowAnswer> {
    // Every input's steps are listed: the page folds them.
    let folds = TreeFolds {
        open_inputs: document.channels().into_iter().collect(),
        stars_folded: false,
    };
    let layer = |id: &Uuid| document.layers().iter().find(|layer| layer.id == *id);
    tree_rows(document, &Row::Final, &folds)
        .into_iter()
        .filter_map(|listed| {
            let row = listed.row;
            let name = row.name(document)?;
            let (on, edit, step) = match &row {
                Row::Final => {
                    let mut edit = RowEdit {
                        picture: Some(PictureSettings {
                            hdr: document.headroom.is_some(),
                            headroom: document
                                .headroom
                                .unwrap_or(psf_studio_core::studio::DEFAULT_HEADROOM),
                            hdr_knee: document.hdr_knee.unwrap_or(DEFAULT_HDR_KNEE),
                        }),
                        ..RowEdit::default()
                    };
                    edit.in_studio.push(
                        "The crop and the rotation are set on the canvas, in PSF Studio."
                            .to_string(),
                    );
                    (None, edit, None)
                }
                Row::Combined => (None, RowEdit::default(), None),
                Row::InputStep { step: id, .. } | Row::LayerStep { step: id, .. } => {
                    let (stage, step) = document.step(*id)?;
                    // An input's step belongs to its stage; a layer's own
                    // step is applied where the layers combine.
                    let stage = match &row {
                        Row::LayerStep { .. } => StageKind::Combine,
                        _ => stage,
                    };
                    (
                        Some(step.enabled),
                        step_edit(document, stage, step),
                        Some(step.id),
                    )
                }
                Row::Layer(id) => {
                    let layer = layer(id)?;
                    (
                        Some(layer.visible),
                        layer_edit(document, layer),
                        layer.source.adjustment_step().map(|step| step.id),
                    )
                }
                Row::Mask(_) | Row::LayerMask(_) => (
                    None,
                    RowEdit {
                        in_studio: vec![
                            "A mask is made, shaped and painted in PSF Studio.".to_string()
                        ],
                        ..RowEdit::default()
                    },
                    None,
                ),
                Row::Input(_) | Row::InputGroup { .. } => (
                    None,
                    RowEdit {
                        in_studio: vec![
                            "Inputs are added, and their steps added and ordered, in PSF Studio."
                                .to_string(),
                        ],
                        ..RowEdit::default()
                    },
                    None,
                ),
                // What happens to a stack's empty edges changes how the
                // picture is prepared from its stacks.
                Row::InputStack(channel)
                    if psf_studio_core::studio::InputName::is_stack(channel.as_str()) =>
                {
                    (
                        None,
                        RowEdit {
                            in_studio: vec![
                            "Whether the stack's empty edges are left out is chosen in PSF Studio."
                                .to_string(),
                        ],
                            ..RowEdit::default()
                        },
                        None,
                    )
                }
                Row::InputStack(_) => (None, RowEdit::default(), None),
            };
            Some(TreeRowAnswer {
                key: serde_json::to_string(&row).unwrap_or_default(),
                section: listed.section,
                place: row.place(false),
                words: row.words(document),
                depth: row.depth(document),
                input: row.input().map(str::to_string),
                name,
                on,
                edit,
                notes: step
                    .and_then(|step| notes.get(&step))
                    .cloned()
                    .into_iter()
                    .collect(),
                row,
            })
        })
        .collect()
}

/// A picture's tree, for the document `source` names.
fn tree_of(
    record: &DocumentRecord,
    document: &Document,
    source: Base,
    notes: Result<HashMap<Uuid, String>, AppError>,
) -> TreeAnswer {
    let (notes, stacks_note) = match notes {
        Ok(notes) => (notes, None),
        Err(error) => (HashMap::new(), Some(error.message())),
    };
    let inputs = document.inputs();
    let current = record.current();
    TreeAnswer {
        id: record.id.clone(),
        name: record.name.clone(),
        project_id: record.project_id,
        target_id: record.target_id,
        revision: current.revision,
        saved_at: current.saved_at,
        saved_by: current.saved_by.clone(),
        saved_from: current.saved_from.clone(),
        source,
        rows: rows_of(document, &notes),
        recipes: recipes_for(&inputs)
            .into_iter()
            .map(|recipe| Offered {
                name: recipe.name.to_string(),
                help: Some(recipe.help.to_string()),
                changes: recipe.step_changes().map(str::to_string),
                chosen: document.recipe.as_deref() == Some(recipe.name),
            })
            .collect(),
        partial_recipes: document
            .partial_recipes_for(&inputs)
            .into_iter()
            // Its stretch is matched to the picture in PSF Studio, which
            // the page cannot do.
            .filter(|recipe| recipe.change != psf_studio_core::studio::PartialChange::CoreStretch)
            .filter_map(|recipe| {
                let mut changed = document.clone();
                let changes = changed.use_partial_recipe(recipe, &inputs);
                (!changed.shows_inputs_no_tool_has_made()).then(|| OfferedPartial {
                    name: recipe.name.to_string(),
                    help: recipe.help.to_string(),
                    changes: changes
                        .into_iter()
                        .map(|change| OfferedChange {
                            text: change.text,
                            replaces: change.replaces,
                        })
                        .collect(),
                })
            })
            .collect(),
        palettes: palettes_for(&inputs)
            .into_iter()
            .map(|palette| Offered {
                name: palette.name.to_string(),
                help: None,
                changes: None,
                chosen: document.uses_palette(palette),
            })
            .collect(),
        stacks_note,
    }
}

/// Runs a look at a picture's files on the blocking pool.
async fn off_the_runtime<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, AppError> + Send + 'static,
) -> Result<T, AppError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| AppError::InternalError(format!("Studio picture task failed: {error}")))?
}

/// A draft the server still has, or the 404 that asks for it again.
fn kept_draft<S: StackHost>(
    state: &S,
    database_id: &str,
    document_id: &str,
    sha: &str,
) -> Result<Arc<Draft>, AppError> {
    if !psf_guard_studio_pictures::studio_documents::valid_sha256(sha) {
        return Err(AppError::BadRequest(format!(
            "{sha:?} is not a draft's hash"
        )));
    }
    state
        .stack_previews()
        .studio_renders
        .draft(database_id, document_id, sha)
        .ok_or_else(|| AppError::NotFoundMessage(super::DRAFT_GONE.into()))
}

/// The picture's record, read under the lock every Studio document
/// request takes.
fn record_of<S: StackHost>(
    state: &S,
    ctx: &dyn StackCatalog,
    id: &str,
) -> Result<DocumentRecord, AppError> {
    if !psf_guard_studio_pictures::studio_documents::valid_id(id) {
        return Err(AppError::BadRequest(format!(
            "{id:?} is not a document's id"
        )));
    }
    let _one_at_a_time = state.lock_studio_documents();
    picture::documents(state, ctx)?
        .record(id)
        .map_err(|error| AppError::BadRequest(error.to_string()))?
        .ok_or(AppError::NotFound)
}

#[derive(Debug, Default, Deserialize)]
pub struct TreeQuery {
    /// The revision whose tree to give: the newest when neither this nor
    /// `draft` is given.
    #[serde(default)]
    pub revision: Option<u32>,
    #[serde(default)]
    pub draft: Option<String>,
}

/// The tree of the document a request names.
fn tree<S: StackHost>(
    state: &S,
    ctx: &dyn StackCatalog,
    id: &str,
    revision: Option<u32>,
    draft: Option<&str>,
) -> Result<TreeAnswer, AppError> {
    let record = record_of(state, ctx, id)?;
    let (wanted, source) = match (revision, draft) {
        (Some(_), Some(_)) => {
            return Err(AppError::BadRequest(
                "Give a revision or a draft, not both.".into(),
            ))
        }
        (None, Some(sha)) => (
            Wanted::Draft(kept_draft(state, ctx.catalog().id.as_str(), id, sha)?),
            Base::Draft(sha.to_string()),
        ),
        (Some(revision), None) => (Wanted::Revision(revision), Base::Revision(revision)),
        (None, None) => (Wanted::Newest, Base::Revision(record.current().revision)),
    };
    let picture = picture::load(state, ctx, id, &wanted)?;
    let notes = tool_notes(state, ctx, id, &wanted);
    Ok(tree_of(&record, &picture.document, source, notes))
}

/// `GET /studio-documents/{id}/tree`
pub async fn tree_route<S: StackHost>(
    State(state): State<Arc<S>>,
    ctx: RouteCatalog,
    Path((_db, id)): Path<(String, String)>,
    Query(query): Query<TreeQuery>,
) -> Result<Json<ApiResponse<TreeAnswer>>, AppError> {
    let (job_state, job_ctx) = (Arc::clone(&state), Arc::clone(&ctx.stack_catalog()));
    let answer = off_the_runtime(move || {
        tree(
            job_state.as_ref(),
            &job_ctx,
            &id,
            query.revision,
            query.draft.as_deref(),
        )
    })
    .await?;
    Ok(Json(ApiResponse::success(answer)))
}

/// The body of `POST /studio-documents/{id}/edit`.
#[derive(Debug, Deserialize)]
pub struct EditRequest {
    /// The document the commands change: a saved revision, or a draft an
    /// edit made before.
    pub base: Base,
    /// The commands, in order, as `psf_studio_core::studio::EditCommand` reads them.
    pub commands: Vec<Value>,
}

/// What `POST /studio-documents/{id}/edit` answers.
#[derive(Debug, Serialize, ts_rs::TS)]
#[ts(rename = "StudioEditAnswer")]
pub struct EditAnswer {
    /// The draft the commands made: `draft` in the render, tree and save
    /// routes.
    pub draft: String,
    /// The commands as applied: a command that adds a step has the ids it
    /// made, so the same commands applied to the same base make this draft
    /// again.
    pub commands: Vec<EditCommand>,
    pub tree: TreeAnswer,
    /// The keys of the rows that are new or differ from the base's.
    pub changed: Vec<String>,
}

/// The most commands one request may send.
const MAX_COMMANDS: usize = 512;

/// `POST /studio-documents/{id}/edit`: applies commands to a revision or a
/// draft, and keeps the result as a draft. Nothing is saved and nothing is
/// rendered: the page asks the render route for the draft's picture.
pub async fn edit_route<S: StackHost>(
    State(state): State<Arc<S>>,
    ctx: RouteCatalog,
    Path((_db, id)): Path<(String, String)>,
    Json(body): Json<EditRequest>,
) -> Result<Json<ApiResponse<EditAnswer>>, AppError> {
    if body.commands.len() > MAX_COMMANDS {
        return Err(AppError::BadRequest(format!(
            "One request takes at most {MAX_COMMANDS} commands."
        )));
    }
    let commands = body
        .commands
        .iter()
        .map(EditCommand::from_json)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| AppError::BadRequest(error.to_string()))?;
    let (job_state, job_ctx) = (Arc::clone(&state), Arc::clone(&ctx.stack_catalog()));
    let answer = off_the_runtime(move || {
        let (state, ctx) = (&job_state, &job_ctx);
        let record = record_of(state.as_ref(), ctx, &id)?;
        let wanted = match &body.base {
            Base::Revision(revision) => Wanted::Revision(*revision),
            Base::Draft(sha) => Wanted::Draft(kept_draft(
                state.as_ref(),
                ctx.catalog().id.as_str(),
                &id,
                sha,
            )?),
        };
        let base = picture::load(state.as_ref(), ctx, &id, &wanted)?;
        let (edited, commands) = apply_edits(&base.document, commands)
            .map_err(|error| AppError::BadRequest(error.to_string()))?;
        let draft = state.stack_previews().studio_renders.keep_draft(
            ctx.catalog().id.as_str(),
            &id,
            Draft::new(edited),
        );
        let before = rows_of(&base.document, &HashMap::new());
        let notes = tool_notes(state.as_ref(), ctx, &id, &Wanted::Draft(draft.clone()));
        let tree = tree_of(
            &record,
            &draft.document,
            Base::Draft(draft.sha.clone()),
            notes,
        );
        let before: HashMap<&str, &TreeRowAnswer> =
            before.iter().map(|row| (row.key.as_str(), row)).collect();
        let changed = tree
            .rows
            .iter()
            .filter(|row| {
                before.get(row.key.as_str()).is_none_or(|was| {
                    // The notes are of the server, not of the document.
                    (&was.name, &was.words, &was.on, &was.edit, was.depth)
                        != (&row.name, &row.words, &row.on, &row.edit, row.depth)
                })
            })
            .map(|row| row.key.clone())
            .collect();
        Ok(EditAnswer {
            draft: draft.sha.clone(),
            commands,
            tree,
            changed,
        })
    })
    .await?;
    Ok(Json(ApiResponse::success(answer)))
}

/// The body of `POST /studio-documents/{id}/save`.
#[derive(Debug, Deserialize)]
pub struct SaveRequest {
    /// The draft to save, by its hash.
    pub draft: String,
    /// The revision the draft's edits started from.
    pub base_revision: u32,
}

/// Who saves: the signed-in user, or "this computer" on a server without
/// accounts, as every save records it.
fn saved_by(access: Option<Extension<RequestAccess>>) -> String {
    access
        .and_then(|Extension(access)| access.username)
        .unwrap_or_else(|| "this computer".to_string())
}

/// `POST /studio-documents/{id}/save`: saves a draft as the revision after
/// `base_revision`. The new revision uses the files the base revision
/// uses: its history, its layers' files and the file an editor saved. The
/// web page changes none of them, and a revision that left them out would
/// let the store delete files the picture still shows. 409 with the record
/// as it is when another save arrived first, as PSF Studio's save answers.
pub async fn save_route<S: StackHost>(
    State(state): State<Arc<S>>,
    ctx: RouteCatalog,
    access: Option<Extension<RequestAccess>>,
    Path((_db, id)): Path<(String, String)>,
    Json(body): Json<SaveRequest>,
) -> Result<Response, AppError> {
    let by = saved_by(access);
    let draft = kept_draft(state.as_ref(), ctx.catalog().id.as_str(), &id, &body.draft)?;
    let (job_state, job_ctx) = (Arc::clone(&state), Arc::clone(&ctx.stack_catalog()));
    let saved = off_the_runtime(move || {
        let (state, ctx) = (&job_state, &job_ctx);
        if !psf_guard_studio_pictures::studio_documents::valid_id(&id) {
            return Err(AppError::BadRequest(format!(
                "{id:?} is not a document's id"
            )));
        }
        let _one_at_a_time = state.lock_studio_documents();
        state.refuse_studio_write_during_move(ctx.catalog().id.as_str())?;
        let store = picture::documents(state.as_ref(), ctx)?;
        let record = store
            .record(&id)
            .map_err(|error| AppError::BadRequest(error.to_string()))?
            .ok_or(AppError::NotFound)?;
        // A base that is not the newest revision is a conflict, which the
        // store answers; its files are then not read.
        let files = record
            .revisions
            .iter()
            .find(|revision| revision.revision == body.base_revision)
            .map(|revision| revision.files.clone())
            .unwrap_or_default();
        let document: Value = serde_json::from_str(&draft.document.to_json())
            .map_err(|error| AppError::InternalError(error.to_string()))?;
        store
            .save(
                &id,
                Save {
                    base_revision: body.base_revision,
                    document,
                    files,
                    preview: None,
                    name: None,
                    stacks: None,
                    saved_from: Some(SAVED_FROM_WEB.to_string()),
                },
                &by,
                unix_now(),
            )
            .map_err(|error| AppError::BadRequest(error.to_string()))?
            .ok_or(AppError::NotFound)
    })
    .await?;
    Ok(match saved {
        Saved::Saved(record) => Json(ApiResponse::success(record)).into_response(),
        Saved::Conflict(record) => {
            psf_guard_api::response::changed_response(record.saved_since_message(), record)
        }
    })
}
