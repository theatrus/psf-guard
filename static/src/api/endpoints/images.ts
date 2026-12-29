// Light frames: lists, previews, grades and analysis.

import type { PixelRect, PixelWindow } from '../../utils/pixelWindow';
import type {StackMasterSource, ApiResponse, Image, ImageQuery, BatchGradeEntry, BatchGradeResponse, UpdateGradeRequest, StarDetectionResponse, PreviewOptions, StudioRenderBatchStatus, StudioRenderPreviewDescriptor, SequenceAnalysisRequest, SequenceAnalysisResponse, ImageQualityResponse, PenaltyScaleParams, SpatialScanRequest, SpatialScanStatus, SpatialScanStatusRequest, QualityBackfillRequest, QualityBackfillStatus, PreviewDescriptor, ImagePreviewDescriptor, CalibrationMasterPreviewDescriptor, CalibrationFramePreviewDescriptor, FlatRatioPreviewDescriptor, GenerationStatus, PreviewStatus, AstrometryAnalysis, SatelliteAnalysis, SatelliteAnalysisStatus} from '../types';
import { RENDERED_ARTIFACT_URL_VERSION, dbPath, getApi, getCachedServerUrl } from '../http';

/** Lights per request when a view reads every light of a catalog. */
export const IMAGE_PAGE_SIZE = 5000;

export interface QueryField {
  name: string;
  type: 'number' | 'time' | 'string' | 'bool';
  unit: string;
  description: string;
  aliases: string[];
  provider: string;
}

