import { describe, expect, it } from 'vitest';
import type { PixelBox } from '../skyImages';
import { boxOf, placeRigLabels } from '../rigLabels';

const view: PixelBox = { left: 0, top: 0, right: 1000, bottom: 540 };
const rig = (id: string, x = 500, y = 270) => ({ id, text: 'Refractor', at: { x, y } });
const box = (x: number, y: number, width: number, height: number): PixelBox => ({
  left: x - width / 2,
  right: x + width / 2,
  top: y - height / 2,
  bottom: y + height / 2,
});
const at = (images: PixelBox[], rigs = [rig('a')], within = view, pixel = 1) => {
  const places = placeRigLabels(rigs, images, within, pixel);
  return rigs.map(({ id }) => places.get(id));
};

describe('placing the names of live rigs', () => {
  it('puts the name beside the marker when no image is there', () => {
    const [place] = at([]);
    expect(place!.x).toBeGreaterThan(500);
    expect(Math.abs(place!.y - 270)).toBeLessThan(15);
  });

  it('ignores images too small to make out', () => {
    expect(at([box(500, 270, 20, 20)])).toEqual(at([]));
  });

  it('puts the name above the image the rig points at', () => {
    const [place] = at([box(500, 270, 300, 200)]);
    expect(place!.x).toBe(500);
    expect(place!.y).toBeLessThan(170);
    expect(place!.y).toBeGreaterThan(150);
  });

  it('passes the neighbouring panels of a mosaic too', () => {
    const [place] = at([box(500, 270, 200, 100), box(500, 172, 200, 100), box(500, 368, 200, 100)]);
    expect(place!.x > 600 || place!.y < 122).toBe(true);
  });

  it('uses a side when the image is as tall as the view', () => {
    const [place] = at([box(500, 270, 400, 600)]);
    expect(place!.x).toBeGreaterThan(700);
  });

  it('puts the name along the bottom edge when images fill the view', () => {
    const [first, second] = at([box(500, 270, 2000, 2000)], [rig('a'), rig('b')]);
    expect(first!.y).toBeGreaterThan(520);
    expect(first!.y).toBeLessThan(540);
    expect(first!.y - second!.y).toBeGreaterThanOrEqual(15);
  });

  it('keeps the names of two rigs on one target apart', () => {
    for (const images of [[], [box(500, 270, 300, 200)]]) {
      const [first, second] = at(images, [rig('a'), rig('b')]);
      expect(Math.abs(first!.y - second!.y) >= 15 || Math.abs(first!.x - second!.x) >= 61).toBe(true);
    }
  });

  it('keeps the same distances on screen at any zoom', () => {
    const zoomed: PixelBox = { left: 450, top: 243, right: 550, bottom: 297 };
    const [place] = at([box(500, 270, 30, 20)], [rig('a')], zoomed, 0.1);
    const [whole] = at([box(500, 270, 300, 200)]);
    expect((270 - place!.y) * 10).toBeCloseTo(270 - whole!.y);
  });

  it('leaves out the name of a rig outside the view', () => {
    expect(at([], [rig('a', 1200)])).toEqual([undefined]);
  });

  it('finds the box around points', () => {
    expect(boxOf([{ x: 1, y: 5 }, { x: 3, y: 2 }])).toEqual({ left: 1, top: 2, right: 3, bottom: 5 });
    expect(boxOf([])).toBeNull();
  });
});
