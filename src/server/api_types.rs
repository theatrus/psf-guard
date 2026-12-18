//! The browser's API types that are generated from the server's response
//! types, so a field added here reaches TypeScript without being typed
//! twice.
//!
//! Each file under `static/src/generated/api/` is written from the Rust
//! types listed in [`FILES`]. The test in this module fails when a file on
//! disk differs from what the types generate; run it with
//! `PSF_GUARD_WRITE_API_TYPES=1` to write the files again.

use std::any::TypeId;
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use ts_rs::{Config, TypeVisitor, TS};

/// One generated declaration: how to write the type's TypeScript, and how
/// to visit the types it uses.
pub(in crate::server) struct Declaration {
    text: fn(&Config) -> String,
    visit: fn(&mut TypeNames),
}

pub(in crate::server) const fn declaration<T: TS + 'static>() -> Declaration {
    Declaration {
        text: declaration_text::<T>,
        visit: TypeNames::visit::<T>,
    }
}

/// The type's doc comment and its TypeScript.
fn declaration_text<T: TS>(config: &Config) -> String {
    format!(
        "{}export {}",
        T::docs().unwrap_or_default(),
        one_field_per_line(&T::decl(config))
    )
}

/// Every TypeScript name the declared types use, directly or through their
/// fields, with each distinct declaration given under that name. Two Rust
/// types that share a TypeScript name would otherwise leave one of them
/// undeclared.
struct TypeNames<'a> {
    config: &'a Config,
    visited: HashSet<TypeId>,
    declarations: BTreeMap<String, Vec<String>>,
    /// The Rust type behind each TypeScript name, for messages.
    rust_names: BTreeMap<String, &'static str>,
}

impl TypeVisitor for TypeNames<'_> {
    fn visit<T: TS + 'static + ?Sized>(&mut self) {
        if T::output_path().is_none() || !self.visited.insert(TypeId::of::<T>()) {
            return;
        }
        let declaration = T::decl(self.config);
        self.rust_names
            .entry(T::ident(self.config))
            .or_insert(std::any::type_name::<T>());
        let known = self.declarations.entry(T::ident(self.config)).or_default();
        if !known.contains(&declaration) {
            known.push(declaration);
        }
        T::visit_dependencies(self);
    }
}

impl TypeNames<'_> {
    /// The names a declared type and its fields use. A function pointer
    /// cannot carry the visitor's lifetime, so this takes it through
    /// [`TypeVisitor::visit`].
    fn visit<T: TS + 'static>(names: &mut TypeNames) {
        <TypeNames as TypeVisitor>::visit::<T>(names);
    }
}

