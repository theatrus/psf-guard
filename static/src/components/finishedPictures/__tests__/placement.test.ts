import { describe, expect, it } from 'vitest';
import { tanPixelToSky, wrap180 } from '../../../utils/skyProjection';
import { placementOf, skyToTan, tanToSky, wcsOf } from '../placement';

const size = { width: 1201, height: 801 };

describe('placing a picture by hand', () => {
  it('puts north up and east left when it is not turned', () => {
    const wcs = wcsOf({ ra: 40, dec: 60, width: 2, turn: 0, mirrored: false }, size);
    const [left] = tanPixelToSky(wcs, 0, 400);
    const [, top] = tanPixelToSky(wcs, 600, 0);
    expect(wrap180(left - 40)).toBeGreaterThan(0);
    expect(top).toBeGreaterThan(60);
  });

  it('turns clockwise: its top goes west', () => {
    const wcs = wcsOf({ ra: 40, dec: 0, width: 2, turn: 90, mirrored: false }, size);
    const [top] = tanPixelToSky(wcs, 600, 0);
    expect(wrap180(top - 40)).toBeLessThan(-0.6);
  });

  it('puts east right when it is mirrored', () => {
    const wcs = wcsOf({ ra: 40, dec: 60, width: 2, turn: 0, mirrored: true }, size);
    const [right] = tanPixelToSky(wcs, 1200, 400);
    expect(wrap180(right - 40)).toBeGreaterThan(0);
  });

  it.each([
    { ra: 359.9, dec: 62, width: 5, turn: 33, mirrored: false },
    { ra: 0.1, dec: -20, width: 0.4, turn: -120, mirrored: true },
  ])('reads a saved place back: %o', (place) => {
    const read = placementOf(wcsOf(place, size), size);
    expect(wrap180(read.ra - place.ra)).toBeCloseTo(0, 6);
    expect(read.dec).toBeCloseTo(place.dec, 6);
    expect(read.width).toBeCloseTo(place.width, 6);
    expect(read.turn).toBeCloseTo(place.turn, 3);
    expect(read.mirrored).toBe(place.mirrored);
  });

  it('goes to the plane and back, and has no place for the far half of the sky', () => {
    const point = skyToTan([10, 70], [12, 71])!;
    const [ra, dec] = tanToSky([10, 70], ...point);
    expect(ra).toBeCloseTo(12, 6);
    expect(dec).toBeCloseTo(71, 6);
    expect(skyToTan([10, 70], [190, -70])).toBeNull();
  });
});
