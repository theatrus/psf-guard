/** Where images are drawn on a map of the sky. */
import type { SkyTanWcs, SkyTarget } from '../../api/types';
import { footprintOutline, tanPixelToSky, type LonLat } from '../../utils/skyProjection';

export interface MapPoint {
  x: number;
  y: number;
}

/** Puts a place on the sky on the map. Null where the map does not show it. */
export type ToMap = (place: LonLat) => MapPoint | null;

/** The four sky corners of a target's image, image top-left first, clockwise. */
export function previewCorners(target: SkyTarget): LonLat[] | null {
  const preview = target.preview;
  if (!preview || target.ra_deg == null || target.dec_deg == null) return null;
  if (preview.wcs) {
    const { width: w, height: h } = preview;
    return [
      tanPixelToSky(preview.wcs, 0, 0),
      tanPixelToSky(preview.wcs, w, 0),
      tanPixelToSky(preview.wcs, w, h),
      tanPixelToSky(preview.wcs, 0, h),
    ];
  }
  if (!target.footprint) return null;
  // North up, east left, turned by the planned rotation: image left is east.
  const corners = footprintOutline(target.ra_deg, target.dec_deg, { ...target.footprint, vertices: null }, 1);
  // footprintOutline's rectangle starts at (west, south) and runs (east, south), (east, north), (west, north).
  const [ws, es, en, wn] = corners;
  return [en, wn, ws, es];
}

/** A part of an image, in its pixels. */
export interface PixelBox {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

/** SVG matrix that draws an image so that the corners of `box` land on
 *  `corners`: top left first, clockwise. It is fitted to three of them. */
export function matrixOf(corners: MapPoint[], { left, top, right, bottom }: PixelBox): string | null {
  const [p0, p1, , p3] = corners;
  const [ax, ay] = [(p1.x - p0.x) / (right - left), (p1.y - p0.y) / (right - left)];
  const [bx, by] = [(p3.x - p0.x) / (bottom - top), (p3.y - p0.y) / (bottom - top)];
  const numbers = [ax, ay, bx, by, p0.x - ax * left - bx * top, p0.y - ay * left - by * top];
  return numbers.every(Number.isFinite) ? `matrix(${numbers.join(' ')})` : null;
}

/** The places on the map, or null when the map does not show them all or
 *  they are more than `widest` apart, as across the map's seam. */
export function onMap(places: LonLat[], toMap: ToMap, widest: number): MapPoint[] | null {
  const points: MapPoint[] = [];
  for (const place of places) {
    const point = toMap(place);
    if (!point || (points[0] && Math.abs(point.x - points[0].x) > widest)) return null;
    points.push(point);
  }
  return points;
}

/** One part of a picture: where to draw the whole image, and the outline to
 *  cut it to. */
export interface PicturePart {
  matrix: string;
  points: MapPoint[];
}

/** The most sky one part covers. A map bends a wider part too much to draw
 *  it as a parallelogram. */
const PART_DEG = 1;
const MAX_PARTS = 8;
/** How much of itself a part adds on each side, so no gap shows between two. */
const OVERLAP = 0.01;

/**
 * A placed picture as parts that follow the map's bend. Null when the map
 * does not show all of it, or when a part would stretch over more than
 * `widest` of the map.
 */
export function pictureParts(wcs: SkyTanWcs, width: number, height: number, toMap: ToMap, widest: number): PicturePart[] | null {
  const scale = Math.sqrt(Math.abs(wcs.cd11 * wcs.cd22 - wcs.cd12 * wcs.cd21));
  const count = (pixels: number) => Math.max(1, Math.min(MAX_PARTS, Math.ceil((pixels * scale) / PART_DEG)));
  const [columns, rows] = [count(width), count(height)];
  const parts: PicturePart[] = [];
  for (let row = 0; row < rows; row += 1) {
    for (let column = 0; column < columns; column += 1) {
      const more = { x: columns > 1 ? OVERLAP : 0, y: rows > 1 ? OVERLAP : 0 };
      const box = {
        left: Math.max(0, (column - more.x) / columns) * width,
        right: Math.min(1, (column + 1 + more.x) / columns) * width,
        top: Math.max(0, (row - more.y) / rows) * height,
        bottom: Math.min(1, (row + 1 + more.y) / rows) * height,
      };
      // The sky position is that of a pixel's middle, half a pixel in.
      const at = (x: number, y: number) => tanPixelToSky(wcs, x - 0.5, y - 0.5);
      const corners = [at(box.left, box.top), at(box.right, box.top), at(box.right, box.bottom), at(box.left, box.bottom)];
      const points = onMap(corners, toMap, widest);
      const matrix = points && matrixOf(points, box);
      if (!matrix) return null;
      parts.push({ matrix, points });
    }
  }
  return parts;
}

export const outlinePath = (points: MapPoint[]) => `M${points.map((point) => `${point.x} ${point.y}`).join('L')}Z`;
