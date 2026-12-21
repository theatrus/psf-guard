//! The scaffolding of PSF-Studio: a staged document, evaluated by region.
//!
//! See "The document" in `docs/design/psf-studio.md`.
//! This module has no window and no GPU code; the canvas and the panes call
//! it. It builds on [`crate::image_steps`].
//!
//! Three rules keep memory bounded for very large images:
//!
//! 1. Everything reads by region ([`RegionReader`]). A step applied to a
//!    source ([`Applied`]) is itself a reader, so stages stack and none holds
//!    more than the block it is working on.
//! 2. A reader reports the peak bytes a region needs before it is read.
//! 3. A read over the [`MemoryBudget`] is cut into tiles ([`read_within`]),
//!    or refused. Nothing falls back to loading a whole image.
//!
//! A [`TileStore`] keeps an image on disk in tiles, with a pyramid of
//! reduced levels, and reads any region of any level.

mod budget;
mod controls;
mod crop;
#[cfg(test)]
mod crop_tests;
mod depth;
mod describe;
mod document;
mod edit;
mod error;
mod flow;
mod input_name;
mod input_scope;
mod junction;
pub mod layer_color;
mod layer_masks;
mod palette;
mod partial_recipe;
mod pipeline;
mod place;
mod recipe;
mod row_text;
mod second_stretch;
mod source;
mod star_removal_place;
#[cfg(test)]
mod star_removal_place_tests;
mod step;
mod step_defaults;
mod step_settings;
mod step_target;
mod steps_video;
mod store;
mod stretch_defaults;
mod stretch_links;
mod stroke;
mod video;
mod view;

#[cfg(test)]
mod describe_tests;
#[cfg(test)]
mod edit_tests;
#[cfg(test)]
mod flow_tests;
#[cfg(test)]
mod input_scope_tests;
#[cfg(test)]
mod partial_recipe_tests;
#[cfg(test)]
mod place_tests;
#[cfg(test)]
mod recipe_tests;
#[cfg(test)]
mod step_target_tests;
#[cfg(test)]
mod store_tests;
#[cfg(test)]
mod stretch_links_tests;
#[cfg(test)]
mod test_steps;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tree_rows_tests;
#[cfg(test)]
mod view_tests;