/// The generated files, each with the types it declares, in order. A file
/// imports the types it uses from the other files.
const FILES: &[(&str, &[&[Declaration]])] = &[
    (
        "calibrations.ts",
        &[&[
            declaration::<psf_stacking::calibration::QualityCounts>(),
            declaration::<psf_stacking::calibration::browse::FrameSort>(),
            declaration::<crate::server::calibration_browser::render::FrameView>(),
            declaration::<crate::server::calibration_browser::render::FrameSize>(),
            declaration::<crate::server::calibration_browser::render::FrameStretch>(),
            declaration::<crate::server::calibration_browser::ListQuery>(),
            declaration::<psf_stacking::calibration::browse::GradeFilter>(),
            declaration::<crate::server::calibration_quality::CalibrationQualityResponse>(),
            declaration::<seiza_calibration::library::AlikeRangeNote>(),
            declaration::<seiza_calibration::LightRotation>(),
            declaration::<seiza_calibration::library::FlatFamily>(),
            declaration::<seiza_calibration::flat_response::groups::Placement>(),
            declaration::<seiza_calibration::Finding>(),
            declaration::<seiza_calibration::IlluminationProfile>(),
            declaration::<seiza_calibration::dust::Optics>(),
            declaration::<seiza_calibration::flat_response::Side>(),
            declaration::<seiza_calibration::flat_response::groups::AngleTerm>(),
            declaration::<seiza_calibration::DarkMeasurement>(),
            declaration::<seiza_calibration::library::EventNote>(),
            declaration::<seiza_calibration::FindingCode>(),
            declaration::<seiza_calibration::library::FlatCorrection>(),
            declaration::<seiza_calibration::library::FlatRecord>(),
            declaration::<seiza_calibration::FrameVerdict>(),
            declaration::<seiza_calibration::Grade>(),
            declaration::<seiza_calibration::library::rules::GradeLimits>(),
            declaration::<seiza_calibration::library::GroupNote>(),
            declaration::<seiza_calibration::flat_response::groups::LightChoice>(),
            declaration::<seiza_calibration::library::rules::RuleSource>(),
            declaration::<seiza_calibration::dust::SeenIn>(),
            declaration::<psf_stacking::calibration::FlatSetVerdict>(),
            declaration::<psf_stacking::calibration::browse::FindingDetail>(),
            declaration::<seiza_calibration::library::CalibrationKind>(),
            declaration::<seiza_calibration::library::QualityOverride>(),
            declaration::<seiza_calibration::library::ValidDirection>(),
            declaration::<seiza_calibration::library::StoredMeasurement>(),
            declaration::<seiza_calibration::dust::DustFeature>(),
            declaration::<seiza_calibration::dust::DustShape>(),
            declaration::<seiza_calibration::dust::Edge>(),
            declaration::<seiza_calibration::dust::Vignetting>(),
            declaration::<seiza_calibration::library::ChoiceNote>(),
            declaration::<seiza_calibration::library::FlatBasis>(),
            declaration::<seiza_calibration::library::rules::RuleNote>(),
            declaration::<seiza_calibration::library::rules::RuleValue>(),
            declaration::<crate::server::flat_choices::BulkChangeOption>(),
            declaration::<crate::server::flat_groups::ConflictView>(),
            declaration::<psf_stacking::calibration::FrameSpan>(),
            declaration::<psf_stacking::calibration::GradeOutcome>(),
            declaration::<psf_stacking::calibration::MeasureOutcome>(),
            declaration::<crate::server::flat_group_use::GroupMaster>(),
            declaration::<crate::server::flat_history::HistoryState>(),
            declaration::<crate::server::flat_history::HistoryRecord>(),
            declaration::<crate::server::stack_preview::calibration_masters::MasterUsage>(),
            declaration::<psf_stacking::calibration::health::NightFilterLights>(),
            declaration::<psf_stacking::calibration::flat_groups::job::PassOutcome>(),
            declaration::<crate::server::flat_group_use::ProjectLights>(),
            declaration::<crate::server::calibration_browser::ProjectUse>(),
            declaration::<crate::server::calibration_duplicates::Repaired>(),
            declaration::<crate::server::flat_groups::WidestView>(),
            declaration::<psf_stacking::calibration::FrameGrade>(),
            declaration::<psf_stacking::calibration::CalibrationFrameSummary>(),
            declaration::<psf_stacking::calibration::health::HealthLevel>(),
            declaration::<psf_stacking::calibration::health::HealthCode>(),
            declaration::<psf_stacking::calibration::CalibrationRigSummary>(),
            declaration::<psf_stacking::calibration::CalibrationLibrarySummary>(),
            declaration::<psf_stacking::calibration::CalibrationMutationOutcome>(),
            declaration::<crate::server::calibration_browser::LibraryMaster>(),
            declaration::<crate::server::calibration_browser::LibraryMasterCatalog>(),
            declaration::<psf_stacking::calibration::browse::BrowsedFrame>(),
            declaration::<psf_stacking::calibration::browse::FramePage>(),
            declaration::<psf_stacking::calibration::browse::CalibrationSession>(),
            declaration::<psf_stacking::calibration::browse::LibraryFacets>(),
            declaration::<psf_stacking::calibration::browse::SessionPage>(),
            declaration::<psf_stacking::calibration::project_scope::ScopeRig>(),
            declaration::<psf_stacking::calibration::project_scope::ProjectScope>(),
            declaration::<psf_stacking::calibration::browse::FrameMetric>(),
            declaration::<psf_stacking::calibration::browse::FrameSessionDust>(),
            declaration::<psf_stacking::calibration::browse::FrameDetail>(),
            declaration::<crate::server::calibration_health::ProjectHealthSummary>(),
            declaration::<crate::server::calibration_health::CalibrationHealthResponse>(),
            declaration::<psf_stacking::calibration::health::HealthFinding>(),
            declaration::<crate::server::calibration_health::LightMark>(),
            declaration::<crate::server::calibration_health::LightMarksResponse>(),
            declaration::<psf_stacking::calibration::health::ProjectHealth>(),
            declaration::<crate::server::calibration_health::ProjectHealthResponse>(),
            declaration::<psf_stacking::calibration::TwinMember>(),
            declaration::<psf_stacking::calibration::TwinGroup>(),
            declaration::<psf_stacking::calibration::InvalidatedMaster>(),
            declaration::<psf_stacking::calibration::DuplicateReport>(),
            declaration::<psf_stacking::calibration::RepairOutcome>(),
            declaration::<crate::server::calibration_duplicates::PlanChange>(),
            declaration::<crate::server::calibration_duplicates::DuplicateJobStatus>(),
            declaration::<psf_stacking::calibration::ProjectCalibrationReport>(),
            declaration::<psf_stacking::calibration::CalibrationKindSummary>(),
            declaration::<psf_stacking::calibration::CalibrationNightReport>(),
            declaration::<psf_stacking::calibration::CalibrationNightFilter>(),
            declaration::<psf_stacking::calibration::UncalibratedLight>(),
            declaration::<psf_stacking::calibration::ProjectCalibrationGaps>(),
            declaration::<psf_stacking::calibration::FlatNearMiss>(),
            declaration::<psf_stacking::calibration::FlatsNotUsed>(),
            declaration::<psf_stacking::calibration::ExternalMasterNote>(),
            declaration::<crate::server::flat_history::HistoryList>(),
            declaration::<crate::server::flat_groups::FlatGroupsView>(),
            declaration::<crate::server::flat_groups::RigView>(),
            declaration::<crate::server::flat_groups::OverrideView>(),
            declaration::<psf_stacking::calibration::night::ClockRun>(),
            declaration::<crate::server::flat_groups::PairView>(),
            declaration::<crate::server::flat_groups::UnmeasuredView>(),
            declaration::<crate::server::flat_groups::SpotTotals>(),
            declaration::<crate::server::flat_groups::EventView>(),
            declaration::<crate::server::flat_groups::SpotView>(),
            declaration::<crate::server::flat_groups::VignettingView>(),
            declaration::<crate::server::flat_groups::FamilyView>(),
            declaration::<crate::server::flat_groups::GroupView>(),
            declaration::<crate::server::flat_groups::MemberPairView>(),
            declaration::<crate::server::flat_group_use::LightCounts>(),
            declaration::<crate::server::flat_group_use::GroupUse>(),
            declaration::<crate::server::flat_group_use::FlatGroupUseView>(),
            declaration::<crate::server::flat_groups::SessionPlace>(),
            declaration::<crate::server::flat_groups::SessionView>(),
            declaration::<crate::server::flat_groups::SplitView>(),
            declaration::<crate::server::flat_choices::LightChoiceOptions>(),
            declaration::<crate::server::calibration_quality::CalibrationQualityProgress>(),
            declaration::<psf_stacking::calibration::night::SiteBackfillOutcome>(),
            declaration::<crate::server::frame_sites::FrameSitesStatus>(),
            declaration::<crate::server::flat_measure::FlatMeasureStatus>(),
        ]],
    ),
    (
        "images.ts",
        &[&[
            declaration::<crate::server::api::ScoringOverrideQuery>(),
            declaration::<crate::server::handlers::newest_lights::NewestLights>(),
            declaration::<crate::server::handlers::newest_lights::NewestLight>(),
            declaration::<crate::server::handlers::newest_lights::NightFrame>(),
            declaration::<crate::server::handlers::newest_lights::FrameNumbers>(),
            declaration::<crate::server::preview_queue::GenerationStatus>(),
            declaration::<crate::server::api::SequenceAnalysisQuery>(),
            declaration::<seiza_satellites::PixelPoint>(),
            declaration::<seiza_satellites::PixelSegment>(),
            declaration::<seiza_satellites::trail_alignment::PixelTrailAlignmentStatus>(),
            declaration::<seiza_satellites::trail_alignment::PixelTrailNotEvaluatedReason>(),
            declaration::<seiza_satellites::BrightTrailRiskLevel>(),
            declaration::<seiza_satellites::trail_alignment::PixelTrailAlignment>(),
            declaration::<crate::sequence_analysis::ComparedOn>(),
            declaration::<psf_stacking::calibration::ExplainedLight>(),
            declaration::<psf_stacking::calibration::MeasuredAlike>(),
            declaration::<psf_stacking::calibration::RefusedFrames>(),
            declaration::<crate::server::frame_shapes::FrameSize>(),
            declaration::<crate::sequence_analysis::IssueCategory>(),
            declaration::<crate::sequence_analysis::NormalizedMetrics>(),
            declaration::<crate::sequence_analysis::PointingQuality>(),
            declaration::<crate::sequence_analysis::SatelliteFrameMetrics>(),
            declaration::<crate::satellites::SatelliteCatalogState>(),
            declaration::<crate::satellites::SatelliteCatalogProvenance>(),
            declaration::<crate::satellites::SatelliteExposureContext>(),
            declaration::<crate::satellites::SatelliteRiskSummary>(),
            declaration::<crate::server::api::ImageResponse>(),
            declaration::<crate::server::api::ImageCopy>(),
            declaration::<crate::server::api::StarInfo>(),
            declaration::<crate::server::api::StarDetectionResponse>(),
            declaration::<crate::server::api::TiltCell>(),
            declaration::<crate::server::api::TiltCorner>(),
            declaration::<crate::server::api::TiltSummaryInfo>(),
            declaration::<crate::satellites::SatelliteTrackPrediction>(),
            declaration::<crate::satellites::SatelliteAnalysis>(),
            declaration::<crate::satellites::SatelliteAnalysisStatus>(),
            declaration::<crate::server::api::ImageQuery>(),
            declaration::<crate::server::api::UpdateGradeRequest>(),
            declaration::<crate::server::api::PreviewOptions>(),
            declaration::<psf_stacking::calibration::health::LightFinding>(),
            declaration::<psf_stacking::calibration::NightFrames>(),
            declaration::<psf_stacking::calibration::KeptOutFrame>(),
            declaration::<psf_stacking::calibration::SuspectFrame>(),
            declaration::<psf_stacking::calibration::KindExplanation>(),
            declaration::<psf_stacking::calibration::flat_groups::ChoiceOptions>(),
            declaration::<psf_stacking::calibration::flat_groups::ChangeOption>(),
            declaration::<psf_stacking::calibration::flat_groups::GroupOption>(),
            declaration::<psf_stacking::calibration::CalibrationExplanation>(),
            declaration::<psf_stacking::calibration::ExplainedRules>(),
            declaration::<crate::server::api::SequenceAnalysisResponse>(),
            declaration::<crate::server::api::TargetFilterScoreResponse>(),
            declaration::<crate::server::api::TargetFilterRollupResponse>(),
            declaration::<crate::server::api::ScoredSequenceResponse>(),
            declaration::<crate::sequence_analysis::QualityRegionOverlay>(),
            declaration::<crate::sequence_analysis::StarMeasure>(),
            declaration::<crate::sequence_analysis::FrameStars>(),
            declaration::<crate::sequence_analysis::ImageQualityResult>(),
            declaration::<crate::server::spatial_scan::SpatialScanProgress>(),
            declaration::<crate::server::api::SpatialScanStatusResponse>(),
            declaration::<crate::server::api::QualityScanScopeStatus>(),
            declaration::<crate::server::api::SpatialScanStatusQuery>(),
            declaration::<crate::server::api::SpatialScanRequest>(),
            declaration::<crate::server::quality_backfill::QualityBackfillProgress>(),
            declaration::<crate::server::api::QualityBackfillStatusResponse>(),
            declaration::<crate::server::api::QualityBackfillRequest>(),
            declaration::<crate::sequence_analysis::SequenceSummary>(),
            declaration::<crate::sequence_analysis::ReferenceValues>(),
            declaration::<crate::server::api::ImageQualityContextResponse>(),
        ]],
    ),
    (
        "import.ts",
        &[&[
            declaration::<crate::commands::import::ImportScope>(),
            declaration::<crate::commands::import::NewTargets>(),
            declaration::<crate::db_registry::AutoImportSettings>(),
            declaration::<crate::commands::import::scan_rules::ScanRuleReport>(),
            declaration::<crate::commands::import::scan_rules::LeftOutReason>(),
            declaration::<crate::commands::import::LeftOutSummary>(),
            declaration::<crate::commands::import::OtherRigSummary>(),
            declaration::<crate::commands::import::UnmatchedSummary>(),
            declaration::<crate::commands::import::UnplannedSummary>(),
            declaration::<crate::commands::import::ProjectSummary>(),
            declaration::<crate::commands::import::AttachSummary>(),
            declaration::<crate::commands::import::wbpp_masters::WbppMasterPlan>(),
            declaration::<crate::frame_derivatives::PairingReport>(),
            declaration::<crate::calibration::CalibrationImportOutcome>(),
            declaration::<crate::commands::import::ImportOutcome>(),
            declaration::<crate::server::import_job::ImportJobProgress>(),
        ]],
    ),
    (
        "catalog.ts",
        &[&[
            declaration::<crate::server::organization::OrganizationDestination>(),
            declaration::<crate::server::organization::TargetMoveDestination>(),
            declaration::<crate::server::organization::OrganizationOperation>(),
            declaration::<crate::server::organization::OrganizationProfileChange>(),
            declaration::<crate::server::organization::OrganizationTemplateChange>(),
            declaration::<crate::server::organization::OrganizationPreview>(),
            declaration::<crate::server::organization::OrganizationResult>(),
            declaration::<crate::server::organization::OrganizationProject>(),
            declaration::<crate::server::organization::OrganizationTarget>(),
            declaration::<crate::server::organization::OrganizationDestinations>(),
            declaration::<crate::server::api::FileCheckResponse>(),
            declaration::<crate::server::api::DirectoryTreeResponse>(),
            declaration::<crate::server::api::CacheRefreshProgressResponse>(),
            declaration::<crate::ts_guids::GuidGap>(),
            declaration::<crate::server::handlers::GuidReport>(),
            declaration::<crate::server::handlers::GuidFillReport>(),
            declaration::<crate::renamed_lights::Light>(),
            declaration::<crate::renamed_lights::RenamedPair>(),
            declaration::<crate::renamed_lights::HeldPair>(),
            declaration::<crate::server::renamed_lights::RenamedLightsReport>(),
            declaration::<crate::server::renamed_lights::RenamedLightsMerged>(),
            declaration::<crate::imported_copies::ImportedCopies>(),
            declaration::<crate::imported_copies::HeldCopies>(),
            declaration::<crate::imported_copies::EmptyProject>(),
            declaration::<crate::imported_copies::KeptProject>(),
            declaration::<crate::imported_copies::FoldPlan>(),
            declaration::<crate::server::imported_copies::ImportedCopiesReport>(),
            declaration::<crate::server::imported_copies::MergeOutcome>(),
        ]],
    ),
    (
        "common.ts",
        &[&[
            declaration::<crate::server::api::ApiErrorCode>(),
            declaration::<crate::server::api::ApiRefreshStatus>(),
            declaration::<crate::server::api::ApiResponse<()>>(),
            declaration::<seiza_stacking::ContinuumPsfOptions>(),
            declaration::<seiza_stacking::ExternalParameterValue>(),
            declaration::<seiza_background::ModelConfig>(),
            declaration::<seiza_background::ProtectedRegion>(),
            declaration::<seiza_background::BackgroundConfig>(),
            declaration::<psf_studio_core::calibration::CalibrationFilters>(),
            declaration::<seiza_stacking::ContinuumFitOptions>(),
            declaration::<psf_studio_core::color::ContinuumMode>(),
            declaration::<seiza_stacking::ContinuumPhotometryOptions>(),
            declaration::<seiza_background::CorrectionMode>(),
            declaration::<seiza_stacking::EmissionFluxCalibration>(),
            declaration::<psf_studio_core::color::EmissionLineSettings>(),
            declaration::<seiza_stacking::ExternalParameterKind>(),
            declaration::<seiza_compose::NarrowbandBalanceOptions>(),
            declaration::<psf_studio_core::calibration::NarrowbandFilters>(),
            declaration::<psf_studio_core::tools::chain::WrittenStep>(),
            declaration::<psf_studio_core::calibration::StackColorWhiteReference>(),
            declaration::<crate::server::stack_preview::color::ColorInputProcessing>(),
            declaration::<psf_studio_core::color::EmissionProcessing>(),
            declaration::<seiza_stacking::ExternalToolParameter>(),
            declaration::<crate::server::stack_preview::color::narrowband::NarrowbandProcessing>(),
            declaration::<psf_studio_core::tools::chain::ProcessingChain>(),
            declaration::<psf_studio_core::color::StackBackgroundExtraction>(),
            declaration::<psf_studio_core::calibration::StackColorCalibration>(),
            declaration::<psf_studio_core::color::StackStretchRequest>(),
            declaration::<crate::server::stack_preview::color::StackColorProcessing>(),
            declaration::<seiza_deconvolution::DeconvolutionConfig>(),
            declaration::<seiza_stacking::ExternalToolSchema>(),
            declaration::<crate::server::api::TargetResponse>(),
            declaration::<crate::server::exposure_groups::ExposureGroup>(),
            declaration::<crate::astrometry::AstrometryAnalysisStatus>(),
            declaration::<crate::astrometry::AstrometrySolveMode>(),
            declaration::<crate::astrometry::AstrometryCatalogScope>(),
            declaration::<crate::astrometry::AstrometryCoordinateSource>(),
            declaration::<crate::astrometry::CatalogHitResponse>(),
            declaration::<crate::astrometry::PointingResult>(),
            declaration::<psf_studio_core::calibration::WcsResponse>(),
            declaration::<crate::astrometry::CatalogObjectIdentity>(),
            declaration::<crate::astrometry::OverlayOutlineResponse>(),
            declaration::<crate::astrometry::OverlayContourResponse>(),
            declaration::<crate::astrometry::OverlayObjectResponse>(),
            declaration::<crate::astrometry::AstrometryCatalogFileSignature>(),
            declaration::<crate::astrometry::AstrometryCatalogSignature>(),
            declaration::<crate::astrometry::AstrometrySourceFingerprint>(),
            declaration::<crate::astrometry::AstrometrySolverProvenance>(),
            declaration::<crate::astrometry::AstrometryAttemptOutcome>(),
            declaration::<crate::astrometry::AstrometrySolveAttempt>(),
            declaration::<crate::astrometry::AstrometrySolutionResponse>(),
            declaration::<crate::astrometry::AstrometryAnalysis>(),
            declaration::<crate::server::api::BatchGradeEntry>(),
            declaration::<crate::server::api::BatchGradeResponse>(),
            declaration::<crate::server::preview_queue::GenerationState>(),
        ]],
    ),
    (
        "databases.ts",
        &[&[
            declaration::<crate::ts_sync::Settings>(),
            declaration::<crate::ts_sync::Report>(),
            declaration::<crate::server::ts_sync::Job>(),
            declaration::<crate::commands::import::scan_rules::ScanRules>(),
            declaration::<crate::db_registry::RemoteImageUploadPlacement>(),
            declaration::<crate::db_registry::RemoteImageUploadTemplateSource>(),
            declaration::<crate::db_registry::RemoteClientKind>(),
            declaration::<crate::server::api::SyncContactSummary>(),
            declaration::<crate::server::api::RemoteClientSummary>(),
            declaration::<crate::server::api::RemoteImageUploadSummary>(),
            declaration::<crate::server::api::DatabaseSummary>(),
            declaration::<crate::server::api::SchedulerSyncKind>(),
            declaration::<crate::server::api::SchedulerSyncRequest>(),
            declaration::<crate::server::api::SchedulerSyncTableCounts>(),
            declaration::<crate::server::api::SchedulerSyncGradeCounts>(),
            declaration::<crate::server::api::SchedulerSyncCalibrationCounts>(),
            declaration::<crate::server::api::SchedulerSyncResponse>(),
            declaration::<crate::server::api::SchedulerSyncPreviewResponse>(),
            declaration::<crate::server::api::SchedulerSyncPreviewListEntry>(),
            declaration::<crate::server::api::CreateDatabaseRequest>(),
            declaration::<crate::server::api::CreateDatabaseResponse>(),
            declaration::<crate::server::peers::PeerSummary>(),
            declaration::<crate::server::peers::PeerCheck>(),
            declaration::<crate::server::peers::RemoteSyncRequest>(),
            declaration::<crate::server::peers::RemoteSyncResult>(),
        ]],
    ),
    ("planner.ts", crate::server::director::PLANNER_API_TYPES),
    (
        "collaboration.ts",
        crate::server::director::COLLABORATION_API_TYPES,
    ),
    (
        "nightPlans.ts",
        &[crate::server::director::NIGHT_PLAN_API_TYPES],
    ),
    (
        "projects.ts",
        &[&[
            declaration::<crate::server::api::ProjectResponse>(),
            declaration::<crate::server::api::TargetNavigationResponse>(),
            declaration::<crate::server::exposure_groups::ProjectProcessingSettings>(),
            declaration::<crate::server::api::DateRange>(),
            declaration::<crate::server::api::ProjectOverviewResponse>(),
            declaration::<crate::models::RecentImageSummary>(),
            declaration::<crate::server::api::TargetOverviewResponse>(),
            declaration::<crate::server::scheduler::ExposurePlanResponse>(),
            declaration::<crate::server::scheduler::ExposureTemplateResponse>(),
            declaration::<crate::server::scheduler::DeleteExposureTemplateResponse>(),
            declaration::<crate::server::scheduler::UpdateExposureTemplateRequest>(),
            declaration::<crate::server::scheduler::SchedulerTargetResponse>(),
            declaration::<crate::server::scheduler::ProjectSchedulerResponse>(),
            declaration::<crate::server::target_position::SkyPosition>(),
            declaration::<crate::server::target_position::RepairStatus>(),
            declaration::<crate::server::target_position::TargetPositionPreview>(),
            declaration::<crate::server::target_positions::TargetPositionsStatus>(),
            declaration::<crate::server::target_positions::TargetPositionsReport>(),
            declaration::<crate::server::target_positions::MovedTargets>(),
            declaration::<crate::server::target_positions::TargetMove>(),
            declaration::<crate::server::target_positions::MoveTargetsRequest>(),
            declaration::<crate::server::target_position::MoveOutcome>(),
            declaration::<crate::commands::project_removal::FrameCounts>(),
            declaration::<crate::server::project_removal::LinkedPlan>(),
            declaration::<crate::server::project_removal::RemovalPreview>(),
            declaration::<crate::commands::project_removal::Deletion>(),
            declaration::<crate::server::project_removal::RemovalOutcome>(),
            declaration::<crate::server::api::UpdateProjectRequest>(),
            declaration::<crate::server::api::UpdateTargetRequest>(),
            declaration::<crate::server::scheduler::CreateExposurePlanRequest>(),
            declaration::<crate::server::sky_coverage::SkyFilterTotal>(),
            declaration::<crate::server::sky_coverage::SkyFootprint>(),
            declaration::<crate::server::sky_coverage::SkyTarget>(),
            declaration::<crate::server::sky_coverage::SkyNight>(),
            declaration::<crate::server::sky_coverage::SkyTotals>(),
            declaration::<crate::server::sky_coverage::SkyCoverageResponse>(),
            declaration::<crate::server::api::OverallStatsResponse>(),
            declaration::<crate::server::api::RecentActivity>(),
            declaration::<crate::server::comets::CometSource>(),
            declaration::<crate::server::comets::TargetComet>(),
        ]],
    ),
    (
        "rejects.ts",
        &[&[
            declaration::<crate::commands::reject_removal::Scope>(),
            declaration::<crate::commands::reject_removal::FileKind>(),
            declaration::<crate::commands::reject_removal::PlannedFile>(),
            declaration::<crate::commands::reject_removal::PlannedFrame>(),
            declaration::<crate::commands::reject_removal::SkippedFrame>(),
            declaration::<crate::commands::reject_removal::RemovalPlan>(),
            declaration::<crate::commands::reject_removal::RemovedFrame>(),
            declaration::<crate::commands::reject_removal::ApplyReport>(),
            declaration::<crate::commands::reject_removal::RemovedBatch>(),
            declaration::<crate::commands::reject_removal::RemovedEntry>(),
            declaration::<crate::server::reject_removal::RemovedView>(),
            declaration::<crate::commands::reject_removal::RestoredFrame>(),
            declaration::<crate::commands::reject_removal::RestoreReport>(),
            declaration::<crate::commands::reject_removal::TrashReport>(),
            declaration::<crate::commands::reject_removal::PurgeReport>(),
            declaration::<crate::server::reject_removal::RemovalOutcome>(),
            declaration::<crate::server::reject_removal::RemovalJobStatus>(),
        ]],
    ),
    (
        "settings.ts",
        &[&[
            declaration::<seiza_calibration::library::rules::CheckMode>(),
            declaration::<seiza_calibration::library::rules::ChoiceOption>(),
            declaration::<seiza_calibration::library::rules::Effect>(),
            declaration::<seiza_calibration::library::rules::FieldKind>(),
            declaration::<seiza_calibration::library::rules::Group>(),
            declaration::<seiza_calibration::library::rules::FieldSpec>(),
            declaration::<seiza_calibration::library::rules::DarkChoice>(),
            declaration::<seiza_calibration::library::rules::ExternalMasterPolicy>(),
            declaration::<seiza_stacking::OverscanLevel>(),
            declaration::<psf_studio_core::studio::Shown>(),
            declaration::<psf_studio_core::studio::Choice>(),
            declaration::<crate::star_detection::RecordSource>(),
            declaration::<psf_stacking::choices::Condition>(),
            declaration::<crate::server::star_detection_settings::RecordView>(),
            declaration::<crate::processing_setups::ProcessingSetupRecord>(),
            declaration::<crate::config::StorageKind>(),
            declaration::<crate::pixinsight::InstallSource>(),
            declaration::<crate::server::storage::FolderSource>(),
            declaration::<crate::server::wbpp_storage::Volume>(),
            declaration::<crate::star_detection::hocus_focus::Average>(),
            declaration::<psf_stacking::choices::Setting>(),
            declaration::<psf_stacking::choices::ChoiceOption>(),
            declaration::<psf_stacking::choices::Control>(),
            declaration::<psf_stacking::choices::ChoiceGroup>(),
            declaration::<psf_stacking::choices::ChoiceSection>(),
            declaration::<psf_stacking::choices::Preset>(),
            declaration::<psf_stacking::choices::ChoiceList>(),
            declaration::<crate::server::stack_settings::StackMethodResponse>(),
            declaration::<psf_stacking::stacking::gpu::StackGpu>(),
            declaration::<crate::server::stack_settings::StackGpuResponse>(),
            declaration::<crate::server::scoring_defaults::ScoringDefaultsResponse>(),
            declaration::<crate::star_detection::DetectorChoice>(),
            declaration::<crate::star_detection::Sensitivity>(),
            declaration::<crate::star_detection::NoiseReduction>(),
            declaration::<crate::star_detection::HocusFocusVersion>(),
            declaration::<crate::star_detection::RigStarDetection>(),
            declaration::<crate::server::star_detection_settings::StarDetectionRigView>(),
            declaration::<crate::star_detection::nina_profile::ProfileSettings>(),
            declaration::<crate::star_detection::hocus_focus::HocusFocusKnobs>(),
            declaration::<crate::server::star_detection_settings::ProfileView>(),
            declaration::<crate::server::star_detection_settings::StarDetectionSettingsResponse>(),
            declaration::<crate::server::star_detection_settings::ImportProfileResponse>(),
            declaration::<crate::processing_setups::ProcessingSetupKind>(),
            declaration::<crate::server::processing_setups::ProcessingSetupsResponse>(),
            declaration::<crate::server::processing_setups::ImportSetupsResponse>(),
            declaration::<psf_studio_core::filter_sets::FilterSets>(),
            declaration::<psf_studio_core::filter_sets::FilterChoices>(),
            declaration::<crate::server::calibration_settings::RigSensor>(),
            declaration::<crate::server::calibration_settings::OverscanView>(),
            declaration::<crate::server::calibration_settings::RigSettingsView>(),
            declaration::<crate::server::calibration_settings::CalibrationSettingsResponse>(),
            declaration::<crate::server::stack_settings::WorkerSettingsResponse>(),
            declaration::<crate::server::stack_settings::StackSettingsResponse>(),
            declaration::<crate::server::export_settings::ExportSettingsResponse>(),
            declaration::<crate::pixinsight::PixInsightInstall>(),
            declaration::<crate::pixinsight::Detection>(),
            declaration::<crate::pixinsight::DisplayPlan>(),
            declaration::<crate::db_registry::WbppStoragePolicy>(),
            declaration::<crate::server::wbpp_storage::Report>(),
            declaration::<crate::server::wbpp_run::PixInsightSettingsResponse>(),
            declaration::<crate::server::astrobin_export::AstroBinSettingsResponse>(),
            declaration::<crate::server::cache_budget::VolumeReport>(),
            declaration::<crate::server::storage_settings::StorageFolderResponse>(),
            declaration::<crate::server::storage_settings::StorageSettingsResponse>(),
            declaration::<crate::server::storage_settings::UpdateStorageSettingsRequest>(),
            declaration::<crate::server::storage_settings::UpdateStorageFoldersRequest>(),
        ]],
    ),
    (
        "stackPreviews.ts",
        &[&[
            declaration::<crate::server::stack_preview::color::emission::CombinedColorRecipe>(),
            declaration::<crate::server::stack_preview::calibration_masters::MasterEntry>(),
            declaration::<crate::server::stack_preview::calibration_masters::MasterCatalog>(),
            declaration::<crate::server::stack_preview::stretch::StretchPendingStatus>(),
            declaration::<seiza_stacking::ContinuumClippingOrigin>(),
            declaration::<seiza_stacking::ContinuumTransfer>(),
            declaration::<seiza_background::ModelCandidateDiagnostics>(),
            declaration::<seiza_compose::ColorCalibrationModel>(),
            declaration::<seiza_stacking::ContinuumSource>(),
            declaration::<seiza_stacking::ContinuumTarget>(),
            declaration::<psf_studio_core::prepare::GaiaRelease>(),
            declaration::<seiza_stretch::GhsParams>(),
            declaration::<seiza_stretch::LayeredHdrParams>(),
            declaration::<seiza_stretch::LayeredParams>(),
            declaration::<seiza_stretch::MaskedParams>(),
            declaration::<seiza_stretch::MedianAnchorParams>(),
            declaration::<seiza_background::ModelSelectionDiagnostics>(),
            declaration::<seiza_background::SampleStatus>(),
            declaration::<psf_studio_core::calibration::StackColorCalibrationSkipReason>(),
            declaration::<seiza_stretch::StretchParams>(),
            declaration::<seiza_compose::space::WorkingSpace>(),
            declaration::<seiza_background::BackgroundSample>(),
            declaration::<seiza_stretch::ColorStrategy>(),
            declaration::<seiza_stacking::ContinuumOrigin>(),
            declaration::<seiza_stacking::ContinuumPixelValidation>(),
            declaration::<seiza_stacking::ContinuumPsfMatch>(),
            declaration::<seiza_stacking::ContinuumSkipReason>(),
            declaration::<seiza_stacking::ContinuumSources>(),
            declaration::<seiza_stacking::ContinuumStarDiagnostic>(),
            declaration::<seiza_background::FitDiagnostics>(),
            declaration::<seiza_background::FittedModel>(),
            declaration::<seiza_compose::NarrowbandChannelBalance>(),
            declaration::<psf_studio_core::calibration::StackColorCalibrationReport>(),
            declaration::<psf_studio_core::calibration::StackColorCalibrationSkip>(),
            declaration::<seiza_stretch::StretchModel>(),
            declaration::<seiza_stacking::AffineTransform>(),
            declaration::<seiza_stacking::SimilarityTransform>(),
            declaration::<seiza_stacking::ReferenceRegion>(),
            declaration::<seiza_background::BackgroundFit>(),
            declaration::<seiza_deconvolution::ChannelDiagnostics>(),
            declaration::<seiza_stacking::ContinuumDiagnostics>(),
            declaration::<seiza_stacking::ContinuumPlan>(),
            declaration::<seiza_compose::NarrowbandBalanceReport>(),
            declaration::<seiza_stretch::RobustStatistics>(),
            declaration::<seiza_stretch::StretchConfig>(),
            declaration::<crate::server::stack_preview::color::FollowedChannelProcessing>(),
            declaration::<crate::server::stack_preview::stretch::StackViewProcessingRequest>(),
            declaration::<
                crate::server::stack_preview::color::narrowband::LinearStarSeparationResult,
            >(),
            declaration::<psf_studio_core::calibration::StackColorCalibrationOutcome>(),
            declaration::<crate::server::stack_preview::StackJobState>(),
            declaration::<crate::server::stack_preview::StackGroupState>(),
            declaration::<crate::server::stack_preview::StackActivityKind>(),
            declaration::<crate::server::stack_preview::artifact::ArtifactSearchState>(),
            declaration::<crate::server::stack_preview::artifact::ArtifactMorphology>(),
            declaration::<psf_stacking::calibration::CalibrationMode>(),
            declaration::<psf_stacking::calibration::CalibrationSessionDetail>(),
            declaration::<psf_stacking::calibration::MasterBuildStage>(),
            declaration::<psf_stacking::stacking::StackFrameComet>(),
            declaration::<psf_stacking::stacking::snr::SnrCoverage>(),
            declaration::<psf_stacking::stacking::snr::SnrVerdict>(),
            declaration::<psf_stacking::stacking::snr::StackFrameOrder>(),
            declaration::<psf_studio_core::osc::OscMode>(),
            declaration::<psf_studio_core::color::StackColorRole>(),
            declaration::<psf_studio_core::stacked_comet::StackedComet>(),
            declaration::<psf_studio_core::stacked_comet::CometMotion>(),
            declaration::<psf_studio_core::calibration::CalibrationSensor>(),
            declaration::<crate::server::stack_preview::color::comet::ColorCometStack>(),
            declaration::<crate::server::stack_preview::color::narrowband::ColorStars>(),
            declaration::<crate::server::stack_preview::color::narrowband::NarrowbandResolution>(),
            declaration::<crate::server::stack_preview::live::LiveStackPreview>(),
            declaration::<crate::server::stack_preview::osc_bands::OscSplitState>(),
            declaration::<crate::server::stack_preview::automatic::RefreshReason>(),
            declaration::<crate::server::stack_preview::stretch::ReprocessingState>(),
            declaration::<crate::server::stack_preview::stretch::StackStretchInputRange>(),
            declaration::<crate::server::stack_preview::stretch::StackStretchSourceTransfer>(),
            declaration::<
                crate::server::stack_preview::color_calibration::StackColorCalibrationBasis,
            >(),
            declaration::<crate::server::stack_preview::color::StackColorCrop>(),
            declaration::<crate::server::stack_preview::color::StackColorKind>(),
            declaration::<crate::server::stack_preview::color::StackColorProgressPhase>(),
            declaration::<crate::server::stack_preview::color::StackColorProgressState>(),
            declaration::<crate::server::stack_preview::color::StackColorRcAstroResult>(),
            declaration::<crate::server::stack_preview::color::StackNarrowbandPalette>(),
            declaration::<psf_stacking::stacking::StackFrameDecision>(),
            declaration::<crate::server::stack_preview::artifact::ArtifactSearchResult>(),
            declaration::<crate::server::stack_preview::artifact::ArtifactSearchJob>(),
            declaration::<crate::server::stack_preview::StackInputImage>(),
            declaration::<psf_stacking::stacking::StackSkyOrientation>(),
            declaration::<psf_stacking::stacking::snr::SnrPoint>(),
            declaration::<psf_stacking::stacking::snr::SnrProjection>(),
            declaration::<psf_stacking::stacking::snr::SnrRegression>(),
            declaration::<psf_stacking::stacking::snr::SnrAnalysis>(),
            declaration::<psf_stacking::stacking::snr::ProgressiveSnr>(),
            declaration::<psf_stacking::stacking::FinalPassProgress>(),
            declaration::<psf_stacking::calibration::MasterBuildProgress>(),
            declaration::<crate::server::stack_preview::StackGroupStatus>(),
            declaration::<psf_stacking::stacking::maps::StackMaps>(),
            declaration::<crate::server::stack_preview::StackGroupComet>(),
            declaration::<psf_stacking::calibration::AppliedCalibration>(),
            declaration::<crate::server::stack_preview::StackPreviewJob>(),
            declaration::<crate::server::stack_preview::wbpp_stacks::WbppStackSource>(),
            declaration::<crate::server::stack_preview::wbpp_stacks::WbppImport>(),
            declaration::<crate::server::stack_preview::osc_bands::OscBandSource>(),
            declaration::<crate::server::stack_preview::osc_bands::OscSplitStatus>(),
            declaration::<crate::server::stack_preview::osc_bands::OscFilterMode>(),
            declaration::<crate::server::stack_preview::osc_bands::OscChannels>(),
            declaration::<crate::server::stack_preview::LatestStackPreviewGroup>(),
            declaration::<crate::server::stack_preview::LatestStackPreviews>(),
            declaration::<crate::server::stack_preview::processing_queue::ProcessingActivity>(),
            declaration::<crate::server::stack_preview::StackActivityEntry>(),
            declaration::<crate::server::stack_preview::ScheduledRefreshView>(),
            declaration::<crate::server::stack_preview::WaitingReapplyView>(),
            declaration::<crate::server::stack_preview::StackActivity>(),
            declaration::<psf_studio_core::tools::chain::RcAstroStepResult>(),
            declaration::<psf_studio_core::tools::chain::StackRcAstroResult>(),
            declaration::<psf_studio_core::tools::deconvolution::StackDeconvolutionResult>(),
            declaration::<crate::server::stack_preview::stretch::StackStretchPreview>(),
            declaration::<crate::server::stack_preview::stretch::Reprocessing>(),
            declaration::<crate::server::stack_preview::color::StackColorSource>(),
            declaration::<crate::server::stack_preview::color::StackColorSourceRef>(),
            declaration::<crate::server::stack_preview::color::emission::ContinuumLineResult>(),
            declaration::<psf_studio_core::calibration::StackColorFit>(),
            declaration::<crate::server::stack_preview::color::StackBackgroundProtection>(),
            declaration::<crate::server::stack_preview::color::StackColorPhaseProgress>(),
            declaration::<crate::server::stack_preview::color::StackColorProgress>(),
            declaration::<crate::server::stack_preview::color::StackColorChannelCoverage>(),
            declaration::<crate::server::stack_preview::color::StackColorCropReport>(),
            declaration::<crate::server::stack_preview::color::comet::ColorComet>(),
            declaration::<crate::server::stack_preview::color::StackColorJob>(),
            declaration::<crate::server::stack_preview::color::StackColorAvailableRole>(),
            declaration::<crate::server::stack_preview::color::StackColorTargetAvailability>(),
            declaration::<crate::server::stack_preview::color::StackColorCatalog>(),
        ]],
    ),
    (
        "stacking.ts",
        &[&[
            declaration::<psf_stacking::hosted::ExportLayout>(),
            declaration::<psf_stacking::stacking::method::StackWeighting>(),
            declaration::<psf_stacking::stacking::method::StackNormalization>(),
            declaration::<psf_stacking::stacking::method::StackRegistration>(),
            declaration::<psf_stacking::stacking::method::StackInterpolation>(),
            declaration::<psf_stacking::stacking::method::StackReference>(),
            declaration::<psf_stacking::stacking::method::StackFinalPass>(),
            declaration::<psf_stacking::stacking::method::StackDrizzle>(),
            declaration::<psf_stacking::stacking::method::StackMethod>(),
            declaration::<psf_stacking::stacking::StackScoringSettings>(),
            declaration::<psf_stacking::stacking::StarSource>(),
        ]],
    ),
    (
        "status.ts",
        &[&[
            declaration::<crate::config::SiteBannerConfig>(),
            declaration::<crate::server::api::ServerInfo>(),
            declaration::<crate::server::catalog_jobs::PausableJob>(),
            declaration::<crate::server::previews::PreviewKind>(),
            declaration::<crate::server::jobs::RowStatus>(),
            declaration::<crate::server::jobs::RowKind>(),
            declaration::<crate::server::jobs::RowQueue>(),
            declaration::<crate::server::jobs::RowControl>(),
            declaration::<crate::server::jobs::RowPause>(),
            declaration::<crate::server::jobs::LinkView>(),
            declaration::<crate::server::jobs::RowLink>(),
            declaration::<crate::server::jobs::JobRow>(),
            declaration::<crate::server::jobs::ScanResult>(),
            declaration::<crate::server::jobs::DatabaseJobs>(),
            declaration::<crate::server::jobs::JobsResponse>(),
            declaration::<crate::server::update_notice::ReleaseNotice>(),
            declaration::<crate::server::update_notice::UpdateNoticeStatus>(),
        ]],
    ),
    (
        "studio.ts",
        &[&[
            declaration::<crate::server::stack_preview::studio_render::routes::Missing>(),
            declaration::<crate::server::stack_preview::studio_render::routes::BatchStatus>(),
            declaration::<crate::server::stack_preview::studio_render::picture::PreviewSize>(),
            declaration::<psf_studio_core::studio::EditCommand>(),
            declaration::<psf_studio_core::studio::Place>(),
            declaration::<psf_studio_core::studio::Row>(),
            declaration::<crate::server::stack_preview::studio_render::RenderStatus>(),
            declaration::<crate::server::stack_preview::studio_render::picture::ExportFormat>(),
            declaration::<crate::server::stack_preview::studio_render::routes::ExportAnswer>(),
            declaration::<crate::studio_documents::FileUse>(),
            declaration::<crate::studio_documents::StackFingerprint>(),
            declaration::<crate::studio_documents::RevisionEntry>(),
            declaration::<crate::studio_documents::ExportEntry>(),
            declaration::<crate::studio_documents::DocumentRecord>(),
            declaration::<crate::studio_documents::DocumentSummary>(),
            declaration::<crate::studio_documents::Usage>(),
            declaration::<crate::server::studio_home::MoveStage>(),
            declaration::<crate::server::studio_home::MoveView>(),
            declaration::<crate::server::studio_home::StudioHomeResponse>(),
            declaration::<crate::server::studio_home::PreviewResponse>(),
            declaration::<psf_studio_core::studio::TreeSection>(),
            declaration::<crate::server::stack_preview::studio_render::web_edit::ControlValue>(),
            declaration::<crate::server::stack_preview::studio_render::web_edit::RangeMask>(),
            declaration::<crate::server::stack_preview::studio_render::web_edit::PictureSettings>(),
            declaration::<
                crate::server::stack_preview::studio_render::web_edit::PixelMathTemplateAnswer,
            >(),
            declaration::<crate::server::stack_preview::studio_render::web_edit::RowEdit>(),
            declaration::<crate::server::stack_preview::studio_render::web_edit::TreeRowAnswer>(),
            declaration::<crate::server::stack_preview::studio_render::web_edit::Offered>(),
            declaration::<crate::server::stack_preview::studio_render::web_edit::OfferedChange>(),
            declaration::<crate::server::stack_preview::studio_render::web_edit::OfferedPartial>(),
            declaration::<crate::server::stack_preview::studio_render::web_edit::Base>(),
            declaration::<crate::server::stack_preview::studio_render::web_edit::TreeAnswer>(),
            declaration::<crate::server::stack_preview::studio_render::web_edit::EditAnswer>(),
        ]],
    ),
    (
        "tools.ts",
        &[&[
            declaration::<crate::server::sky_map_admin::InstallProgress>(),
            declaration::<crate::server::sky_map_admin::SetView>(),
            declaration::<crate::server::sky_map_admin::MapView>(),
            declaration::<crate::server::sky_map_admin::SkyMapsView>(),
            declaration::<psf_studio_core::noise_model::SharpenCard>(),
            declaration::<psf_studio_core::noise_model::StarlessCard>(),
            declaration::<psf_studio_core::noise_model::Identity>(),
            declaration::<psf_studio_core::noise_model::ModelState>(),
            declaration::<psf_studio_core::noise_model::BackendLine>(),
            declaration::<psf_studio_core::noise_model::Installed>(),
            declaration::<crate::server::noise_model::DownloadPart>(),
            declaration::<crate::server::noise_model::DownloadProgress>(),
            declaration::<crate::server::noise_model::SeizaInstall>(),
            declaration::<psf_studio_core::tools::steps::Category>(),
            declaration::<crate::server::workers::rc_astro::ProviderReadiness>(),
            declaration::<crate::remote_work::steps::Remedy>(),
            declaration::<crate::server::workers::rc_astro::ProviderState>(),
            declaration::<crate::server::stack_preview::rc_astro::ProcessingCapabilities>(),
        ]],
    ),
    (
        "transfer.ts",
        &[&[
            declaration::<crate::commands::export::Placement>(),
            declaration::<crate::commands::export::wbpp::WbppQuality>(),
            declaration::<crate::commands::export::wbpp::WbppFastIntegration>(),
            declaration::<crate::commands::export::wbpp::WbppDrizzle>(),
            declaration::<crate::commands::export::wbpp::WbppRejection>(),
            declaration::<crate::commands::export::wbpp::WbppOptions>(),
            declaration::<crate::pixinsight::OutputFile>(),
            declaration::<crate::server::wbpp_run::StacksTakenIn>(),
            declaration::<crate::server::wbpp_run::WbppRunProgress>(),
            declaration::<crate::server::wbpp_run::PublishOutcome>(),
            declaration::<crate::server::wbpp_queue::QueuedRunSummary>(),
            declaration::<crate::server::wbpp_run::WbppActiveRun>(),
            declaration::<crate::server::wbpp_run::WbppQueuedActivity>(),
            declaration::<crate::server::wbpp_run::WbppActivity>(),
            declaration::<crate::server::wbpp_run::WbppRunStatusResponse>(),
            declaration::<crate::server::wbpp_run::StartWbppRunRequest>(),
            declaration::<crate::astrobin::AstroBinDetail>(),
            declaration::<crate::astrobin::AstroBinFilterEntry>(),
            declaration::<crate::astrobin::SeenFilter>(),
            declaration::<crate::server::astrobin_export::AstroBinFilterMapResponse>(),
            declaration::<crate::astrobin::AstroBinRow>(),
            declaration::<crate::astrobin::AstroBinExport>(),
            declaration::<crate::server::autoimport::AutoImportStatus>(),
            declaration::<crate::commands::export::ExportSummary>(),
            declaration::<crate::server::export_job::ExportJobProgress>(),
            declaration::<crate::server::api::ExportStatusResponse>(),
            declaration::<crate::server::api::ImportStatusResponse>(),
            declaration::<crate::server::api::ImportRequest>(),
            declaration::<crate::server::handlers::ImportFolder>(),
            declaration::<crate::frame_derivatives::PairingCounts>(),
            declaration::<crate::server::handlers::CalibratedCopiesResponse>(),
        ]],
    ),
    (
        "workers.ts",
        &[&[
            declaration::<crate::db_registry::WorkPlacement>(),
            declaration::<crate::remote_work::protocol::FileMode>(),
            declaration::<crate::server::workers::board::ToolLicense>(),
            declaration::<crate::server::workers::board::RunningSummary>(),
            declaration::<crate::server::workers::board::QueuedSummary>(),
            declaration::<crate::server::workers::board::SessionSummary>(),
            declaration::<crate::server::workers::routes::TokenSummary>(),
            declaration::<crate::server::workers::routes::Placement>(),
            declaration::<crate::server::workers::routes::WorkersResponse>(),
            declaration::<crate::server::workers::routes::CreateTokenRequest>(),
            declaration::<crate::server::workers::routes::CreatedToken>(),
        ]],
    ),
    (
        "astrometry.ts",
        &[&[
            declaration::<crate::astrometry::AstrometryResourceStatus>(),
            declaration::<crate::astrometry::AstrometryResourceCapability>(),
            declaration::<crate::astrometry::AstrometryResources>(),
            declaration::<crate::astrometry::AstrometryFeatures>(),
            declaration::<crate::astrometry::AstrometryCapabilities>(),
            declaration::<crate::astrometry::AstrometryResourceValidation>(),
            declaration::<crate::astrometry::AstrometryValidationReport>(),
            declaration::<crate::server::catalog_install::GaiaDr4Offer>(),
            declaration::<crate::server::catalog_install::CatalogInstallPreset>(),
            declaration::<crate::server::catalog_install::CatalogInstallPhase>(),
            declaration::<crate::server::catalog_install::CatalogInstallProgress>(),
            declaration::<crate::server::catalog_install::CatalogInstallStatus>(),
            declaration::<crate::remote_work::rc_astro::LicenseProduct>(),
            declaration::<crate::remote_work::rc_astro::LicenseAttention>(),
            declaration::<crate::remote_work::rc_astro::LicenseReport>(),
            declaration::<crate::remote_work::rc_astro::LicenseCheck>(),
            declaration::<crate::server::workers::license::CheckStatus>(),
            declaration::<crate::server::comets::CometMatch>(),
        ]],
    ),
    (
        "auth.ts",
        &[&[
            declaration::<crate::auth_registry::AccessRole>(),
            declaration::<crate::auth_registry::TokenScope>(),
            declaration::<crate::server::auth::AuthStatus>(),
            declaration::<crate::server::user_preferences::PreferencesResponse>(),
            declaration::<crate::server::auth::AuthUserSummary>(),
            declaration::<crate::server::user_admin::CreateUserRequest>(),
            declaration::<crate::server::user_admin::UpdateUserRequest>(),
            declaration::<crate::server::auth::AuthTokenSummary>(),
            declaration::<crate::server::studio_connect::WaitingConnect>(),
            declaration::<crate::server::user_admin::CreateTokenRequest>(),
            declaration::<crate::server::auth::MintedToken>(),
        ]],
    ),
    (
        "mosaic.ts",
        &[&[
            declaration::<crate::server::sky_coverage::SkyTanWcs>(),
            declaration::<crate::server::sky_coverage::SkyPreview>(),
            declaration::<crate::server::mosaic_scope::MosaicSource>(),
            declaration::<crate::server::mosaic_scope::MosaicPanel>(),
            declaration::<crate::server::mosaic_scope::ProjectMosaic>(),
            declaration::<crate::server::mosaic_scope::ProjectMosaicResponse>(),
        ]],
    ),
    (
        "alerts.ts",
        &[&[
            declaration::<crate::alert_settings::DestinationKind>(),
            declaration::<crate::alert_settings::StacksMessages>(),
            declaration::<crate::alert_settings::Destination>(),
            declaration::<crate::alert_settings::FramesTurningBad>(),
            declaration::<crate::alert_settings::GoalReached>(),
            declaration::<crate::alert_settings::StacksRefreshed>(),
            declaration::<crate::alert_settings::TonightsPlan>(),
            declaration::<crate::alert_settings::AlertSettings>(),
            declaration::<crate::server::alerts::routes::AlertSettingsResponse>(),
            declaration::<crate::server::alerts::deliver::Delivery>(),
        ]],
    ),
    (
        "backups.ts",
        &[&[
            declaration::<crate::backup::BackupScope>(),
            declaration::<crate::backup::Trigger>(),
            declaration::<crate::backup::SecretsMode>(),
            declaration::<crate::backup::schedule::Frequency>(),
            declaration::<crate::backup::schedule::Retention>(),
            declaration::<crate::backup::schedule::BackupSettings>(),
            declaration::<crate::backup::secrets::SecretsSummary>(),
            declaration::<crate::backup::Listing>(),
            declaration::<crate::server::backup_job::Location>(),
            declaration::<crate::server::backup_job::JobStatus>(),
            declaration::<crate::server::backup_job::Outcome>(),
            declaration::<crate::server::backup_job::LastRun>(),
            declaration::<crate::server::backup_job::ListedBackup>(),
            declaration::<crate::server::backup_job::BackupsOverview>(),
            declaration::<crate::server::backup_job::BackupJobView>(),
            declaration::<crate::server::backup_job::RunBackupRequest>(),
            declaration::<crate::server::backup_job::DestinationCheck>(),
        ]],
    ),
    (
        "weather.ts",
        &[&[
            declaration::<psf_guard_director_meta::site_forecast::ForecastProvider>(),
            declaration::<psf_guard_director_meta::site_forecast::ForecastHour>(),
            declaration::<psf_guard_director_meta::weather::WeatherValues>(),
            declaration::<psf_guard_director_meta::weather::WeatherSample>(),
            declaration::<psf_guard_director_meta::weather::WeatherObservation>(),
            declaration::<psf_guard_director_meta::weather::CloudState>(),
            declaration::<psf_guard_director_meta::weather::CloudAssessment>(),
            declaration::<psf_guard_director_meta::weather::WeatherForecast>(),
            declaration::<psf_guard_director_meta::weather::RigWeather>(),
        ]],
    ),
];

