// Calibration frames, masters, flat groups and calibration health.

import type {
  FlatHistoryState,
  SchedulerFlatHistoryPage,
  ApiResponse,
  BatchGradeResponse,
  CalibrationQualityStatus,
  FlatGroupsView,
  FlatLightChoiceOptions,
  FlatGroupUseView,
  FlatSessionPlace,
  FlatMeasureStatus,
  FrameSitesStatus,
  CalibrationLibrarySummary,
  CalibrationMutationOutcome,
  CalibrationDuplicateStatus,
  CalibrationFrameDetail,
  CalibrationFramePage,
  CalibrationProjectScope,
  CalibrationFrameSize,
  CalibrationFrameStretch,
  CalibrationFrameView,
  CalibrationListFilters,
  CalibrationSessionPage,
  LibraryCalibrationMasters,
} from '../types';
import { dbPath, getApi, withServerUrl } from '../http';

export const calibrationsApi = {
  /** Calibration coverage for one project's lights. */
  getCalibrationHealth: async (dbId: string): Promise<import('../types').CalibrationHealthList> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<import('../types').CalibrationHealthList>>(
      dbPath(dbId, '/calibration-health')
    );
    if (!data.data) throw new Error(data.error || 'Failed to read calibration health');
    return data.data;
  },

  /** The lights each calibration health result found something in, for
   *  one project or, without one, the whole database. */
  getCalibrationLightMarks: async (
    dbId: string,
    projectId: number | null
  ): Promise<import('../types').CalibrationLightMarks> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<import('../types').CalibrationLightMarks>>(
      dbPath(dbId, '/calibration-health/lights'),
      { params: projectId == null ? undefined : { project_id: projectId } }
    );
    if (!data.data) throw new Error(data.error || 'Failed to read calibration marks');
    return data.data;
  },

  getProjectCalibrationHealth: async (
    dbId: string,
    projectId: number
  ): Promise<import('../types').ProjectCalibrationHealthResponse> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<
      ApiResponse<import('../types').ProjectCalibrationHealthResponse>
    >(dbPath(dbId, `/projects/${projectId}/calibration-health`));
    if (!data.data) throw new Error(data.error || 'Failed to read calibration health');
    return data.data;
  },

  /** Rejected lights are left out unless `includeRejected` is set. */
  getProjectCalibrationReport: async (
    dbId: string,
    projectId: number,
    includeRejected = false,
    /** The view's night split over the server's setting (useNightSplit). */
    nights?: 'rig' | 'catalog' | null,
  ): Promise<import('../types').ProjectCalibrationReport> => {
    const apiInstance = await getApi();
    const params: Record<string, string | boolean> = {};
    if (includeRejected) params.include_rejected = true;
    if (nights) params.nights = nights;
    const { data } = await apiInstance.get<
      ApiResponse<import('../types').ProjectCalibrationReport>
    >(dbPath(dbId, `/projects/${projectId}/calibration-report`), {
      params: Object.keys(params).length > 0 ? params : undefined,
    });
    if (!data.data) throw new Error(data.error || 'Failed to build the calibration report');
    return data.data;
  },

  /** Every light of the project a stack leaves out because the library
   *  cannot calibrate it, with a digest naming the list. */
  getProjectCalibrationGaps: async (
    dbId: string,
    projectId: number,
    nights?: 'rig' | 'catalog' | null,
  ): Promise<import('../types').ProjectCalibrationGaps> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<import('../types').ProjectCalibrationGaps>>(
      dbPath(dbId, `/projects/${projectId}/calibration-report/rejects`),
      { params: nights ? { nights } : undefined },
    );
    if (!data.data) throw new Error(data.error || 'Failed to check the lights');
    return data.data;
  },

  /** Reject the lights the check listed; 409 when the list changed since. */
  rejectUncalibratedLights: async (dbId: string, projectId: number, digest: string): Promise<BatchGradeResponse> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<BatchGradeResponse>>(
      dbPath(dbId, `/projects/${projectId}/calibration-report/rejects`),
      { digest }
    );
    if (!data.data) throw new Error(data.error || 'Failed to reject the lights');
    return data.data;
  },

  /** Calibration frames and generated masters cataloged beside one database. */
  getCalibrationLibrary: async (dbId: string): Promise<CalibrationLibrarySummary> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<CalibrationLibrarySummary>>(
      dbPath(dbId, '/calibrations')
    );
    if (!data.data) throw new Error(data.error || 'Failed to read calibration library');
    return data.data;
  },

  /** One page of calibration frames the filters keep. */
  getCalibrationFrames: async (
    dbId: string,
    filters: CalibrationListFilters
  ): Promise<CalibrationFramePage> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<CalibrationFramePage>>(
      dbPath(dbId, '/calibrations/frames'),
      { params: filters }
    );
    if (!data.data) throw new Error(data.error || 'Failed to read calibration frames');
    return data.data;
  },

  /** One page of the sessions holding frames the filters keep. */
  getCalibrationSessions: async (
    dbId: string,
    filters: CalibrationListFilters
  ): Promise<CalibrationSessionPage> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<CalibrationSessionPage>>(
      dbPath(dbId, '/calibrations/sessions'),
      { params: filters }
    );
    if (!data.data) throw new Error(data.error || 'Failed to read calibration sessions');
    return data.data;
  },

  /** What one project's lights use from the calibration library. */
  getCalibrationProjectScope: async (dbId: string, project: number): Promise<CalibrationProjectScope> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<CalibrationProjectScope>>(
      dbPath(dbId, '/calibrations/project-scope'),
      { params: { project } }
    );
    if (!data.data) throw new Error(data.error || "Failed to read the project's calibration");
    return data.data;
  },

  /** One frame: its measurement, findings and its session's numbers. */
  getCalibrationFrame: async (dbId: string, frameUuid: string): Promise<CalibrationFrameDetail> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<CalibrationFrameDetail>>(
      dbPath(dbId, `/calibrations/frames/${encodeURIComponent(frameUuid)}`)
    );
    if (!data.data) throw new Error(data.error || 'Failed to read the calibration frame');
    return data.data;
  },

  /** A picture of one raw calibration frame; 202 while it is drawn. */
  getCalibrationFramePreviewUrl: (
    dbId: string,
    frameUuid: string,
    options: { view: CalibrationFrameView; size: CalibrationFrameSize; stretch: CalibrationFrameStretch }
  ): string => {
    const params = new URLSearchParams({
      view: options.view,
      size: options.size,
      stretch: options.stretch,
    });
    return withServerUrl(
      `/api${dbPath(dbId, `/calibrations/frames/${encodeURIComponent(frameUuid)}/preview`)}?${params}`
    );
  },

  /** How each rig's flats group by measurement, with the changes between groups. */
  getFlatGroups: async (dbId: string, project?: number): Promise<FlatGroupsView> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<FlatGroupsView>>(
      dbPath(dbId, '/calibrations/flat-groups'),
      { params: project === undefined ? {} : { project } }
    );
    if (!data.data) throw new Error(data.error || 'Failed to read the flat groups');
    return data.data;
  },

  /** Split a family's groups at a session, join two neighbouring groups,
   *  or reset either. Behind the database-management gate. */
  setFlatGroupOverride: async (
    dbId: string,
    request: {
      choice: 'split' | 'join' | 'reset';
      after_response?: string;
      before_response?: string;
      anchor_frame?: string;
    }
  ): Promise<{ anchor_frame: string; choice: 'split' | 'join' | null }> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<
      ApiResponse<{ anchor_frame: string; choice: 'split' | 'join' | null }>
    >(dbPath(dbId, '/calibrations/flat-groups/overrides'), request);
    if (!data.data) throw new Error(data.error || 'Failed to change the flat groups');
    return data.data;
  },

  /** Put lights before or after a change, give them a group's flats, or
   *  reset their choices. Behind the database-management gate. */
  setFlatLightChoice: async (
    dbId: string,
    request: {
      image_ids: number[];
      whole_session?: boolean;
      choice: 'before' | 'after' | 'group' | 'reset';
      change_key?: string;
      group_response?: string;
    }
  ): Promise<{ lights: number; without_guid: number; skipped: number }> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<
      ApiResponse<{ lights: number; without_guid: number; skipped: number }>
    >(
      dbPath(dbId, '/calibrations/flat-choices'),
      request
    );
    if (!data.data) throw new Error(data.error || 'Failed to set the flat choice');
    return data.data;
  },

  /** The changes a set of lights were shot during. */
  getFlatLightChoiceOptions: async (
    dbId: string,
    imageIds: number[]
  ): Promise<FlatLightChoiceOptions> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<FlatLightChoiceOptions>>(
      dbPath(dbId, '/calibrations/flat-choices/options'),
      { image_ids: imageIds }
    );
    if (!data.data) throw new Error(data.error || 'Failed to read the flat changes');
    return data.data;
  },

  /** Where a flat session would sit among the flat groups, measured or not. */
  getFlatSessionPlace: async (dbId: string, session: string): Promise<FlatSessionPlace> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<FlatSessionPlace>>(
      dbPath(dbId, '/calibrations/flat-groups/place'),
      { params: { session } }
    );
    if (!data.data) throw new Error(data.error || 'Failed to place the flat session');
    return data.data;
  },

  /** What each flat group feeds: its flat masters and the lights that take it. */
  getFlatGroupUse: async (dbId: string, group?: string): Promise<FlatGroupUseView> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<FlatGroupUseView>>(
      dbPath(dbId, '/calibrations/flat-groups/use'),
      { params: group === undefined ? {} : { group } }
    );
    if (!data.data) throw new Error(data.error || 'Failed to read what the flat groups feed');
    return data.data;
  },

  /** The ratio picture of two flat sessions, later ÷ earlier; 202 while it is drawn. */
  getFlatRatioUrl: (
    dbId: string,
    options: { earlier: string; later: string; stretch: CalibrationFrameStretch }
  ): string => {
    const params = new URLSearchParams({
      earlier: options.earlier,
      later: options.later,
      stretch: options.stretch,
    });
    return withServerUrl(`/api${dbPath(dbId, '/calibrations/flat-groups/ratio')}?${params}`);
  },

  /** The calibration quality job's progress. */
  /** Where flat measuring stands. The header and the page share this poll. */
  getFlatMeasureStatus: async (dbId: string): Promise<FlatMeasureStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<FlatMeasureStatus>>(
      dbPath(dbId, '/calibrations/flat-measure')
    );
    if (!data.data) throw new Error(data.error || 'Failed to read flat measuring progress');
    return data.data;
  },

  /** Say a page shows this rig's flats: its pass goes first, in the viewed
   *  tier, for a while after each call. */
  watchFlatMeasure: async (dbId: string, rig: string): Promise<FlatMeasureStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<FlatMeasureStatus>>(
      dbPath(dbId, '/calibrations/flat-measure/watch'),
      { rig }
    );
    if (!data.data) throw new Error(data.error || 'Failed to note the rig in view');
    return data.data;
  },

  /** Where reading frame sites stands, for the job line. */
  getFrameSitesStatus: async (dbId: string): Promise<FrameSitesStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<FrameSitesStatus>>(
      dbPath(dbId, '/calibrations/frame-sites')
    );
    if (!data.data) throw new Error(data.error || 'Failed to read frame site progress');
    return data.data;
  },

  getCalibrationQuality: async (dbId: string): Promise<CalibrationQualityStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<CalibrationQualityStatus>>(
      dbPath(dbId, '/calibrations/quality')
    );
    if (!data.data) throw new Error(data.error || 'Failed to read calibration grading progress');
    return data.data;
  },

  /** Every master the library recorded, in the inspector's shape. */
  getLibraryCalibrationMasters: async (dbId: string, project?: number): Promise<LibraryCalibrationMasters> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<LibraryCalibrationMasters>>(
      dbPath(dbId, '/calibrations/masters'),
      { params: project === undefined ? {} : { project } }
    );
    if (!data.data) throw new Error(data.error || 'Failed to read calibration masters');
    return {
      ...data.data,
      masters: data.data.masters.map((master) => ({
        ...master,
        preview_url: master.preview_url ? withServerUrl(master.preview_url) : null,
        original_preview_url: master.original_preview_url ? withServerUrl(master.original_preview_url) : null,
        fits_url: master.fits_url ? withServerUrl(master.fits_url) : null,
      })),
    };
  },

  getSchedulerFlatHistory: async (
    dbId: string,
    params: { limit: number; offset: number; state?: FlatHistoryState; q?: string }
  ): Promise<SchedulerFlatHistoryPage> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<SchedulerFlatHistoryPage>>(
      dbPath(dbId, '/flat-history'), { params }
    );
    if (!data.data) throw new Error(data.error || 'Failed to read scheduler flat coverage');
    return data.data;
  },

  invalidateSchedulerFlatHistory: async (
    dbId: string, recordIds: string[], reason: string
  ): Promise<{ invalidated: number }> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<{ invalidated: number }>>(
      dbPath(dbId, '/flat-history/invalidate'), { record_ids: recordIds, reason }
    );
    if (!data.data) throw new Error(data.error || 'Failed to invalidate flat coverage');
    return data.data;
  },

  setCalibrationQualityOverride: async (
    dbId: string,
    frameUuids: string[],
    choice: 'use' | 'exclude' | 'clear'
  ): Promise<{ updated: number }> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<{ updated: number }>>(
      dbPath(dbId, '/calibrations/frames/quality'),
      { frame_uuids: frameUuids, choice }
    );
    if (!data.data) throw new Error(data.error || 'Failed to set the frame choice');
    return data.data;
  },

  /** Make one choice for every frame `filters` keep, on every page.
   *  `expected` is how many the person saw; when a different number
   *  match now, the server changes nothing and says so. */
  setMatchingCalibrationQualityOverride: async (
    dbId: string,
    filters: CalibrationListFilters,
    choice: 'use' | 'exclude' | 'clear',
    expected: number
  ): Promise<{ updated: number }> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<{ updated: number }>>(
      dbPath(dbId, '/calibrations/frames/quality/matching'),
      { choice, expected },
      { params: filters }
    );
    if (!data.data) throw new Error(data.error || 'Failed to set the frames\' choice');
    return data.data;
  },

  setCalibrationValidity: async (
    dbId: string,
    frameUuids: string[],
    direction: 'both' | 'forward' | 'backward'
  ): Promise<{ updated: number }> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<{ updated: number }>>(
      dbPath(dbId, '/calibrations/frames/validity'),
      { frame_uuids: frameUuids, direction }
    );
    if (!data.data) throw new Error(data.error || 'Failed to mark calibration validity');
    return data.data;
  },

  forgetCalibrationFrames: async (
    dbId: string,
    frameUuids: string[]
  ): Promise<CalibrationMutationOutcome> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.delete<ApiResponse<CalibrationMutationOutcome>>(
      dbPath(dbId, '/calibrations/frames'),
      { data: { frame_uuids: frameUuids } }
    );
    if (!data.data) throw new Error(data.error || 'Failed to forget calibration frames');
    return data.data;
  },

  forgetCalibrationFrame: async (
    dbId: string,
    frameUuid: string
  ): Promise<CalibrationMutationOutcome> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.delete<ApiResponse<CalibrationMutationOutcome>>(
      dbPath(dbId, `/calibrations/frames/${encodeURIComponent(frameUuid)}`)
    );
    if (!data.data) throw new Error(data.error || 'Failed to forget calibration frame');
    return data.data;
  },

  /** Where the duplicate check or repair stands, with the latest plan:
   *  exposures the library records more than once. Does no work. */
  getCalibrationDuplicates: async (dbId: string): Promise<CalibrationDuplicateStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<CalibrationDuplicateStatus>>(
      dbPath(dbId, '/calibrations/duplicates')
    );
    if (!data.data) throw new Error(data.error || 'Failed to read calibration duplicates');
    return data.data;
  },

  /** Start a check for duplicates (or join the one running); poll the
   *  status for its plan. `automatic` when the page starts it on its own:
   *  it runs in the background and waits for a person's work. */
  checkCalibrationDuplicates: async (dbId: string, automatic = false): Promise<CalibrationDuplicateStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<CalibrationDuplicateStatus>>(
      dbPath(dbId, `/calibrations/duplicates/check${automatic ? '?automatic=true' : ''}`)
    );
    if (!data.data) throw new Error(data.error || 'Failed to check for calibration duplicates');
    return data.data;
  },

  /** Start the previewed repair; poll the status. It applies nothing when
   *  the plan has changed, and says what changed. */
  repairCalibrationDuplicates: async (dbId: string, token: string): Promise<CalibrationDuplicateStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<CalibrationDuplicateStatus>>(
      dbPath(dbId, '/calibrations/duplicates/repair'),
      { token }
    );
    if (!data.data) throw new Error(data.error || 'Failed to repair calibration duplicates');
    return data.data;
  },

  /** Stop the check or repair running: a repair rolls back whole. */
  stopCalibrationDuplicates: async (dbId: string): Promise<CalibrationDuplicateStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<CalibrationDuplicateStatus>>(
      dbPath(dbId, '/calibrations/duplicates/stop')
    );
    if (!data.data) throw new Error(data.error || 'Failed to stop the duplicate check');
    return data.data;
  },

  clearCalibrationMasters: async (dbId: string): Promise<CalibrationMutationOutcome> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.delete<ApiResponse<CalibrationMutationOutcome>>(
      dbPath(dbId, '/calibrations/masters')
    );
    if (!data.data) throw new Error(data.error || 'Failed to clear calibration masters');
    return data.data;
  },
};
