import { useQuery, type QueryClient } from '@tanstack/react-query';
import { apiClient } from '../../api/client';
import type { FinishedPictureView } from '../../api/types';

const KEY = ['finishedPictures'] as const;
const WORKING_MS = 2_000;
const IDLE_MS = 60_000;

/** The finished pictures of every project, read often while one is being
 *  placed. */
export function useFinishedPictures() {
  return useQuery({
    queryKey: KEY,
    queryFn: apiClient.getFinishedPictures,
    refetchInterval: ({ state }) => (state.data?.some((picture) => picture.job) ? WORKING_MS : IDLE_MS),
  });
}

export const refreshFinishedPictures = (client: QueryClient) => client.invalidateQueries({ queryKey: KEY });

/** The pictures added to one project itself. */
export const picturesOfProject = (pictures: FinishedPictureView[] | undefined, dbId: string, projectId: number) =>
  (pictures ?? []).filter((picture) => picture.catalog === dbId && picture.project_id === projectId);

/** How a picture got its place, for a person. */
export function placeText(picture: FinishedPictureView): string {
  const placed = picture.place?.placed;
  if (!placed) return 'No place on the sky yet';
  if (placed.by === 'hand') return 'Placed by hand';
  return `Placed by ${placed.matched_stars} stars`;
}

/** The files a person can add. */
export const PICTURE_FILES = '.jpg,.jpeg,.png,.tif,.tiff,image/jpeg,image/png,image/tiff';
