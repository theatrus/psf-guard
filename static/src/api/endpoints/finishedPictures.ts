// Finished pictures: processed pictures of a project, shown on the Sky.

import type {
  AddStudioPictureRequest,
  ApiResponse,
  FinishedPictureId,
  FinishedPictureView,
  PlaceByHandRequest,
  ProjectChoice,
} from '../types';
import { getApi } from '../http';

function read<T>(data: ApiResponse<T>, failed: string): T {
  if (data.data == null) throw new Error(data.error || failed);
  return data.data;
}

const path = (id: FinishedPictureId) => `/finished-pictures/${encodeURIComponent(id)}`;

/** The file is the request's body, sent as it is read. */
const upload = (onPercent?: (percent: number) => void) => ({
  headers: { 'Content-Type': 'application/octet-stream' },
  onUploadProgress: ({ loaded, total }: { loaded: number; total?: number }) => {
    if (total) onPercent?.(Math.round((100 * loaded) / total));
  },
});

export const finishedPicturesApi = {
  getFinishedPictures: async (): Promise<FinishedPictureView[]> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<FinishedPictureView[]>>('/finished-pictures');
    return read(data, 'Failed to read the finished pictures');
  },

  addFinishedPicture: async (of: ProjectChoice, file: File, onPercent?: (percent: number) => void): Promise<FinishedPictureView> => {
    const api = await getApi();
    const { data } = await api.post<ApiResponse<FinishedPictureView>>('/finished-pictures', file, {
      params: { ...of, file: file.name },
      ...upload(onPercent),
    });
    return read(data, 'Failed to add the picture');
  },

  replaceFinishedPicture: async (id: FinishedPictureId, file: File, onPercent?: (percent: number) => void): Promise<FinishedPictureView> => {
    const api = await getApi();
    const { data } = await api.put<ApiResponse<FinishedPictureView>>(`${path(id)}/file`, file, {
      params: { file: file.name },
      ...upload(onPercent),
    });
    return read(data, 'Failed to replace the picture');
  },

  /** Copy a PSF Studio picture as it is now, as a new finished picture or in
   *  place of one. */
  addStudioFinishedPicture: async (request: AddStudioPictureRequest): Promise<FinishedPictureView> => {
    const api = await getApi();
    const { data } = await api.post<ApiResponse<FinishedPictureView>>('/finished-pictures/from-studio', request);
    return read(data, 'Failed to add the PSF Studio picture');
  },

  renameFinishedPicture: async (id: FinishedPictureId, name: string): Promise<FinishedPictureView> => {
    const api = await getApi();
    const { data } = await api.put<ApiResponse<FinishedPictureView>>(path(id), { name });
    return read(data, 'Failed to rename the picture');
  },

  placeFinishedPicture: async (id: FinishedPictureId, request: PlaceByHandRequest): Promise<FinishedPictureView> => {
    const api = await getApi();
    const { data } = await api.put<ApiResponse<FinishedPictureView>>(`${path(id)}/place`, request);
    return read(data, 'Failed to save the place');
  },

  /** Look for the picture's place from its stars again. */
  solveFinishedPicture: async (id: FinishedPictureId): Promise<FinishedPictureView> => {
    const api = await getApi();
    const { data } = await api.post<ApiResponse<FinishedPictureView>>(`${path(id)}/solve`);
    return read(data, 'Failed to look for the place');
  },

  stopFinishedPicture: async (id: FinishedPictureId): Promise<void> => {
    const api = await getApi();
    await api.post(`${path(id)}/stop`);
  },

  removeFinishedPicture: async (id: FinishedPictureId): Promise<void> => {
    const api = await getApi();
    await api.delete(path(id));
  },
};
