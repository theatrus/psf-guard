// PSF Studio pictures stored on the server and the Studio home folder.

import type {
  ApiResponse,
  StudioDocumentSummary,
  StudioHome,
  StudioDocumentRecord,
  StudioEditAnswer,
  StudioEditCommand,
  StudioExportFormat,
  StudioExportStatus,
  StudioPictureSource,
  StudioPictureTree,
  StudioRenderSize,
  StudioRenderStatus,
  StudioHomeMovePreview,
} from '../types';
import { getApi, withServerUrl } from '../http';

export const studioApi = {
  /** A project's PSF Studio documents, most recently saved first. */
  getStudioDocuments: async (dbId: string, projectId: number): Promise<StudioDocumentSummary[]> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<StudioDocumentSummary[]>>(
      `/db/${encodeURIComponent(dbId)}/studio-documents`,
      { params: { project: projectId } }
    );
    if (!data.data) throw new Error(data.error || 'Failed to load the Studio documents');
    return data.data;
  },

  /** Deletes a Studio document, its revisions, and the files no other
   *  document uses. */
  /** Renames a Studio document without a new revision. */
  renameStudioDocument: async (
    dbId: string,
    id: string,
    name: string,
  ): Promise<StudioDocumentSummary> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.patch<ApiResponse<StudioDocumentSummary>>(
      `/db/${encodeURIComponent(dbId)}/studio-documents/${encodeURIComponent(id)}`,
      { name },
    );
    if (!data.success || !data.data) {
      throw new Error(data.error || 'The Studio document was not renamed');
    }
    return data.data;
  },

  deleteStudioDocument: async (dbId: string, id: string): Promise<void> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.delete<ApiResponse<unknown>>(
      `/db/${encodeURIComponent(dbId)}/studio-documents/${encodeURIComponent(id)}`
    );
    if (!data.success) throw new Error(data.error || 'The Studio document was not deleted');
  },

  /** A Studio document's current revision as color processing settings. */
  getStudioDocumentProcessing: async (dbId: string, id: string): Promise<unknown> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<unknown>>(
      `/db/${encodeURIComponent(dbId)}/studio-documents/${encodeURIComponent(id)}/processing`
    );
    if (!data.data) throw new Error(data.error || 'The document cannot be a Color processing setup');
    return data.data;
  },

  /** The folder that holds a database's PSF Studio files, what it holds,
   *  and a folder move under way or stopped. */
  getStudioHome: async (dbId: string): Promise<StudioHome> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<StudioHome>>(
      `/db/${encodeURIComponent(dbId)}/studio-home`
    );
    if (!data.data) throw new Error(data.error || 'Failed to load the PSF Studio folder');
    return data.data;
  },

  /** What moving a database's PSF Studio files to `folder` would do.
   *  Nothing is moved. A blank folder is the default one. */
  previewStudioHomeMove: async (dbId: string, folder: string): Promise<StudioHomeMovePreview> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<StudioHomeMovePreview>>(
      `/db/${encodeURIComponent(dbId)}/studio-home/preview`,
      { folder },
    );
    if (!data.data) throw new Error(data.error || 'The move could not be previewed');
    return data.data;
  },

  /** Starts moving a database's PSF Studio files to `folder`, or finishes
   *  a stopped move to it. */
  moveStudioHome: async (dbId: string, folder: string): Promise<StudioHome> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<StudioHome>>(
      `/db/${encodeURIComponent(dbId)}/studio-home/move`,
      { folder },
    );
    if (!data.data) throw new Error(data.error || 'The move did not start');
    return data.data;
  },

  /** Stops the running move after the file it is copying. */
  stopStudioHomeMove: async (dbId: string): Promise<void> => {
    const apiInstance = await getApi();
    await apiInstance.post(`/db/${encodeURIComponent(dbId)}/studio-home/move/stop`);
  },

  /** Undoes a stopped move: removes the files it copied to the new folder. */
  undoStudioHomeMove: async (dbId: string): Promise<StudioHome> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<StudioHome>>(
      `/db/${encodeURIComponent(dbId)}/studio-home/move/undo`
    );
    if (!data.data) throw new Error(data.error || 'The move was not undone');
    return data.data;
  },

  /** A revision of a PSF Studio picture as the server renders it: an sRGB
   *  PNG. The server answers 202 while it prepares and renders the picture. */
  studioRenderUrl: (
    dbId: string,
    id: string,
    revision: number,
    size: StudioRenderSize = 'screen',
  ): string =>
    withServerUrl(
      `/api/db/${encodeURIComponent(dbId)}/studio-documents/${encodeURIComponent(id)}/render`
        + `?revision=${revision}&size=${size}`,
    ),

  /** Where the server's render of a revision stands, and what the rendered
   *  picture is without. Asks the server to render nothing. */
  getStudioRenderStatus: async (
    dbId: string,
    id: string,
    revision: number,
    size: StudioRenderSize = 'screen',
  ): Promise<StudioRenderStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<StudioRenderStatus>>(
      `/db/${encodeURIComponent(dbId)}/studio-documents/${encodeURIComponent(id)}/render/status`,
      { params: { revision, size } },
    );
    if (!data.data) throw new Error(data.error || 'Failed to load the picture\'s render status');
    return data.data;
  },

  /** A picture rendered by the server at one place of its tree: a saved
   *  revision or a draft. `attempt` only makes the address new, so the
   *  image is asked for again after a draft was posted again. */
  studioPictureRenderUrl: (
    dbId: string,
    id: string,
    source: StudioPictureSource,
    place: string,
    size: StudioRenderSize = 'screen',
    attempt = 0,
  ): string => {
    const query = new URLSearchParams();
    if ('draft' in source) query.set('draft', source.draft);
    else query.set('revision', String(source.revision));
    query.set('place', place);
    query.set('size', size);
    // A person is looking at this picture and changing it.
    query.set('priority', 'interactive');
    if (attempt > 0) query.set('n', String(attempt));
    return withServerUrl(
      `/api/db/${encodeURIComponent(dbId)}/studio-documents/${encodeURIComponent(id)}/render?${query}`,
    );
  },

  /** Where the server's render of a picture at a place stands. */
  getStudioPictureRenderStatus: async (
    dbId: string,
    id: string,
    source: StudioPictureSource,
    place: string | undefined,
    size: StudioRenderSize = 'screen',
  ): Promise<StudioRenderStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<StudioRenderStatus>>(
      `/db/${encodeURIComponent(dbId)}/studio-documents/${encodeURIComponent(id)}/render/status`,
      { params: { ...source, ...(place ? { place } : {}), size } },
    );
    if (!data.data) throw new Error(data.error || 'Failed to load the picture\'s render status');
    return data.data;
  },

  /** A picture's tree: a saved revision's, the newest when none is given,
   *  or a draft's. */
  getStudioPictureTree: async (
    dbId: string,
    id: string,
    source?: StudioPictureSource,
  ): Promise<StudioPictureTree> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<StudioPictureTree>>(
      `/db/${encodeURIComponent(dbId)}/studio-documents/${encodeURIComponent(id)}/tree`,
      { params: source ?? {} },
    );
    if (!data.data) throw new Error(data.error || 'Failed to load the picture');
    return data.data;
  },

  /** Applies edit commands to a revision or a draft of a picture. The
   *  server keeps the result as a draft; nothing is saved. */
  editStudioPicture: async (
    dbId: string,
    id: string,
    base: StudioPictureSource,
    commands: StudioEditCommand[],
  ): Promise<StudioEditAnswer> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<StudioEditAnswer>>(
      `/db/${encodeURIComponent(dbId)}/studio-documents/${encodeURIComponent(id)}/edit`,
      { base, commands },
    );
    if (!data.data) throw new Error(data.error || 'The picture was not changed');
    return data.data;
  },

  /** Saves a draft of a picture as the revision after `baseRevision`. The
   *  server answers 409 with the record when a newer revision was saved. */
  saveStudioPicture: async (
    dbId: string,
    id: string,
    draft: string,
    baseRevision: number,
  ): Promise<StudioDocumentRecord> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<StudioDocumentRecord>>(
      `/db/${encodeURIComponent(dbId)}/studio-documents/${encodeURIComponent(id)}/save`,
      { draft, base_revision: baseRevision },
    );
    if (!data.data) throw new Error(data.error || 'The picture was not saved');
    return data.data;
  },

  /** Asks the server to write a picture as a file, and to keep it in the
   *  picture's exports when asked. Answers where the export stands. */
  exportStudioPicture: async (
    dbId: string,
    id: string,
    source: StudioPictureSource,
    format: StudioExportFormat,
    saveToProject: boolean,
  ): Promise<StudioExportStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<StudioExportStatus>>(
      `/db/${encodeURIComponent(dbId)}/studio-documents/${encodeURIComponent(id)}/export`,
      { ...source, format, save_to_project: saveToProject },
    );
    if (!data.data) throw new Error(data.error || 'The export did not start');
    return data.data;
  },

  /** Where an export stands. Asks the server to write nothing.
   *  `saveToProject` is what the export was started with: an export kept
   *  in the picture's exports is ready only once the project lists it. */
  getStudioExportStatus: async (
    dbId: string,
    id: string,
    source: StudioPictureSource,
    format: StudioExportFormat,
    saveToProject = false,
  ): Promise<StudioExportStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<StudioExportStatus>>(
      `/db/${encodeURIComponent(dbId)}/studio-documents/${encodeURIComponent(id)}/export`,
      { params: { ...source, format, save_to_project: saveToProject } },
    );
    if (!data.data) throw new Error(data.error || 'Failed to load the export\'s status');
    return data.data;
  },

  /** Where an export's file is downloaded once it is written. */
  studioExportFileUrl: (
    dbId: string,
    id: string,
    source: StudioPictureSource,
    format: StudioExportFormat,
  ): string => {
    const query = new URLSearchParams({ format });
    if ('draft' in source) query.set('draft', source.draft);
    else query.set('revision', String(source.revision));
    return withServerUrl(
      `/api/db/${encodeURIComponent(dbId)}/studio-documents/${encodeURIComponent(id)}/export/file?${query}`,
    );
  },

  /** Where a file a Studio document uses can be downloaded. */
  studioFileUrl: (dbId: string, sha256: string): string =>
    withServerUrl(`/api/db/${encodeURIComponent(dbId)}/studio-documents/files/${sha256}`),
};
