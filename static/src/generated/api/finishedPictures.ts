// Generated from the server's Rust types by crates/guard/server/src/tests/api_types.rs.
// Do not edit: change the Rust type, then run
//   PSF_GUARD_WRITE_API_TYPES=1 cargo test -p psf-guard --lib api_types

import type { SkyTanWcs } from './mosaic';

/**
 * The id of a finished picture, which its folder has as its name.
 */
export type FinishedPictureId = string;

/**
 * Who found a picture's place.
 */
export type PlacedBy =
  | { "by": "stars", matched_stars: number, rms_arcsec: number,
    /**
     * How far its center is from the nearest of the project's targets,
     * in degrees.
     */
    away_deg?: number, }
  | { "by": "hand" };

/**
 * A project by its row in an open catalog.
 */
export type FinishedPictureProject = {
  catalog: string;
  project_id: number;
};

/**
 * The work a picture has, running or waiting for its turn.
 */
export type FinishedPictureJob = {
  queued: boolean;
  /**
   * What it does now, such as `Matching its stars`.
   */
  doing: string;
  stopping: boolean;
};

export type FinishedPictureFile = {
  name: string;
  bytes: number;
  /**
   * Where it is downloaded.
   */
  url: string;
};

export type FinishedPictureOfStudio = {
  document_id: string;
  /**
   * The revision copied.
   */
  revision?: number;
  /**
   * What the server could not draw of it.
   */
  left_out: Array<string>;
};

/**
 * The image the Sky draws.
 */
export type FinishedPictureImage = {
  url: string;
  width: number;
  height: number;
  /**
   * The size of the original.
   */
  full_width: number;
  full_height: number;
};

export type FinishedPicturePlace = {
  wcs: SkyTanWcs;
  placed: PlacedBy;
};

export type FinishedPictureView = {
  id: FinishedPictureId;
  /**
   * The catalog of its project: a database, or the server's fused
   * projects.
   */
  catalog: string;
  project_id: number;
  /**
   * The project's GUID, which is a fused project's id.
   */
  project: string;
  /**
   * The projects whose stacks it stands for on the Sky: its own, or
   * those that its fused project is made of.
   */
  projects: Array<FinishedPictureProject>;
  name: string;
  /**
   * The file as it was added. `None` until a PSF Studio picture is
   * copied.
   */
  file?: FinishedPictureFile;
  /**
   * The PSF Studio picture it is a copy of.
   */
  studio?: FinishedPictureOfStudio;
  /**
   * When this file was added, in Unix seconds.
   */
  added_at: number;
  added_by: string;
  image?: FinishedPictureImage;
  /**
   * Its place on the sky, on the pixels of `image`.
   */
  place?: FinishedPicturePlace;
  /**
   * Why the last search did not find its place.
   */
  problem?: string;
  job?: FinishedPictureJob;
};

/**
 * A PSF Studio picture of a project, to copy as it is now.
 */
export type AddStudioPictureRequest = {
  catalog: string;
  project_id: number;
  document_id: string;
  /**
   * The finished picture that this one replaces.
   */
  replaces?: FinishedPictureId;
};

/**
 * A new name for a picture.
 */
export type RenameFinishedPictureRequest = {
  name: string;
};

/**
 * Where a person put a picture, on the pixels of the image they saw.
 */
export type PlaceByHandRequest = {
  wcs: SkyTanWcs;
  width: number;
  height: number;
};