export const imagesApi = {
  getQueryFields: async (dbId: string): Promise<QueryField[]> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<QueryField[]>>(dbPath(dbId, '/query/fields'));
    return data.data ?? [];
  },
  matchingImageIds: async (dbId: string, query: ImageQuery, signal: AbortSignal): Promise<number[]> => {
    const api = await getApi();
    const { data } = await api.post<ApiResponse<number[]>>(dbPath(dbId, '/images/query/ids'), query, { signal });
    if (!data.data) throw new Error('Could not load matching frames.');
    return data.data;
  },
  /** Which frames calibrate one light, and what the health check finds. */
  getImageCalibration: async (
    dbId: string,
    imageId: number,
    /** The view's night split over the server's setting (useNightSplit). */
    nights?: 'rig' | 'catalog' | null,
  ): Promise<import('../types').ImageCalibrationExplanation> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<
      ApiResponse<import('../types').ImageCalibrationExplanation>
    >(dbPath(dbId, `/images/${imageId}/calibration`), { params: nights ? { nights } : undefined });
    if (!data.data) throw new Error(data.error || 'Failed to read the light\'s calibration');
    return data.data;
  },

  /** The window route of a frame's file, or of one of its copies. */
  getImageWindowPath: (dbId: string, imageId: number, copy?: string): string =>
    dbPath(dbId, `/images/${imageId}/window${copy ? `?copy=${encodeURIComponent(copy)}` : ''}`),

  getPixelWindow: async (path: string, rect: PixelRect): Promise<PixelWindow> => {
    const apiInstance = await getApi();
    const params = new URLSearchParams({
      x: String(rect.x),
      y: String(rect.y),
      width: String(rect.width),
      height: String(rect.height),
    });
    const { data } = await apiInstance.get<ApiResponse<PixelWindow>>(
      `${path}${path.includes('?') ? '&' : '?'}${params.toString()}`
    );
    if (!data.data) throw new Error(data.error || 'Pixel values could not be read');
    return data.data;
  },

  /** The catalog's newest light and the frames of its night, oldest first. */
  getNewestLights: async (dbId: string): Promise<import('../types').NewestLights> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<import('../types').NewestLights>>(
      dbPath(dbId, '/images/newest')
    );
    if (!data.data) throw new Error(data.error || 'Failed to read the newest light');
    return data.data;
  },

  getImages: async (dbId: string, query: ImageQuery): Promise<Image[]> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<Image[]>>(dbPath(dbId, '/images'), {
      params: query,
    });
    return data.data || [];
  },

  /** Every light the query matches, read a page at a time so no answer
   *  grows with the catalog. A light that arrives between two pages can
   *  move another onto the next page; it is kept once. */
  getAllImages: async (
    dbId: string,
    query: Omit<ImageQuery, 'limit' | 'offset'>,
    pageSize = IMAGE_PAGE_SIZE,
  ): Promise<Image[]> => {
    const images: Image[] = [];
    const seen = new Set<number>();
    for (let offset = 0; ; offset += pageSize) {
      const page = await imagesApi.getImages(dbId, { ...query, limit: pageSize, offset });
      for (const image of page) {
        if (!seen.has(image.id)) {
          seen.add(image.id);
          images.push(image);
        }
      }
      if (page.length < pageSize) return images;
    }
  },

  getImage: async (dbId: string, imageId: number): Promise<Image> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<Image>>(
      dbPath(dbId, `/images/${imageId}`)
    );
    if (!data.data) throw new Error('Image not found');
    return data.data;
  },

  getImageAstrometry: async (dbId: string, imageId: number): Promise<AstrometryAnalysis> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<AstrometryAnalysis>>(
      dbPath(dbId, `/images/${imageId}/astrometry`)
    );
    if (!data.data) throw new Error(data.error || 'Astrometry analysis unavailable');
    return data.data;
  },

  solveImageAstrometry: async (dbId: string, imageId: number): Promise<AstrometryAnalysis> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<AstrometryAnalysis>>(
      dbPath(dbId, `/images/${imageId}/astrometry`)
    );
    if (!data.data) throw new Error(data.error || 'Plate solve failed');
    return data.data;
  },

  getImageSatellites: async (dbId: string, imageId: number): Promise<SatelliteAnalysisStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<SatelliteAnalysisStatus>>(
      dbPath(dbId, `/images/${imageId}/satellites`)
    );
    if (!data.data) throw new Error(data.error || 'Satellite analysis unavailable');
    return data.data;
  },

  predictImageSatellites: async (dbId: string, imageId: number): Promise<SatelliteAnalysis> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<SatelliteAnalysis>>(
      dbPath(dbId, `/images/${imageId}/satellites`)
    );
    if (!data.data) throw new Error(data.error || 'Satellite prediction failed');
    return data.data;
  },

  updateImageGrade: async (
    dbId: string,
    imageId: number,
    request: UpdateGradeRequest
  ): Promise<void> => {
    const apiInstance = await getApi();
    await apiInstance.put(dbPath(dbId, `/images/${imageId}/grade`), request);
  },

  /** Grade many images in one request and one server transaction. Returns
   * the grades it replaced so callers can record undo state without a
   * request per image. */
  batchUpdateImageGrades: async (
    dbId: string,
    updates: BatchGradeEntry[]
  ): Promise<BatchGradeResponse> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<BatchGradeResponse>>(
      dbPath(dbId, '/images/grade'),
      { updates }
    );
    return data.data!;
  },

  getStarDetection: async (
    dbId: string,
    imageId: number,
    copy?: string
  ): Promise<StarDetectionResponse> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<StarDetectionResponse>>(
      dbPath(dbId, `/images/${imageId}/stars`),
      copy ? { params: { copy } } : undefined
    );
    if (!data.data) throw new Error('Star detection failed');
    return data.data;
  },

  // Batch readiness poll for on-demand previews/annotated images. One request
  // for a whole grid of pending images instead of one poll per image. Returns
  // statuses parallel to `requests`.
  getGenerationStatus: async (
    dbId: string,
    requests: PreviewDescriptor[]
  ): Promise<PreviewStatus[]> => {
    const apiInstance = await getApi();
    // Four endpoints answer: light previews, a stack's masters, the
    // calibration library's frames and masters, and a PSF Studio picture's
    // render.
    const route = (d: PreviewDescriptor) =>
      d.kind === 'studio_render'
        ? 'studio'
        : d.kind === 'calibration_frame' || d.kind === 'flat_ratio'
          || (d.kind === 'calibration_master' && d.source.kind === 'library')
          ? 'library'
          : d.kind === 'calibration_master' ? 'stack' : 'image';
    const imageRequests = requests.filter((d) => route(d) === 'image') as ImagePreviewDescriptor[];
    const masterRequests = requests.filter((d) => route(d) === 'stack') as (
      CalibrationMasterPreviewDescriptor & { source: StackMasterSource }
    )[];
    const libraryRequests = requests.filter((d) => route(d) === 'library') as (
      CalibrationFramePreviewDescriptor | CalibrationMasterPreviewDescriptor | FlatRatioPreviewDescriptor
    )[];
    const imageRequest = imageRequests.length ? apiInstance.post<
      ApiResponse<{ statuses: GenerationStatus[] }>
    >(dbPath(dbId, '/images/generation-status'), {
      requests: imageRequests.map((d) => ({
        image_id: d.imageId,
        kind: d.kind,
        size: d.size,
        stretch: d.stretch,
        midtone: d.midtone,
        shadow: d.shadow,
        max_stars: d.maxStars,
        color: d.color,
        copy: d.copy,
      })),
    }).then(({ data }) => data.data?.statuses ?? []) : Promise.resolve([]);
    const masterRequest = masterRequests.length ? apiInstance.post<
      ApiResponse<{ statuses: GenerationStatus[] }>
    >(dbPath(dbId, '/stack-previews/calibration-masters/generation-status'), {
      requests: masterRequests.map((d) => ({
        source: {
          kind: d.source.kind,
          job_id: d.source.jobId,
          ...(d.source.kind === 'mono' ? { group_index: d.source.groupIndex } : {}),
          artifact_revision: d.source.artifactRevision,
        },
        master_id: d.masterId,
        size: d.size,
        midtone: d.midtone,
        shadow: d.shadow,
      })),
    }).then(({ data }) => data.data?.statuses ?? []) : Promise.resolve([]);
    const libraryRequest = libraryRequests.length ? apiInstance.post<
      ApiResponse<{ statuses: GenerationStatus[] }>
    >(dbPath(dbId, '/calibrations/generation-status'), {
      requests: libraryRequests.map((d) => d.kind === 'calibration_frame'
        ? { target: 'frame', id: d.frameUuid, view: d.view, size: d.size, stretch: d.stretch }
        : d.kind === 'flat_ratio'
          ? { target: 'ratio', earlier: d.earlier, later: d.later, stretch: d.stretch }
          : { target: 'master', id: d.masterId, size: d.size, midtone: d.midtone, shadow: d.shadow }),
    }).then(({ data }) => data.data?.statuses ?? []) : Promise.resolve([]);
    // One request for every PSF Studio picture in the batch. It is a read,
    // so a viewer may poll it. The server answers each picture as its own
    // status route would: a refusal, as for a draft the server no longer
    // has or a picture whose stacks it lacks, ends that picture's poll and
    // carries the HTTP status the single route answers with.
    const studioRequests = requests.filter((d) => route(d) === 'studio') as StudioRenderPreviewDescriptor[];
    const studioRequest = studioRequests.length ? apiInstance.post<
      ApiResponse<{ statuses: StudioRenderBatchStatus[] }>
    >(dbPath(dbId, '/studio-documents/render/generation-status'), {
      requests: studioRequests.map((d) => ({
        document_id: d.documentId,
        ...(d.draft !== undefined ? { draft: d.draft } : { revision: d.revision }),
        place: d.place,
        size: d.size,
      })),
    }).then(({ data }) => (data.data?.statuses ?? []).map((status): PreviewStatus => ({
      state: status.state,
      error: status.error,
      ...(status.refused !== undefined ? { refused: status.refused } : {}),
      ...(status.refused === undefined
        ? { progress: { stage: status.stage, detail: status.detail, percent: status.percent } }
        : {}),
    }))) : Promise.resolve([]);
    // An unavailable endpoint must not stall unrelated previews in this batch.
    const [images, masters, library, studio] = await Promise.allSettled([
      imageRequest, masterRequest, libraryRequest, studioRequest,
    ]);
    const statuses = {
      image: images.status === 'fulfilled' ? images.value : [],
      stack: masters.status === 'fulfilled' ? masters.value : [],
      library: library.status === 'fulfilled' ? library.value : [],
      studio: studio.status === 'fulfilled' ? studio.value : [],
    };
    const next = { image: 0, stack: 0, library: 0, studio: 0 };
    return requests.map((d) => {
      const kind = route(d);
      return statuses[kind][next[kind]++] ?? { state: 'generating' };
    });
  },

  getPreviewUrl: (dbId: string, imageId: number, options?: PreviewOptions): string => {
    const serverUrl = getCachedServerUrl();
    const params = new URLSearchParams();
    params.set('rv', RENDERED_ARTIFACT_URL_VERSION);
    if (options?.size) params.append('size', options.size);
    if (options?.stretch !== undefined) params.append('stretch', String(options.stretch));
    if (options?.midtone !== undefined) params.append('midtone', String(options.midtone));
    if (options?.shadow !== undefined) params.append('shadow', String(options.shadow));
    // Sent explicitly either way, so the URL states what it wants rather than
    // depending on the server's default staying put.
    if (options?.color !== undefined) params.append('color', String(options.color));
    if (options?.copy) params.append('copy', options.copy);

    const queryString = params.toString();
    const basePath = serverUrl ? `${serverUrl}/api` : '/api';
    return `${basePath}${dbPath(dbId, `/images/${imageId}/preview`)}${
      queryString ? `?${queryString}` : ''
    }`;
  },

  getAnnotatedUrl: (
    dbId: string,
    imageId: number,
    size: 'screen' | 'large' | 'original' = 'large',
    maxStars?: number,
    copy?: string
  ): string => {
    const serverUrl = getCachedServerUrl();
    const params = new URLSearchParams();
    params.set('rv', RENDERED_ARTIFACT_URL_VERSION);
    params.append('size', size);
    if (maxStars !== undefined) {
      params.append('max_stars', String(maxStars));
    }
    if (copy) params.append('copy', copy);
    const basePath = serverUrl ? `${serverUrl}/api` : '/api';
    return `${basePath}${dbPath(dbId, `/images/${imageId}/annotated`)}?${params.toString()}`;
  },

  getPsfUrl: (
    dbId: string,
    imageId: number,
    options?: {
      num_stars?: number;
      psf_type?: string;
      sort_by?: string;
      grid_cols?: number;
      selection?: string;
      copy?: string;
    }
  ): string => {
    const serverUrl = getCachedServerUrl();
    const params = new URLSearchParams();
    if (options?.copy) params.append('copy', options.copy);
    if (options?.num_stars) params.append('num_stars', String(options.num_stars));
    if (options?.psf_type) params.append('psf_type', options.psf_type);
    if (options?.sort_by) params.append('sort_by', options.sort_by);
    if (options?.grid_cols) params.append('grid_cols', String(options.grid_cols));
    if (options?.selection) params.append('selection', options.selection);

    const queryString = params.toString();
    const basePath = serverUrl ? `${serverUrl}/api` : '/api';
    return `${basePath}${dbPath(dbId, `/images/${imageId}/psf`)}${
      queryString ? `?${queryString}` : ''
    }`;
  },

  analyzeSequence: async (
    dbId: string,
    request: SequenceAnalysisRequest | SequenceAnalysisRequest | SequenceAnalysisRequest
  ): Promise<SequenceAnalysisResponse> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<SequenceAnalysisResponse>>(
      dbPath(dbId, '/analysis/sequence'),
      { params: request }
    );
    if (!data.data) throw new Error('Sequence analysis failed');
    return data.data;
  },

  getImageQuality: async (
    dbId: string,
    imageId: number,
    penalties?: PenaltyScaleParams
  ): Promise<ImageQualityResponse> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<ImageQualityResponse>>(
      dbPath(dbId, `/analysis/image/${imageId}`),
      { params: penalties }
    );
    if (!data.data) throw new Error('Image quality data not found');
    return data.data;
  },

  startSpatialScan: async (
    dbId: string,
    request: SpatialScanRequest
  ): Promise<SpatialScanStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<SpatialScanStatus>>(
      dbPath(dbId, '/analysis/quality-scan'),
      request
    );
    if (!data.data) throw new Error('Failed to start spatial scan');
    return data.data;
  },

  getSpatialScanStatus: async (
    dbId: string,
    request?: SpatialScanStatusRequest
  ): Promise<SpatialScanStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<SpatialScanStatus>>(
      dbPath(dbId, '/analysis/quality-scan'),
      { params: request }
    );
    if (!data.data) throw new Error('Failed to get spatial scan status');
    return data.data;
  },

  startQualityBackfill: async (
    dbId: string,
    request: QualityBackfillRequest
  ): Promise<QualityBackfillStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<QualityBackfillStatus>>(
      dbPath(dbId, '/analysis/quality-backfill'),
      request
    );
    if (!data.data) throw new Error('Failed to start database quality analysis');
    return data.data;
  },

  /** Analyze frames as they arrive by sync, upload or auto-import. */
  setAnalyzeNewFrames: async (dbId: string, enabled: boolean): Promise<QualityBackfillStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<QualityBackfillStatus>>(
      dbPath(dbId, '/analysis/quality-backfill/new-frames'),
      { enabled }
    );
    if (!data.data) throw new Error(data.error || 'Failed to save the setting');
    return data.data;
  },

  getQualityBackfillStatus: async (dbId: string): Promise<QualityBackfillStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<QualityBackfillStatus>>(
      dbPath(dbId, '/analysis/quality-backfill')
    );
    if (!data.data) throw new Error('Failed to get database quality status');
    return data.data;
  },
};
