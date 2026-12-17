// Stack previews, color previews and the stacking queue.

import axios from 'axios';
import type { OverlaySolution } from '@seiza/astro-overlay';
import type {
  StackColorInputSources,
  StackMasterSource,
  StackCalibrationMasters,
  ApiResponse,
  PenaltyScaleParams,
  AstrometryAnalysis,
  StackPreviewJob,
  StackMaps,
  CalibrationMode,
  StackFrameOrder,
  StackMethod,
  WbppStackImport,
  OscChannels,
  OscMode,
  ArtifactSearchJob,
  ReferenceRegion,
  LatestStackPreviews,
  StackActivity,
  StackColorCatalog,
  StackColorCrop,
  StackColorJob,
  StackColorKind,
  StackColorRole,
  StackColorCombination,
  StackColorProcessing,
  StackNarrowbandPalette,
  StackStretchPreview,
  StackViewProcessingRequest,
  StackStretchPendingProgress,
} from '../types';
import { RENDERED_ARTIFACT_URL_VERSION, dbPath, fitsSiblingPath, getApi, getCachedServerUrl, withServerUrl } from '../http';

/** As `fitsSiblingPath`, as a URL an `<img>` loads, with more query parameters. */
function fitsSiblingUrl(fitsUrl: string, leaf: string, params: URLSearchParams): string {
  const serverUrl = getCachedServerUrl();
  const path = fitsSiblingPath(fitsUrl, leaf);
  const extra = params.toString();
  return `${serverUrl ? `${serverUrl}/api` : '/api'}${path}${extra ? `${path.includes('?') ? '&' : '?'}${extra}` : ''}`;
}

const normalizeStretchPreview = (preview: StackStretchPreview): StackStretchPreview => ({
  ...preview,
  deconvolution_version: preview.deconvolution_version ?? null,
  deconvolution_id: preview.deconvolution_id ?? null,
  deconvolution: preview.deconvolution ?? null,
  preview_url: withServerUrl(preview.preview_url),
  original_preview_url: withServerUrl(preview.original_preview_url),
  fits_url: preview.fits_url ? withServerUrl(preview.fits_url) : null,
  stars_preview_url: preview.stars_preview_url ? withServerUrl(preview.stars_preview_url) : null,
  stars_original_preview_url: preview.stars_original_preview_url
    ? withServerUrl(preview.stars_original_preview_url) : null,
  stars_fits_url: preview.stars_fits_url ? withServerUrl(preview.stars_fits_url) : null,
});

const normalizeColorJob = (job: StackColorJob): StackColorJob => ({
  ...job,
  resolved_input_rc_astro: Object.fromEntries(
    Object.entries(job.resolved_input_rc_astro ?? {}).map(([role, result]) => [role, {
      ...result,
      fits_url: withServerUrl(result.fits_url),
      stars_fits_url: result.stars_fits_url ? withServerUrl(result.stars_fits_url) : null,
    }])
  ),
  resolved_color_rc_astro: job.resolved_color_rc_astro
    ? { ...job.resolved_color_rc_astro,
        fits_url: withServerUrl(job.resolved_color_rc_astro.fits_url) }
    : undefined,
});

/** No answer from the server, or a gateway's while it is down. Not a
 *  request the page cancelled. */
const serverUnreachable = (cause: unknown): boolean =>
  axios.isAxiosError(cause) &&
  !axios.isCancel(cause) &&
  (!cause.response || [502, 503, 504].includes(cause.response.status));

const stackStretchError = (cause: unknown, fallback: string): Error => {
  if (axios.isAxiosError<ApiResponse<unknown>>(cause)) {
    return new Error(cause.response?.data?.error || cause.message || fallback);
  }
  return cause instanceof Error ? cause : new Error(fallback);
};

