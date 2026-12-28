/** Which finished pictures the Sky shows, and which stacks they stand for. */
import type { FinishedPictureImage, FinishedPicturePlace, FinishedPictureView } from '../../api/types';
import type { ShownTarget } from './skyModel';

export type PlacedPicture = FinishedPictureView & { image: FinishedPictureImage; place: FinishedPicturePlace };

const isPlaced = (picture: FinishedPictureView): picture is PlacedPicture => !!picture.image && !!picture.place;

/** The day a picture was added, as the nights are written: `2026-09-24`. */
export function dayAdded(picture: FinishedPictureView): string {
  const day = new Date(picture.added_at * 1000);
  const two = (value: number) => String(value).padStart(2, '0');
  return `${day.getFullYear()}-${two(day.getMonth() + 1)}-${two(day.getDate())}`;
}

const projectKey = (dbId: string, projectId: number) => `${dbId}:${projectId}`;

const projectsOf = (picture: FinishedPictureView) =>
  new Set(picture.projects.map((project) => projectKey(project.catalog, project.project_id)));

/**
 * The pictures to draw, the newest last so that it is on top. A picture is
 * drawn when a target of one of its projects is shown, and once the timeline
 * reaches the day it was added.
 */
export function shownPictures(pictures: FinishedPictureView[], targets: ShownTarget[], asOfNight: string | null): PlacedPicture[] {
  const shown = new Set(targets.map(({ target }) => projectKey(target.db_id, target.project_id)));
  return pictures
    .filter(isPlaced)
    .filter((picture) => !asOfNight || dayAdded(picture) <= asOfNight)
    .filter((picture) => [...projectsOf(picture)].some((project) => shown.has(project)))
    .sort((a, b) => a.added_at - b.added_at);
}

/** Whether `picture` is of the target's project. */
export const showsProjectOf = (picture: FinishedPictureView, { target }: ShownTarget) =>
  projectsOf(picture).has(projectKey(target.db_id, target.project_id));