pub use budget::{read_within, MemoryBudget};
pub use controls::{
    addable_picture_steps, amount_key, amount_range, compress_controls, control_label,
    control_schema, control_value, ghs_hdr_value, is_hdr_setting, is_layered_stretch,
    keep_stretch_valid, layer_controls, opacity_control, picture_controls, range_mask_controls,
    set_control, shown_controls, star_hdr, star_keeps_color, star_preserve_highlights,
    step_control_label, step_controls, stretch_settings, takes_core_compression, web_picture_steps,
    Choice, Control, ControlContext, ControlKind, MultiscaleOf, Shown, StepControls,
    ADJUSTMENT_NAMES, BALANCE_CONTROLS, COLOR_STRATEGIES, COMPRESS_DEFAULTS, COMPRESS_STEPS,
    CORE_SCALE, CORE_THRESHOLD, CURVE_CHANNELS, DECONVOLUTION_SETTINGS, DEFAULT_HDR_KNEE,
    DEFAULT_HEADROOM, DEFAULT_ROLL_OFF_KNEE, GHS_HEADROOM_START, GHS_HEADROOM_STRENGTH,
    GRADING_GROUPS, HDR_KNEE, HDR_TO_SDR_KEYS, HEADROOM, MASKED_ITERATIONS, MAX_SKY_FLOOR,
    MIXER_GROUPS, MULTISCALE_MODE, MULTISCALE_MODES, MULTISCALE_MODE_LABEL, PICTURE_STEPS,
    PICTURE_STEP_GROUPS, RANGE_BRIGHTEST, RANGE_MAX_FEATHER, RANGE_TOP_POSITION, ROLL_OFF_KNEE,
    SPLIT_LABELS, STAR_HEADROOM_AMOUNT, STAR_HEADROOM_FROM, STAR_KEEP_COLOR,
    STAR_PRESERVE_HIGHLIGHTS, STAR_PRESERVE_HIGHLIGHTS_DEFAULT, STRETCHES, TONE_SCALES,
};
pub use crop::{crop_limit, turned, CropFrame, CropGrip, CropHandle, MIN_CROP};
pub use depth::{distance_words, DepthPlane, DepthPlanes, DepthSide};
pub use describe::describe_edit;
pub(crate) use document::StepScope;
pub use document::{
    can_be_own, is_generated_name, layer_files_folder, pixel_math_expressions, pixel_math_is_split,
    pixel_math_rescales, shown_name, stored_file_name, BlendMode, ColorRange, CropRecord, Document,
    LayerFile, LayerRecord, LayerSource, MaskRecord, MaskShape, ObjectMask, PaletteUse,
    PixelMathTemplate, SaturatedStarsMask, SharedMask, Stage, StageKind, StarCatalogChange,
    StepKind, StepRecord, TemplateExpressions, DOCUMENT_VERSION, EDITED_LAYER_NAME,
    MAX_GROUP_DEPTH, PIXEL_MATH_CHANNELS, PIXEL_MATH_RGB, PIXEL_MATH_TEMPLATES,
    STAR_CATALOG_COLOR_MOST, UNTITLED_PICTURE,
};
pub use edit::{apply_edits, EditCommand, EDITOR_ONLY};
pub use error::StudioError;
pub use flow::{
    adjustment_layer, broadband_sum_input, calibration_settings, changes_input,
    color_setup_from_document, document_from_color_setup, fit_reference, flow_operations,
    input_program, input_step_drop_index, is_tool_step, keeps_empty_edges, line_sum_input,
    move_input_step_beside, move_linear_step, new_tool_step_index, short_exposures,
    short_exposures_offered, source_step, split_tool_chains, star_stretch_members,
    star_stretch_step, stars_channel, stars_follow_star_stretch, stars_layer, step_channel,
    stretched_channel, sum_input, sum_inputs, tool_of, tool_operation, tool_step,
    usual_fit_reference, COLOR_SUM_LEVEL, EMPTY_EDGES_KEPT, EMPTY_EDGES_KEY, EMPTY_EDGES_LEFT_OUT,
    FIT_REFERENCE_KEY, LINE_SUM_LEVEL, SHIFTED_PASS_KEY, SHORT_EXPOSURES_KEY, STARS_SHOWN_KEY,
    SUPER_LUMINANCE_LEVEL, TOOL_PROVIDERS,
};
pub use input_name::{made_input, numbered, InputName, Made};
pub(crate) use input_scope::InputScope;
pub use input_scope::{
    band_in_set, input_group_members, input_group_of, is_input_adjustment, is_input_group,
    stack_groups,
};
pub use junction::{open_in_editor_command, size_and_time, FileStamp, Junction, JunctionState};
pub use layer_masks::{clip_base, layer_masks, layers_clipped_to, ClipPart, LayerMask, MaskParts};
pub use palette::{
    balance_colors, band_layer, channel_label, color_from_hue, color_word, default_palette, hue_of,
    input_label, input_stack_label, layer_name, layer_name_of, outside_gamut, palettes_for,
    stack_label, within_gamut, Palette, PaletteLayer, PaletteMask, PALETTES,
};
pub use partial_recipe::{PartialChange, PartialRecipe, RecipeChange, PARTIAL_RECIPES};
pub use pipeline::{level_for_zoom, Pipeline, PreviewChain};
pub use place::{
    input_steps, nesting_group, panes, tree_rows, InputStep, Place, Row, Split, StretchShown,
    TreeFolds, TreeRow, TreeSection,
};
pub use recipe::{
    recipes_for, starting_recipe, PartKind, Recipe, RecipeSteps, Route, COMET_RECIPE, GOLD_PALETTE,
    MASKED_RECIPE_BACKGROUND, RECIPES,
};
pub use row_text::{
    clipped_to, counted, group_applies_to, input_step_applies_to, layer_words, mask_words,
    stack_words,
};
pub use second_stretch::{
    CoreStretch, SecondStretch, SECOND_STRETCH_BACKGROUND, SECOND_STRETCH_BACKGROUNDS,
};
pub use source::{MemoryImage, RegionReader};
pub use star_removal_place::{StarRemovalRuns, MODEL_RUNS_BEFORE_STRETCH, STAR_REMOVAL_RUNS_HELP};
pub use step::{Applied, LevelForm, MaskSource, Masked, Step};
pub use step_defaults::{
    core_compression, filled_settings, measured_settings, separate_setting, separated_parts,
    settings_while_measured, shifted_pass, sky_floor, stars_shown, starting_background_model,
    starting_balance, starting_later_stretch_settings, starting_multiscale_background,
    starting_settings, starting_stretch_kind, starting_surface_background, step_amount,
    step_operations, step_setting, Drawing, Evidence, Operation, Source, AMOUNT, BALANCE,
    BALANCE_SETTINGS, BLACK_POINT_SPREADS, CORE_COMPRESSION, SKY_FLOOR, STEP_OPERATIONS,
};
pub use step_settings::{SettingChange, SettingValue, StepSetting};
pub use step_target::{InHand, StepTarget, TargetChoice};
pub use steps_video::{
    KeyMeasure, KeyPicture, KeySetting, KeyView, KeysShown, SettingState, SettingsShown, ShownUpTo,
    StepChange, StepDetail, StepKey, StepPoint, StepsVideo, STACKS_NAME,
};
pub use store::{SampleFormat, StoreLevel, StoreOptions, TileStore};
pub use stretch_defaults::{
    filled_stretch, new_stretch, starting_stretch, stretch_setting, FAINT_LIGHT,
    STARTING_FAINT_LIGHT,
};
pub use stroke::{GradientShape, Heal, HealSurface, MaskGradient, PaintedMask, Stroke, StrokeMode};
pub use video::{ParallaxVideo, VideoFrame, VideoStop};
pub use view::{
    own_step_for_channel, plan, replaces_shared_step, shared_step_of, step_shown_for, ChannelPlan,
    DisplayStretch, OwnUntil, PlannedStretch, StackEntry, Subject, UpTo, View, ViewPlan,
};