/** What a stack build is asked for, alone or split by channel. */
export type StackPreviewStartRequest = {
  image_ids: number[];
  accepted_only: boolean;
  force?: boolean;
  /** Reproject onto the shared north-up, east-left grid. Off by default. */
  north_up?: boolean;
  mosaic?: boolean;
  /**
   * Integration order. `capture` (default) is chronological; `quality`
   * puts the best-graded frames first, which makes the progressive
   * signal-to-noise curve a reading of which frames are worth keeping.
   */
  order?: StackFrameOrder;
  /**
   * Scoring overrides (penalty scales, absolute reject limits) so stack
   * frame exclusion agrees with every other scoring surface.
   */
  scoring?: PenaltyScaleParams;
  /** How to calibrate the lights: auto (default), on (forced), or off. */
  calibration?: CalibrationMode;
  /** How the frames integrate; omitted uses the server's stacking method. */
  method?: StackMethod;
  /** Per-channel exceptions to `calibration`, by target and filter. */
  calibration_overrides?: Array<{
    target_id: number;
    filter_name: string;
    exposure_group_key?: string;
    calibration: CalibrationMode;
  }>;
  /**
   * The display pipeline a target's first color preview gets once this
   * build leaves none of its channels waiting. Omitted, the server only
   * rebuilds the color previews already composed for the target.
   */
  color_defaults?: StackColorProcessing;
  /**
   * Build only this channel of the images. The others still lend their
   * reference frames for the pier-side mapping, so this is the same build
   * Build stacks queues for the channel.
   */
  channel?: { target_id: number; filter_name: string; exposure_group_key?: string };
};

