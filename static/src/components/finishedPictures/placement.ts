import type { SkyTanWcs } from '../../api/types';
import { tanPixelToSky, wrap180, wrap360, type LonLat } from '../../utils/skyProjection';

const DEG = Math.PI / 180;

/** A picture's place as a person sets it. */
export interface Placement {
  /** Where the picture's middle is, in ICRS degrees. */
  ra: number;
  dec: number;
  /** How much sky the picture's width covers, in degrees. */
  width: number;
  /** How far the picture is turned clockwise from north up, in degrees. */
  turn: number;
  mirrored: boolean;
}

export interface Size {
  width: number;
  height: number;
}

/** Degrees east and north of `center`, on the plane that touches the sky
 *  there. Null for the other half of the sky. */
export function skyToTan(center: LonLat, [ra, dec]: LonLat): [number, number] | null {
  const dRa = wrap180(ra - center[0]) * DEG;
  const [sin0, cos0] = [Math.sin(center[1] * DEG), Math.cos(center[1] * DEG)];
  const [sin, cos] = [Math.sin(dec * DEG), Math.cos(dec * DEG)];
  const depth = sin0 * sin + cos0 * cos * Math.cos(dRa);
  if (depth <= 0.05) return null;
  return [(cos * Math.sin(dRa)) / depth / DEG, (cos0 * sin - sin0 * cos * Math.cos(dRa)) / depth / DEG];
}

/** The place on the sky a number of degrees east and north of `center`. */
export function tanToSky(center: LonLat, east: number, north: number): LonLat {
  return tanPixelToSky(
    { crpix1: 0, crpix2: 0, crval1: center[0], crval2: center[1], cd11: 1, cd12: 0, cd21: 0, cd22: 1 },
    east,
    north,
  );
}

export function wcsOf(place: Placement, size: Size): SkyTanWcs {
  const scale = place.width / size.width;
  const across = place.mirrored ? -scale : scale;
  const [cos, sin] = [Math.cos(place.turn * DEG), Math.sin(place.turn * DEG)];
  return {
    crpix1: (size.width - 1) / 2,
    crpix2: (size.height - 1) / 2,
    crval1: wrap360(place.ra),
    crval2: Math.max(-90, Math.min(90, place.dec)),
    cd11: -across * cos,
    cd12: scale * sin,
    cd21: -across * sin,
    cd22: -scale * cos,
  };
}

/** The place that `wcs` gives a picture, about the picture's middle. */
export function placementOf(wcs: SkyTanWcs, size: Size): Placement {
  const [x, y] = [(size.width - 1) / 2, (size.height - 1) / 2];
  const center = tanPixelToSky(wcs, x, y);
  // North is measured at the picture's middle, which the reference point of
  // a solved picture may be far from.
  const up = skyToTan(center, tanPixelToSky(wcs, x, y - 1)) ?? [0, 1];
  const determinant = wcs.cd11 * wcs.cd22 - wcs.cd12 * wcs.cd21;
  return {
    ra: center[0],
    dec: center[1],
    width: Math.sqrt(Math.abs(determinant)) * size.width,
    turn: Math.atan2(-up[0], up[1]) / DEG,
    mirrored: determinant < 0,
  };
}
