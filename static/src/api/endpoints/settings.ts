// Server settings and processing setups.

import type { AlertDelivery, AlertDestination, AlertSettings, AlertSettingsResponse } from '../types';
import type {CalibrationSettings, FilterSets, RigOverscan, RuleValue, StackAutomationSettings, ExternalMasterPolicy, DarkChoice, ApiResponse, ExportLayout, ExportSettings, WbppOptions, PixInsightSettings, AstroBinSettings, StackMethod, StackScoringSettings, StackMethodSettings, ScoringDefaultsSettings, RigStarDetection, StarDetectionSettings, ImportProfileResult, HocusFocusVersion, StackGpu, StackGpuSettings, StackTelescopeSettings, TelescopeStacking, WorkerSettings, StorageSettings, StorageFoldersUpdate, StorageLimitsUpdate, SeizaNoiseModel, SkyMapsView, ProcessingSetup, ProcessingSetupKind, ProcessingSetupsDocument, ProcessingSetupsFile, ProcessingSetupsImportResult} from '../types';
import { getApi } from '../http';

export const settingsApi = {
  // ── Global ────────────────────────────────────────────────────────────────

  getCalibrationSettings: async (): Promise<CalibrationSettings> => {
    const apiInstance = await getApi();
    const { data } =
      await apiInstance.get<ApiResponse<CalibrationSettings>>('/settings/calibration');
    if (!data.data) throw new Error(data.error || 'Failed to get calibration settings');
    return data.data;
  },

  updateCalibrationSettings: async (update: {
    rotation_tolerance_deg?: number | null;
    external_masters?: ExternalMasterPolicy;
    flat_star_masking?: boolean;
    dark_reach_days?: number | null;
    complete_dark_frames?: number | null;
    dark_choice?: DarkChoice;
    flat_max_age_days?: number | null;
    exclude_uncalibrated?: boolean;
    /** Any tunable check by key; a key left out keeps its value, `null` restores the default. */
    rules?: Record<string, RuleValue | null>;
  }): Promise<CalibrationSettings> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<CalibrationSettings>>(
      '/settings/calibration',
      update
    );
    if (!data.data) throw new Error(data.error || 'Failed to update calibration settings');
    return data.data;
  },

  /** Replace every value a rig sets for itself; an empty `rules` inherits them all. */
  updateRigCalibrationSettings: async (
    rigUuid: string,
    update: { name?: string; rules: Record<string, RuleValue> }
  ): Promise<CalibrationSettings> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<CalibrationSettings>>(
      `/settings/calibration/rigs/${encodeURIComponent(rigUuid)}`,
      update
    );
    if (!data.data) throw new Error(data.error || "Failed to save the rig's calibration settings");
    return data.data;
  },

  /** Trim the rig's frames to an optical area and subtract its overscan level. */
  updateRigOverscan: async (
    rigUuid: string,
    update: RigOverscan & { name?: string }
  ): Promise<CalibrationSettings> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<CalibrationSettings>>(
      `/settings/calibration/rigs/${encodeURIComponent(rigUuid)}/overscan`,
      update
    );
    if (!data.data) throw new Error(data.error || "Failed to save the rig's overscan");
    return data.data;
  },

  /** Set the filters the rig's images are taken through; neither set removes them. */
  updateRigFilters: async (
    rigUuid: string,
    update: FilterSets & { name?: string }
  ): Promise<CalibrationSettings> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<CalibrationSettings>>(
      `/settings/calibration/rigs/${encodeURIComponent(rigUuid)}/filters`,
      update
    );
    if (!data.data) throw new Error(data.error || "Failed to save the rig's filters");
    return data.data;
  },

  /** Calibrate and draw the rig's frames whole again. */
  deleteRigOverscan: async (rigUuid: string): Promise<CalibrationSettings> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.delete<ApiResponse<CalibrationSettings>>(
      `/settings/calibration/rigs/${encodeURIComponent(rigUuid)}/overscan`
    );
    if (!data.data) throw new Error(data.error || "Failed to remove the rig's overscan");
    return data.data;
  },

  /** The rig inherits every value again. */
  deleteRigCalibrationSettings: async (rigUuid: string): Promise<CalibrationSettings> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.delete<ApiResponse<CalibrationSettings>>(
      `/settings/calibration/rigs/${encodeURIComponent(rigUuid)}`
    );
    if (!data.data) throw new Error(data.error || "Failed to reset the rig's calibration settings");
    return data.data;
  },

  getStackAutomationSettings: async (): Promise<StackAutomationSettings> => {
    const apiInstance = await getApi();
    const { data } =
      await apiInstance.get<ApiResponse<StackAutomationSettings>>('/settings/stacking');
    if (!data.data) throw new Error(data.error || 'Failed to get stack settings');
    return data.data;
  },

  getWorkerSettings: async (): Promise<WorkerSettings> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<WorkerSettings>>('/settings/workers');
    if (!data.data) throw new Error(data.error || 'Failed to load the processor shares');
    return data.data;
  },

  /** `null` goes back to the server config file's share. */
  updateWorkerSettings: async (update: {
    interactive_ratio: number | null;
    background_ratio: number | null;
    memory_budget_fraction?: number | null;
  }): Promise<WorkerSettings> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<WorkerSettings>>('/settings/workers', update);
    if (!data.data) throw new Error(data.error || 'Failed to save the processor shares');
    return data.data;
  },

  getStorageSettings: async (): Promise<StorageSettings> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<StorageSettings>>('/settings/storage');
    if (!data.data) throw new Error(data.error || 'Failed to load the disk limit');
    return data.data;
  },

  /** Saves the limits and checks the volumes at once. */
  updateStorageSettings: async (limits: StorageLimitsUpdate): Promise<StorageSettings> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<StorageSettings>>('/settings/storage', limits);
    if (!data.data) throw new Error(data.error || 'Failed to save the disk limit');
    return data.data;
  },

  /** Saves where the folders go from the next start on. */
  updateStorageFolders: async (folders: StorageFoldersUpdate): Promise<StorageSettings> => {
    const apiInstance = await getApi();
    // The response interceptor turns a refusal into its own message.
    const { data } = await apiInstance.put<ApiResponse<StorageSettings>>(
      '/settings/storage/folders',
      folders,
    );
    if (!data.data) throw new Error(data.error || 'Failed to save the folders');
    return data.data;
  },

  getScoringDefaults: async (): Promise<ScoringDefaultsSettings> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<ScoringDefaultsSettings>>('/settings/scoring');
    if (!data.data) throw new Error(data.error || 'Failed to load the scoring defaults');
    return data.data;
  },

  getStarDetectionSettings: async (): Promise<StarDetectionSettings> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<StarDetectionSettings>>('/settings/star-detection');
    if (!data.data) throw new Error(data.error || 'Failed to load the star detection settings');
    return data.data;
  },

  /** Replace the row every rig without its own uses. */
  updateStarDetectionDefault: async (row: RigStarDetection): Promise<StarDetectionSettings> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<StarDetectionSettings>>(
      '/settings/star-detection',
      { default: row },
    );
    if (!data.data) throw new Error(data.error || 'Failed to save the star detection settings');
    return data.data;
  },

  /** Give a rig its own row, replacing any it had. */
  updateRigStarDetection: async (
    rigUuid: string,
    update: { name?: string; settings: RigStarDetection },
  ): Promise<StarDetectionSettings> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<StarDetectionSettings>>(
      `/settings/star-detection/rigs/${encodeURIComponent(rigUuid)}`,
      update,
    );
    if (!data.data) throw new Error(data.error || "Failed to save the rig's star detection");
    return data.data;
  },

  /** The rig uses the default row again. */
  deleteRigStarDetection: async (rigUuid: string): Promise<StarDetectionSettings> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.delete<ApiResponse<StarDetectionSettings>>(
      `/settings/star-detection/rigs/${encodeURIComponent(rigUuid)}`,
    );
    if (!data.data) throw new Error(data.error || "Failed to reset the rig's star detection");
    return data.data;
  },

  /** Read a N.I.N.A. `.profile` file; unless `preview`, store its settings
   *  as a record from `effectiveFrom` (every frame when absent). */
  importStarDetectionProfile: async (
    file: Blob,
    options: { effectiveFrom?: string; hocusFocusVersion: HocusFocusVersion; preview: boolean },
  ): Promise<ImportProfileResult> => {
    const apiInstance = await getApi();
    const params: Record<string, string> = {
      hocus_focus_version: options.hocusFocusVersion,
      preview: String(options.preview),
    };
    if (options.effectiveFrom) params.effective_from = options.effectiveFrom;
    const { data } = await apiInstance.post<ApiResponse<ImportProfileResult>>(
      '/settings/star-detection/profiles/import',
      file,
      { params, headers: { 'Content-Type': 'application/xml' } },
    );
    if (!data.data) throw new Error(data.error || 'Failed to read the profile');
    return data.data;
  },

  /** Settings for a N.I.N.A. profile that beat its records. */
  updateProfileStarDetection: async (
    profileId: string,
    update: { name?: string; settings: RigStarDetection },
  ): Promise<StarDetectionSettings> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<StarDetectionSettings>>(
      `/settings/star-detection/profiles/${encodeURIComponent(profileId)}/manual`,
      update,
    );
    if (!data.data) throw new Error(data.error || "Failed to save the profile's star detection");
    return data.data;
  },

  /** The profile's records apply again. */
  deleteProfileStarDetection: async (profileId: string): Promise<StarDetectionSettings> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.delete<ApiResponse<StarDetectionSettings>>(
      `/settings/star-detection/profiles/${encodeURIComponent(profileId)}/manual`,
    );
    if (!data.data) throw new Error(data.error || "Failed to reset the profile's star detection");
    return data.data;
  },

  deleteProfileRecord: async (profileId: string, recordId: string): Promise<StarDetectionSettings> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.delete<ApiResponse<StarDetectionSettings>>(
      `/settings/star-detection/profiles/${encodeURIComponent(profileId)}/records/${encodeURIComponent(recordId)}`,
    );
    if (!data.data) throw new Error(data.error || 'Failed to delete the record');
    return data.data;
  },

  /** With `onlyIfUnstored`, the server saves only when it holds no copy yet,
   *  and otherwise answers with the copy it holds. */
  updateScoringDefaults: async (
    scoring: StackScoringSettings,
    { onlyIfUnstored = false }: { onlyIfUnstored?: boolean } = {},
  ): Promise<ScoringDefaultsSettings> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<ScoringDefaultsSettings>>(
      '/settings/scoring',
      scoring,
      onlyIfUnstored ? { params: { only_if_unstored: true } } : undefined,
    );
    if (!data.data) throw new Error(data.error || 'Failed to save the scoring defaults');
    return data.data;
  },

  getStackMethod: async (): Promise<StackMethodSettings> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<StackMethodSettings>>(
      '/settings/stacking/method'
    );
    if (!data.data) throw new Error(data.error || 'Failed to load the stacking method');
    return data.data;
  },

  updateStackMethod: async (method: StackMethod): Promise<StackMethodSettings> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<StackMethodSettings>>(
      '/settings/stacking/method',
      method
    );
    if (!data.data) throw new Error(data.error || 'Failed to save the stacking method');
    return data.data;
  },

  getStackGpu: async (): Promise<StackGpuSettings> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<StackGpuSettings>>('/settings/stacking/gpu');
    if (!data.data) throw new Error(data.error || 'Failed to load the GPU settings');
    return data.data;
  },

  updateStackGpu: async (gpu: StackGpu): Promise<StackGpuSettings> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<StackGpuSettings>>('/settings/stacking/gpu', gpu);
    if (!data.data) throw new Error(data.error || 'Failed to save the GPU settings');
    return data.data;
  },

  getStackTelescopes: async (): Promise<StackTelescopeSettings> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<StackTelescopeSettings>>('/settings/stacking/telescopes');
    if (!data.data) throw new Error(data.error || 'Failed to load the settings for several telescopes');
    return data.data;
  },

  updateStackTelescopes: async (stacking: TelescopeStacking): Promise<StackTelescopeSettings> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<StackTelescopeSettings>>('/settings/stacking/telescopes', stacking);
    if (!data.data) throw new Error(data.error || 'Failed to save the settings for several telescopes');
    return data.data;
  },

  updateStackAutomationSettings: async (update: {
    automatic_previews: boolean;
    arrival_delay_minutes: number;
    grade_delay_minutes: number;
    build_new_channels: boolean;
    new_channel_window_days: number;
    reapply_processing?: boolean;
  }): Promise<StackAutomationSettings> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<StackAutomationSettings>>(
      '/settings/stacking',
      update
    );
    if (!data.data) throw new Error(data.error || 'Failed to update stack settings');
    return data.data;
  },

  getExportSettings: async (): Promise<ExportSettings> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<ExportSettings>>('/settings/export');
    if (!data.data) throw new Error(data.error || 'Failed to get export settings');
    return data.data;
  },

  updateExportSettings: async (update: {
    default_layout: ExportLayout;
    /** Absent keeps the stored WBPP settings. */
    wbpp?: WbppOptions;
  }): Promise<ExportSettings> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<ExportSettings>>('/settings/export', update);
    if (!data.data) throw new Error(data.error || 'Failed to update export settings');
    return data.data;
  },

  /** Settings › Alerts. Only an editor may read them. */
  getAlertSettings: async (): Promise<AlertSettingsResponse> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<AlertSettingsResponse>>('/settings/alerts');
    if (!data.data) throw new Error(data.error || 'Failed to get alerts settings');
    return data.data;
  },

  updateAlertSettings: async (settings: AlertSettings): Promise<AlertSettingsResponse> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<AlertSettingsResponse>>(
      '/settings/alerts',
      settings
    );
    if (!data.data) throw new Error(data.error || 'Failed to save alerts settings');
    return data.data;
  },

  /** Send a test message to one destination, saved or not. */
  sendTestAlert: async (
    destination: AlertDestination,
    serverAddress: string | null
  ): Promise<AlertDelivery> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<AlertDelivery>>('/settings/alerts/test', {
      destination,
      server_address: serverAddress,
    });
    if (!data.data) throw new Error(data.error || 'Failed to send the test message');
    return data.data;
  },

  /** Pair a saved Chatstronomy destination with a one-time code from its Hub. */
  pairAlertDestination: async (
    destinationId: string,
    code: string
  ): Promise<AlertSettingsResponse> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<AlertSettingsResponse>>(
      '/settings/alerts/pair',
      { destination_id: destinationId, code }
    );
    if (!data.data) throw new Error(data.error || 'Failed to pair the destination');
    return data.data;
  },

  getPixInsightSettings: async (): Promise<PixInsightSettings> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<PixInsightSettings>>('/settings/pixinsight');
    if (!data.data) throw new Error(data.error || 'Failed to get PixInsight settings');
    return data.data;
  },

  /**
   * Names the PixInsight executable and the runs folder; null means the
   * standard places, and the export directory or cache, respectively.
   */
  updatePixInsightSettings: async (update: {
    binary: string | null;
    runs_dir: string | null;
    storage?: import('../types').WbppStoragePolicy;
  }): Promise<PixInsightSettings> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<PixInsightSettings>>(
      '/settings/pixinsight',
      update
    );
    if (!data.data) throw new Error(data.error || 'Failed to update PixInsight settings');
    return data.data;
  },

  getProcessingPolicies: async (): Promise<import('../processingPolicies').ProcessingPolicies> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<import('../processingPolicies').ProcessingPolicies>>('/settings/processing');
    if (!data.success || !data.data) throw new Error(data.error || 'Could not load processing settings.');
    return data.data;
  },
  updateProcessingPolicies: async (update: { database_id?: string; values: Partial<import('../processingPolicies').PolicyOverrides> }): Promise<import('../processingPolicies').ProcessingPolicies> => {
    const api = await getApi();
    const { data } = await api.put<ApiResponse<import('../processingPolicies').ProcessingPolicies>>('/settings/processing', update);
    if (!data.success || !data.data) throw new Error(data.error || 'Could not save processing settings.');
    return data.data;
  },

  getAstroBinSettings: async (): Promise<AstroBinSettings> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<AstroBinSettings>>('/settings/astrobin');
    if (!data.data) throw new Error(data.error || 'Failed to get AstroBin settings');
    return data.data;
  },

  /** Replaces the whole filter map; an entry left out is forgotten. */
  updateAstroBinSettings: async (
    filterIds: Record<string, number>
  ): Promise<AstroBinSettings> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<AstroBinSettings>>('/settings/astrobin', {
      filter_ids: filterIds,
    });
    if (!data.data) throw new Error(data.error || 'Failed to update AstroBin settings');
    return data.data;
  },

  /** Set, or with an empty path clear, the folder offline sky maps are kept in. */
  updateSkyMapsSettings: async (folder: string): Promise<SkyMapsView> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<SkyMapsView>>(
      '/settings/sky-maps',
      { folder: folder.trim() || null }
    );
    if (!data.data) throw new Error(data.error || 'Failed to save the folder');
    return data.data;
  },

  /** Set, or with an empty path clear, the ONNX Runtime the server uses.
   *  `bothEngines` sets whether a model runs on the GPU and the Neural
   *  Engine at once; left out, the server keeps its saved choice. */
  updateNoiseModelSettings: async (
    onnxruntime: string,
    bothEngines?: boolean,
  ): Promise<SeizaNoiseModel> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<SeizaNoiseModel>>(
      '/settings/noise-model',
      {
        onnxruntime: onnxruntime.trim() || null,
        ...(bothEngines === undefined ? {} : { both_engines: bothEngines }),
      }
    );
    if (!data.data) throw new Error(data.error || 'Failed to save the Seiza model settings');
    return data.data;
  },

  /** Global across every database, so no dbId parameter. */
  getProcessingSetups: async (): Promise<ProcessingSetupsDocument> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<ProcessingSetupsDocument>>(
      '/processing-setups'
    );
    if (!data.data) throw new Error(data.error || 'Failed to load the processing setups');
    return data.data;
  },

  saveProcessingSetup: async (
    name: string,
    kind: ProcessingSetupKind,
    settings: unknown
  ): Promise<ProcessingSetup> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<ProcessingSetup>>(
      '/processing-setups',
      { name, kind, settings }
    );
    if (!data.data) throw new Error(data.error || 'Failed to save the processing setup');
    return data.data;
  },

  deleteProcessingSetup: async (name: string): Promise<ProcessingSetupsDocument> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.delete<ApiResponse<ProcessingSetupsDocument>>(
      `/processing-setups/${encodeURIComponent(name)}`
    );
    if (!data.data) throw new Error(data.error || 'Failed to delete the processing setup');
    return data.data;
  },

  /** Make a setup the default of its kind: a Color setup for new color
   *  previews, a View setup for new stacks. */
  markDefaultSetup: async (name: string): Promise<ProcessingSetupsDocument> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<ProcessingSetupsDocument>>(
      `/processing-setups/${encodeURIComponent(name)}/default`
    );
    if (!data.data) throw new Error(data.error || 'Failed to mark the default setup');
    return data.data;
  },

  /** Stop applying a View setup to new stacks. */
  clearDefaultSetup: async (name: string): Promise<ProcessingSetupsDocument> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.delete<ApiResponse<ProcessingSetupsDocument>>(
      `/processing-setups/${encodeURIComponent(name)}/default`
    );
    if (!data.data) throw new Error(data.error || 'Failed to clear the default setup');
    return data.data;
  },

  importProcessingSetups: async (
    document: ProcessingSetupsFile
  ): Promise<ProcessingSetupsImportResult> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<ProcessingSetupsImportResult>>(
      '/processing-setups/import',
      document
    );
    if (!data.data) throw new Error(data.error || 'Failed to import processing setups');
    return data.data;
  },
};