export const stackPreviewsApi = {
  startStackPreviews: async (
    dbId: string,
    projectId: number,
    request: StackPreviewStartRequest
  ): Promise<StackPreviewJob> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<StackPreviewJob>>(
      dbPath(dbId, `/projects/${projectId}/stack-previews`),
      request
    );
    if (!data.data) throw new Error(data.error || 'Failed to start stack previews');
    return data.data;
  },
  /**
   * The same request split into one build per channel, queued in channel
   * order; channels already built for it come back as they are.
   */
  startStackPreviewChannels: async (
    dbId: string,
    projectId: number,
    request: StackPreviewStartRequest
  ): Promise<StackPreviewJob[]> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<StackPreviewJob[]>>(
      dbPath(dbId, `/projects/${projectId}/stack-previews/channels`),
      request
    );
    if (!data.data) throw new Error(data.error || 'Failed to start stack previews');
    return data.data;
  },

  getStackPreviewJob: async (
    dbId: string,
    projectId: number,
    jobId: string
  ): Promise<StackPreviewJob> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<StackPreviewJob>>(
      dbPath(dbId, `/projects/${projectId}/stack-previews/${encodeURIComponent(jobId)}`)
    );
    if (!data.data) throw new Error(data.error || 'Stack preview job not found');
    return data.data;
  },

  cancelStackPreviewJob: async (
    dbId: string,
    projectId: number,
    jobId: string
  ): Promise<StackPreviewJob> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<StackPreviewJob>>(
      dbPath(dbId, `/projects/${projectId}/stack-previews/${encodeURIComponent(jobId)}/cancel`)
    );
    if (!data.data) throw new Error(data.error || 'Stack build could not be stopped');
    return data.data;
  },

  getStackActivity: async (): Promise<StackActivity> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<StackActivity>>('/stack-activity');
    return data.data ?? { schema_version: 1, active: [], scheduled: [], waiting_reapplies: [] };
  },

  /** Move a waiting stack build to `position` in the line (0 is next). */
  moveStackJob: async (jobId: string, position: number): Promise<StackActivity> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<StackActivity>>(
      `/stack-activity/${encodeURIComponent(jobId)}/move`,
      { position }
    );
    if (!data.data) throw new Error(data.error || 'Failed to move the build');
    return data.data;
  },

  /** Stop a mono or color stack build, waiting or running. */
  cancelStackJob: async (jobId: string): Promise<StackActivity> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<StackActivity>>(
      `/stack-activity/${encodeURIComponent(jobId)}/cancel`
    );
    if (!data.data) throw new Error(data.error || 'Failed to stop the build');
    return data.data;
  },

  /** The stacks WBPP made for a project and PSF Guard took in. */
  getWbppStacks: async (dbId: string, projectId: number): Promise<LatestStackPreviews> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<LatestStackPreviews>>(
      dbPath(dbId, `/projects/${projectId}/stack-previews/wbpp`)
    );
    if (!data.data) throw new Error(data.error || 'Failed to load WBPP stacks');
    return data.data;
  },

  /** A project's one-shot-color filters, their modes, and the channel stacks split from their stacks. */
  getOscChannels: async (dbId: string, projectId: number): Promise<OscChannels> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<OscChannels>>(
      dbPath(dbId, `/projects/${projectId}/stack-previews/osc`)
    );
    if (!data.data) throw new Error(data.error || 'Failed to load the one-shot-color channels');
    return data.data;
  },

  /**
   * Save what one filter's one-shot-color stacks are split into. The server
   * answers at once with the saved mode and the split it queued as a job;
   * follow the filter's `split` with `getOscChannels`.
   */
  setOscMode: async (
    dbId: string,
    projectId: number,
    request: { filter_name: string; mode: OscMode }
  ): Promise<OscChannels> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<OscChannels>>(
      dbPath(dbId, `/projects/${projectId}/stack-previews/osc/modes`),
      request
    );
    if (!data.data) throw new Error(data.error || 'Failed to save the mode');
    return data.data;
  },

  /** Take a WBPP run's master lights in as stacks: the last run by default. */
  importWbppStacks: async (
    dbId: string,
    projectId: number,
    request: { target_id?: number } = {}
  ): Promise<WbppStackImport> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<WbppStackImport>>(
      dbPath(dbId, `/projects/${projectId}/stack-previews/wbpp/import`),
      request
    );
    if (!data.data) throw new Error(data.error || 'Failed to take in the WBPP masters');
    return data.data;
  },

  getLatestStackPreviews: async (
    dbId: string,
    projectId: number
  ): Promise<LatestStackPreviews> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<LatestStackPreviews>>(
      dbPath(dbId, `/projects/${projectId}/stack-previews/latest`)
    );
    if (!data.data) throw new Error(data.error || 'Latest stack previews could not be loaded');
    return data.data;
  },

  /** A stack's coverage and rejection maps, or null when the stack was built before PSF Guard kept them. */
  getStackPreviewMaps: async (
    dbId: string,
    jobId: string,
    groupIndex: number
  ): Promise<StackMaps | null> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<{ maps: StackMaps | null }>>(
      dbPath(dbId, `/stack-previews/${encodeURIComponent(jobId)}/${groupIndex}/maps`)
    );
    if (!data.data) throw new Error(data.error || 'The stack maps could not be loaded');
    return data.data.maps;
  },

  getStackPreviewUrl: (
    dbId: string,
    jobId: string,
    groupIndex: number,
    artifactRevision: string,
    size: 'screen' | 'original' = 'screen'
  ): string => {
    const serverUrl = getCachedServerUrl();
    const basePath = serverUrl ? `${serverUrl}/api` : '/api';
    const params = new URLSearchParams();
    if (size === 'original') params.set('size', size);
    if (artifactRevision) params.set('v', artifactRevision);
    const query = params.size ? `?${params.toString()}` : '';
    return `${basePath}${dbPath(
      dbId,
      `/stack-previews/${encodeURIComponent(jobId)}/${groupIndex}/preview`
    )}${query}`;
  },

  getStackFitsUrl: (
    dbId: string,
    jobId: string,
    groupIndex: number,
    artifactRevision: string
  ): string => {
    const serverUrl = getCachedServerUrl();
    const basePath = serverUrl ? `${serverUrl}/api` : '/api';
    const revision = artifactRevision ? `?v=${encodeURIComponent(artifactRevision)}` : '';
    return `${basePath}${dbPath(
      dbId,
      `/stack-previews/${encodeURIComponent(jobId)}/${groupIndex}/fits`
    )}${revision}`;
  },

  /**
   * The window route beside a FITS download, which reads a rectangle of the
   * same file: `…/fits?v=r` becomes `…/fits/window?v=r`, relative to the API.
   */
  fitsWindowPath: (fitsUrl: string): string => fitsSiblingPath(fitsUrl, 'window'),

  /** A stack's header analysis, with its own plate solve once it has one. */
  getStackAstrometry: async (fitsUrl: string): Promise<AstrometryAnalysis> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<AstrometryAnalysis>>(
      fitsSiblingPath(fitsUrl, 'astrometry')
    );
    if (!data.data) throw new Error(data.error || 'Astrometry analysis unavailable');
    return data.data;
  },

  /** Plate-solve a stack's own pixels, pointed by its frames. */
  solveStackAstrometry: async (fitsUrl: string): Promise<AstrometryAnalysis> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<AstrometryAnalysis>>(
      fitsSiblingPath(fitsUrl, 'astrometry')
    );
    if (!data.data) throw new Error(data.error || 'Plate solve failed');
    return data.data;
  },

  /** A stack with its stars marked, as a frame's annotated image is. */
  getStackStarMarksUrl: (
    fitsUrl: string,
    size: 'screen' | 'large' | 'original' = 'large',
    maxStars?: number
  ): string => {
    const params = new URLSearchParams({ rv: RENDERED_ARTIFACT_URL_VERSION, size });
    if (maxStars !== undefined) params.set('max_stars', String(maxStars));
    return fitsSiblingUrl(fitsUrl, 'annotated', params);
  },

  /** A stack's PSF view, as a frame's is. */
  getStackPsfUrl: (
    fitsUrl: string,
    options: { num_stars?: number; psf_type?: string; sort_by?: string; selection?: string } = {}
  ): string => {
    const params = new URLSearchParams();
    for (const [key, value] of Object.entries(options)) {
      if (value !== undefined) params.set(key, String(value));
    }
    return fitsSiblingUrl(fitsUrl, 'psf', params);
  },

  /**
   * The plate solution of a mono stack's grid, from its reference frame's
   * solve, or null when no integrated frame is solved.
   */
  getStackSolution: async (
    dbId: string,
    jobId: string,
    groupIndex: number,
    artifactRevision: string
  ): Promise<OverlaySolution | null> => {
    const apiInstance = await getApi();
    const revision = artifactRevision ? `?v=${encodeURIComponent(artifactRevision)}` : '';
    const { data } = await apiInstance.get<ApiResponse<OverlaySolution | null>>(
      dbPath(dbId, `/stack-previews/${encodeURIComponent(jobId)}/${groupIndex}/solution${revision}`)
    );
    if (!data.success) throw new Error(data.error || 'The stack has no plate solution');
    return data.data ?? null;
  },

  /** The plate solution of a colour stack's grid, as for a mono stack. */
  getStackColorSolution: async (
    dbId: string,
    jobId: string,
    artifactRevision: string
  ): Promise<OverlaySolution | null> => {
    const apiInstance = await getApi();
    const revision = artifactRevision ? `?v=${encodeURIComponent(artifactRevision)}` : '';
    const { data } = await apiInstance.get<ApiResponse<OverlaySolution | null>>(
      dbPath(dbId, `/stack-previews/color/${encodeURIComponent(jobId)}/solution${revision}`)
    );
    if (!data.success) throw new Error(data.error || 'The stack has no plate solution');
    return data.data ?? null;
  },

  startMonoArtifactSearch: async (
    dbId: string,
    jobId: string,
    groupIndex: number,
    artifactRevision: string,
    region: ReferenceRegion
  ): Promise<ArtifactSearchJob> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<ArtifactSearchJob>>(
      dbPath(
        dbId,
        `/stack-previews/${encodeURIComponent(jobId)}/${groupIndex}/artifact-searches`
      ),
      { artifact_revision: artifactRevision, region }
    );
    if (!data.data) throw new Error(data.error || 'Failed to start source-frame search');
    return data.data;
  },

  startColorArtifactSearch: async (
    dbId: string,
    jobId: string,
    artifactRevision: string,
    region: ReferenceRegion
  ): Promise<ArtifactSearchJob> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<ArtifactSearchJob>>(
      dbPath(dbId, `/stack-previews/color/${encodeURIComponent(jobId)}/artifact-searches`),
      { artifact_revision: artifactRevision, region }
    );
    if (!data.data) throw new Error(data.error || 'Failed to start source-frame search');
    return data.data;
  },

  getArtifactSearch: async (dbId: string, searchId: string): Promise<ArtifactSearchJob> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<ArtifactSearchJob>>(
      dbPath(dbId, `/stack-previews/artifact-searches/${encodeURIComponent(searchId)}`)
    );
    if (!data.data) throw new Error(data.error || 'Source-frame search not found');
    return data.data;
  },

  getArtifactCropUrl: (dbId: string, searchId: string, imageId: number): string => {
    const serverUrl = getCachedServerUrl();
    const basePath = serverUrl ? `${serverUrl}/api` : '/api';
    return `${basePath}${dbPath(
      dbId,
      `/stack-previews/artifact-searches/${encodeURIComponent(searchId)}/crops/${imageId}`
    )}`;
  },

  getAppliedStackStretch: async (
    dbId: string,
    jobId: string,
    groupIndex: number,
    revision: string,
    signal?: AbortSignal
  ): Promise<StackStretchPreview | null> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<StackStretchPreview | null>>(
      dbPath(dbId, `/stack-previews/${encodeURIComponent(jobId)}/${groupIndex}/stretch`),
      { params: { v: revision }, signal }
    );
    if (data.error) throw new Error(data.error);
    return data.data ? normalizeStretchPreview(data.data) : null;
  },

  clearStackStretch: async (
    dbId: string,
    jobId: string,
    groupIndex: number,
    revision: string
  ): Promise<void> => {
    const apiInstance = await getApi();
    try {
      await apiInstance.delete(
        dbPath(dbId, `/stack-previews/${encodeURIComponent(jobId)}/${groupIndex}/stretch`),
        { params: { v: revision } }
      );
    } catch (cause) {
      throw stackStretchError(cause, 'Failed to revert stack processing');
    }
  },

  applyStackStretch: async (
    dbId: string,
    jobId: string,
    groupIndex: number,
    request: StackViewProcessingRequest,
    options?: {
      /** Live progress from a detached run's 202 polls. */
      onProgress?: (progress: StackStretchPendingProgress) => void;
      signal?: AbortSignal;
      revision?: string;
      /** Poll interval override, for tests. */
      pollIntervalMs?: number;
    }
  ): Promise<StackStretchPreview> => {
    // A long chain (RC-Astro tools take minutes) answers 202 and computes
    // detached; re-sending the identical request polls it — each poll
    // carrying the run's live progress — and finally returns the cached
    // result. The cap is generous: a CPU-only StarXTerminator pass on a
    // large stack legitimately takes a while.
    const deadline = Date.now() + 60 * 60 * 1000;
    let polling = false;
    for (;;) {
      options?.signal?.throwIfAborted();
      try {
        const apiInstance = await getApi();
        const response = await apiInstance.post<
          ApiResponse<StackStretchPreview | StackStretchPendingProgress>
        >(
          dbPath(
            dbId,
            `/stack-previews/${encodeURIComponent(jobId)}/${groupIndex}/stretch`
          ),
          request,
          { signal: options?.signal, params: { v: options?.revision, poll: polling || undefined } }
        );
        if (response.status !== 202) {
          const data = response.data.data as StackStretchPreview | null;
          if (!data) {
            throw new Error(response.data.error || 'Failed to apply stack stretch');
          }
          return normalizeStretchPreview(data);
        }
        const pending = response.data.data as StackStretchPendingProgress | null;
        if (pending && options?.onProgress) options.onProgress(pending);
        polling = true;
      } catch (cause) {
        // A server restarting answers nothing for a while, or a proxy in
        // front of it a 502–504. The run comes back from the server's job
        // journal under the same request, so a poll keeps asking.
        if (!(polling && serverUnreachable(cause))) {
          throw stackStretchError(cause, 'Failed to apply stack stretch');
        }
      }
      if (Date.now() > deadline) {
        throw new Error('Stack processing is still running; try again later');
      }
      await new Promise((resolve) => setTimeout(resolve, options?.pollIntervalMs ?? 5000));
    }
  },

  getStackColorCatalog: async (
    dbId: string,
    projectId: number
  ): Promise<StackColorCatalog> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<StackColorCatalog>>(
      dbPath(dbId, `/projects/${projectId}/stack-previews/color`)
    );
    if (!data.data) throw new Error(data.error || 'Color preview availability could not be loaded');
    return { ...data.data, jobs: data.data.jobs.map(normalizeColorJob) };
  },

  startStackColor: async (
    dbId: string,
    projectId: number,
    request: {
      target_id: number;
      kind: StackColorKind;
      combination?: StackColorCombination;
      palette?: StackNarrowbandPalette;
      automatic_palette?: boolean;
      stars?: 'automatic' | 'rgb' | 'narrowband' | 'none';
      comet?: boolean;
      force?: boolean;
      crop?: StackColorCrop;
      processing?: StackColorProcessing;
      input_sources?: StackColorInputSources;
    }
  ): Promise<StackColorJob> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<StackColorJob>>(
      dbPath(dbId, `/projects/${projectId}/stack-previews/color`),
      request
    );
    if (!data.data) throw new Error(data.error || 'Failed to start color preview');
    return normalizeColorJob(data.data);
  },

  getStackContinuumReport: async (dbId: string, jobId: string, role: StackColorRole): Promise<{
    status: string;
    plan?: { diagnostics?: { stars: { flux: number; used: boolean; validation: boolean; fractionalResidual: number | null }[] } };
    diagnostics?: { stars: { flux: number; used: boolean; validation: boolean; fractionalResidual: number | null }[] };
  }> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get(dbPath(dbId, `/stack-previews/color/${encodeURIComponent(jobId)}/continuum/${role}/report`));
    return data;
  },

  getStackColorJob: async (
    dbId: string,
    projectId: number,
    jobId: string
  ): Promise<StackColorJob> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<StackColorJob>>(
      dbPath(dbId, `/projects/${projectId}/stack-previews/color/${encodeURIComponent(jobId)}`)
    );
    if (!data.data) throw new Error(data.error || 'Color preview job not found');
    return normalizeColorJob(data.data);
  },

  getStackColorPreviewUrl: (
    dbId: string,
    jobId: string,
    artifactRevision: string,
    size: 'screen' | 'original' = 'screen'
  ): string => {
    const serverUrl = getCachedServerUrl();
    const basePath = serverUrl ? `${serverUrl}/api` : '/api';
    const params = new URLSearchParams();
    if (size === 'original') params.set('size', size);
    if (artifactRevision) params.set('v', artifactRevision);
    const query = params.size ? `?${params.toString()}` : '';
    return `${basePath}${dbPath(
      dbId,
      `/stack-previews/color/${encodeURIComponent(jobId)}/preview`
    )}${query}`;
  },

  getStackColorFitsUrl: (
    dbId: string,
    jobId: string,
    artifactRevision: string
  ): string => {
    const serverUrl = getCachedServerUrl();
    const basePath = serverUrl ? `${serverUrl}/api` : '/api';
    const revision = artifactRevision ? `?v=${encodeURIComponent(artifactRevision)}` : '';
    return `${basePath}${dbPath(
      dbId,
      `/stack-previews/color/${encodeURIComponent(jobId)}/fits`
    )}${revision}`;
  },

  getStackCalibrationMasters: async (
    dbId: string,
    source: StackMasterSource
  ): Promise<StackCalibrationMasters> => {
    const apiInstance = await getApi();
    const artifactPath = source.kind === 'mono'
      ? `${encodeURIComponent(source.jobId)}/${source.groupIndex}`
      : `color/${encodeURIComponent(source.jobId)}`;
    const { data } = await apiInstance.get<ApiResponse<StackCalibrationMasters>>(
      dbPath(dbId, `/stack-previews/${artifactPath}/calibration-masters`),
      { params: { revision: source.artifactRevision } }
    );
    if (!data.data) throw new Error(data.error || 'Failed to load calibration masters');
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
};