const HEADER: &str = "\
// Generated from the server's Rust types by src/server/api_types.rs.
// Do not edit: change the Rust type, then run
//   PSF_GUARD_WRITE_API_TYPES=1 cargo test -p psf-guard --lib api_types
";

fn generated_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("static/src/generated/api")
}

fn config() -> Config {
    // The browser reads JSON numbers, so 64-bit integers are numbers there.
    Config::new().with_large_int("number")
}

/// The name each declaration exports, from its `export type Name`.
fn exported_name(declaration: &str) -> Option<&str> {
    let rest = declaration.split("export type ").nth(1)?;
    let end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(rest.len());
    Some(&rest[..end])
}

/// Whether `name` appears in `text` as a whole identifier.
fn mentions(text: &str, name: &str) -> bool {
    let is_ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
    text.match_indices(name).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + name.len()..].chars().next();
        !before.is_some_and(is_ident) && !after.is_some_and(is_ident)
    })
}

/// The text with its `/** ... */` comments removed, so a type named only
/// in a comment is not imported.
fn without_comments(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        match rest[start..].find("*/") {
            Some(end) => rest = &rest[start + end + 2..],
            None => {
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// Every generated file's name and text.
fn generated_files() -> Vec<(&'static str, String)> {
    let config = config();
    let bodies: Vec<(&str, Vec<String>)> = FILES
        .iter()
        .map(|(name, declarations)| {
            let texts = declarations
                .iter()
                .flat_map(|list| list.iter())
                .map(|declaration| (declaration.text)(&config))
                .collect();
            (*name, texts)
        })
        .collect();
    let declared: Vec<(&str, Vec<String>)> = bodies
        .iter()
        .map(|(name, texts)| {
            let names = texts
                .iter()
                .filter_map(|text| exported_name(text).map(str::to_owned))
                .collect();
            (*name, names)
        })
        .collect();
    bodies
        .iter()
        .map(|(name, texts)| {
            let body = without_comments(&texts.join("\n\n"));
            let mut text = String::from(HEADER);
            for (other, names) in &declared {
                if other == name {
                    continue;
                }
                let used: Vec<&str> = names
                    .iter()
                    .map(String::as_str)
                    .filter(|declared| mentions(&body, declared))
                    .collect();
                if used.is_empty() {
                    continue;
                }
                let module = other.trim_end_matches(".ts");
                text.push_str(&format!(
                    "\nimport type {{ {} }} from './{module}';\n",
                    used.join(", ")
                ));
            }
            for declaration in texts {
                text.push('\n');
                text.push_str(declaration);
                text.push('\n');
            }
            (*name, text)
        })
        .collect()
}

/// A declaration with each field of its object type on a line of its own,
/// indented, so adding a field changes one line of the generated file.
/// `ts-rs` writes undocumented fields on one line and indents nothing.
fn one_field_per_line(declaration: &str) -> String {
    let Some(open) = declaration.find("{ ") else {
        return declaration.to_owned();
    };
    let Some(close) = declaration.rfind('}') else {
        return declaration.to_owned();
    };
    let object_close = matching_brace(declaration, open);
    // A struct with a flattened tagged enum is the struct's fields joined to
    // a union of the variants: `{ … } & ({ … } | { … })`. The fields get a
    // line each, then the variants do.
    if let Some(object_close) = object_close
        && let Some(union) = declaration[object_close + 1..]
            .trim_start()
            .strip_prefix("& (")
        && let Some(union) = union.trim_end().trim_end_matches(';').strip_suffix(')')
    {
        let fields = one_field_per_line(&format!("{};", &declaration[..=object_close]));
        let variants = one_variant_per_line(&format!("type U = {union};"));
        let variants = variants
            .strip_prefix("type U =")
            .unwrap_or(&variants)
            .trim_end_matches(';');
        return format!("{} & ({variants}\n);", fields.trim_end_matches(';'));
    }
    // A union of objects, such as a tagged enum, gets a line for each
    // variant instead.
    if object_close != Some(close) {
        return one_variant_per_line(declaration);
    }
    let body = &declaration[open + 1..close];
    let mut fields = Vec::new();
    let mut field = String::new();
    let mut depth = 0usize;
    let mut in_comment = false;
    let mut chars = body.chars().peekable();
    while let Some(c) = chars.next() {
        if in_comment {
            field.push(c);
            if field.ends_with("*/") {
                in_comment = false;
            }
            continue;
        }
        match c {
            '/' if chars.peek() == Some(&'*') => {
                in_comment = true;
                field.push(c);
            }
            '{' | '[' | '(' | '<' => {
                depth += 1;
                field.push(c);
            }
            '}' | ']' | ')' | '>' => {
                depth = depth.saturating_sub(1);
                field.push(c);
            }
            ',' if depth == 0 => {
                fields.push(std::mem::take(&mut field));
            }
            _ => field.push(c),
        }
    }
    // An enum's newtype variant, such as `{ "bp_rp": number }`, ends without
    // a comma.
    if !field.trim().is_empty() {
        fields.push(field);
    }
    let mut text = String::from(&declaration[..open]);
    text.push_str("{\n");
    for field in fields {
        for line in field.trim().lines() {
            // A doc comment's lines keep the one space `ts-rs` gives them.
            let line = line.trim_end();
            if line.starts_with(" *") {
                text.push_str("  ");
                text.push_str(line);
            } else {
                text.push_str("  ");
                text.push_str(line.trim_start());
            }
            if !line.starts_with("/**") && !line.starts_with(" *") {
                text.push(';');
            }
            text.push('\n');
        }
    }
    text.push('}');
    text.push_str(declaration[close + 1..].trim_end());
    text
}

/// A union with each variant on a line of its own:
/// `type A =\n  | { … }\n  | { … };`.
fn one_variant_per_line(declaration: &str) -> String {
    let Some(equals) = declaration.find(" = ") else {
        return declaration.to_owned();
    };
    let body = declaration[equals + 3..].trim_end().trim_end_matches(';');
    let mut variants = Vec::new();
    let mut variant = String::new();
    let mut depth = 0usize;
    for c in body.chars() {
        match c {
            '{' | '[' | '(' | '<' => depth += 1,
            '}' | ']' | ')' | '>' => depth = depth.saturating_sub(1),
            '|' if depth == 0 => {
                variants.push(std::mem::take(&mut variant).trim().to_owned());
                continue;
            }
            _ => {}
        }
        variant.push(c);
    }
    variants.push(variant.trim().to_owned());
    if variants.len() < 2 {
        return declaration.to_owned();
    }
    let mut text = format!("{} =", &declaration[..equals]);
    for variant in variants {
        text.push_str("\n  | ");
        // A flattened field's doc comment puts a line break in a variant.
        let lines: Vec<&str> = variant
            .lines()
            .map(|line| {
                let line = line.trim_end();
                // A doc comment's lines keep the one space `ts-rs` gives them.
                if line.starts_with(" *") {
                    line
                } else {
                    line.trim_start()
                }
            })
            .collect();
        text.push_str(&lines.join("\n    "));
    }
    text.push(';');
    text
}

/// The index of the `}` that closes the `{` at `open`.
fn matching_brace(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (at, c) in text[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(open + at);
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_generated_api_types_match_the_rust_types() {
        let write = std::env::var_os("PSF_GUARD_WRITE_API_TYPES").is_some();
        let dir = generated_dir();
        let mut stale = Vec::new();
        for (name, expected) in generated_files() {
            let path = dir.join(name);
            // Git may check the file out with CRLF line ends on Windows.
            let on_disk = std::fs::read_to_string(&path)
                .unwrap_or_default()
                .replace("\r\n", "\n");
            if on_disk == expected {
                continue;
            }
            if write {
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::write(&path, expected).unwrap();
            } else {
                stale.push(name);
            }
        }
        assert!(
            stale.is_empty(),
            "These files under static/src/generated/api/ differ from the Rust types: {}. \
             Run `PSF_GUARD_WRITE_API_TYPES=1 cargo test -p psf-guard --lib api_types` \
             and commit the result.",
            stale.join(", ")
        );
    }

    #[test]
    fn no_two_types_share_a_typescript_name() {
        let config = config();
        let mut names = TypeNames {
            config: &config,
            visited: HashSet::new(),
            declarations: BTreeMap::new(),
            rust_names: BTreeMap::new(),
        };
        for (_, declarations) in FILES {
            for declaration in declarations.iter().flat_map(|list| list.iter()) {
                (declaration.visit)(&mut names);
            }
        }
        let shared: Vec<&String> = names
            .declarations
            .iter()
            .filter(|(_, declarations)| declarations.len() > 1)
            .map(|(name, _)| name)
            .collect();
        assert!(
            shared.is_empty(),
            "Several Rust types generate these TypeScript names: {shared:?}. \
             Give all but one a `#[ts(rename = \"...\")]`."
        );
    }

    #[test]
    fn every_type_a_declared_type_uses_is_declared() {
        let config = config();
        let mut names = TypeNames {
            config: &config,
            visited: HashSet::new(),
            declarations: BTreeMap::new(),
            rust_names: BTreeMap::new(),
        };
        let mut declared = HashSet::new();
        for (_, declarations) in FILES {
            for declaration in declarations.iter().flat_map(|list| list.iter()) {
                (declaration.visit)(&mut names);
                if let Some(name) = exported_name(&(declaration.text)(&config)) {
                    declared.insert(name.to_owned());
                }
            }
        }
        let missing: Vec<String> = names
            .declarations
            .keys()
            .filter(|name| !declared.contains(*name))
            .map(|name| format!("{name} ({})", names.rust_names[name]))
            .collect();
        assert!(
            missing.is_empty(),
            "These TypeScript types are used but declared in no generated file: {missing:?}. \
             Add them to a file's list."
        );
    }

    #[test]
    fn a_declaration_gets_one_field_per_line() {
        assert_eq!(
            one_field_per_line(
                "type A = { a: number, \n/**\n * The b.\n */\nb?: Array<[number, number]>, c: { x: number, y: number, } | null, };"
            ),
            "type A = {\n  a: number;\n  /**\n   * The b.\n   */\n  b?: Array<[number, number]>;\n  c: { x: number, y: number, } | null;\n};"
        );
        assert_eq!(
            one_field_per_line("type B = \"one\" | \"two\";"),
            "type B = \"one\" | \"two\";"
        );
        assert_eq!(
            one_field_per_line("type C = { \"kind\": \"a\", x: number, } | { \"kind\": \"b\" };"),
            "type C =\n  | { \"kind\": \"a\", x: number, }\n  | { \"kind\": \"b\" };"
        );
        assert_eq!(
            one_field_per_line("type D = \"solar\" | { \"bp_rp\": number };"),
            "type D = \"solar\" | {\n  \"bp_rp\": number;\n};"
        );
        assert_eq!(
            one_field_per_line(
                "type E = { key: string, } & ({ \"by\": \"a\" } | { \"by\": \"b\", n: number, });"
            ),
            "type E = {\n  key: string;\n} & (\n  | { \"by\": \"a\" }\n  | { \"by\": \"b\", n: number, }\n);"
        );
    }
}
