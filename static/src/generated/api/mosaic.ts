// Generated from the server's Rust types by crates/guard/server/src/tests/api_types.rs.
// Do not edit: change the Rust type, then run
//   PSF_GUARD_WRITE_API_TYPES=1 cargo test -p psf-guard --lib api_types

/**
 * A TAN projection on a zero-based pixel grid, CD matrix in degrees per pixel.
 */
export type SkyTanWcs = {
  crpix1: number;
  crpix2: number;
  crval1: number;
  crval2: number;
  cd11: number;
  cd12: number;
  cd21: number;
  cd22: number;
};

/**
 * The latest stack preview of a target, to draw inside its field.
 */
export type SkyPreview = {
  /**
   * Same-origin URL of the preview PNG.
   */
  url: string;
  /**
   * The pixel grid the preview covers, in the stack's output orientation.
   */
  width: number;
  height: number;
  /**
   * `color` or `mono`.
   */
  kind: 'color' | 'mono';
  filter?: string;
  /**
   * Which stack this is, the same across rebuilds: `color:<composition>`
   * or `mono:<filter>`.
   */
  key: string;
  /**
   * The composition (`RGB`, `SHO`) or the filter, as the picker names it.
   */
  label: string;
  /**
   * A TAN solution for that grid, composed from the reference frame's
   * plate solution and the stack's orientation, when the cache has one.
   */
  wcs?: SkyTanWcs;
};

/**
 * Where a mosaic's panel layout came from.
 */
export type MosaicSource = "director" | "inferred";

export type MosaicPanel = {
  target_id: number;
  target_name: string;
  /**
   * Director's panel id (`r{row}c{column}` for a grid's panel, `p{n}`
   * for one placed since), or `r{row}c{column}` for an inferred grid.
   */
  panel_id: string;
  /**
   * What the target's name calls the panel, when the mosaic's targets
   * share a name and each adds its own (`Core` for `M31 Core`): the name
   * the planner gave the panel, or the one typed in Target Scheduler.
   * Left out when the names say nothing, or only the panel's id.
   */
  panel_name?: string;
  /**
   * One-based, row 1 at the top and column 1 at the left. For panels
   * that form no full grid, the sparse grid their targets fall on.
   */
  row: number;
  column: number;
  preview?: SkyPreview;
};

export type ProjectMosaic = {
  project_id: number;
  name: string;
  source: MosaicSource;
  rows: number;
  columns: number;
  /**
   * Row by row from the top, left to right.
   */
  panels: Array<MosaicPanel>;
};

export type ProjectMosaicResponse = {
  /**
   * `None` when the project is not a mosaic.
   */
  mosaic: ProjectMosaic | null;
};
