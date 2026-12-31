/** Where the names of live rigs go, so that they do not cover the images. */
import type { MapPoint, PixelBox } from './skyImages';

/** Sizes in screen pixels; the map scales them with the zoom. */
export const RIG_LABEL_FONT = 12;
/** From the middle of a rig's marker to the end of its arms. */
const MARKER = 15;
/** Wide enough for an average character at the label's font size. */
const CHARACTER = 6.8;
const ASCENT = 11;
const DESCENT = 4;
/** Clear space between a label and what it avoids. */
const GAP = 5;
/** An image smaller than this is too small to make out, so labels ignore it. */
const SMALLEST_IMAGE = 24;

export interface RigToLabel {
  id: string;
  text: string;
  at: MapPoint;
}

/** The middle of the label's baseline, in map units. */
export type RigLabelPlaces = Map<string, MapPoint>;

/** How much farther than another side a side may be and still be chosen. A
 *  label then stays on its side while the map turns by a small amount. */
const SIDES = [
  { side: 'above', weight: 1 },
  { side: 'below', weight: 1.25 },
  { side: 'right', weight: 1.5 },
  { side: 'left', weight: 1.75 },
] as const;
type Side = (typeof SIDES)[number]['side'];

const overlaps = (a: PixelBox, b: PixelBox) => a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top;
const contains = (outer: PixelBox, inner: PixelBox) =>
  inner.left >= outer.left && inner.right <= outer.right && inner.top >= outer.top && inner.bottom <= outer.bottom;
const around = ({ x, y }: MapPoint, across: number, down: number): PixelBox => ({
  left: x - across,
  right: x + across,
  top: y - down,
  bottom: y + down,
});

/** The box around some points, or null when there are none. */
export function boxOf(points: MapPoint[]): PixelBox | null {
  if (points.length === 0) return null;
  const [xs, ys] = [points.map((point) => point.x), points.map((point) => point.y)];
  return { left: Math.min(...xs), right: Math.max(...xs), top: Math.min(...ys), bottom: Math.max(...ys) };
}

/** Places the name of each rig that is in `view`. A name goes next to its
 *  marker when nothing is there. Otherwise it goes to the nearest free place
 *  above, below, right or left of the images and the other names. When the
 *  images fill the view, it goes along the bottom edge. `pixel` is the size
 *  of a screen pixel in map units. */
export function placeRigLabels(rigs: RigToLabel[], images: PixelBox[], view: PixelBox, pixel: number): RigLabelPlaces {
  const places: RigLabelPlaces = new Map();
  const shown = rigs.filter(
    ({ at }) => at.x >= view.left && at.x <= view.right && at.y >= view.top && at.y <= view.bottom
  );
  const smallest = SMALLEST_IMAGE * pixel;
  const markers = shown.map(({ at }) => around(at, MARKER * pixel, MARKER * pixel));
  const taken = images.filter(
    (box) => box.right - box.left >= smallest && box.bottom - box.top >= smallest && overlaps(box, view)
  );
  taken.push(...markers);
  const names: PixelBox[] = [];
  const gap = GAP * pixel;
  const down = ((ASCENT + DESCENT) / 2) * pixel;

  for (const { id, text, at } of shown) {
    const across = (text.length * CHARACTER * pixel) / 2;
    const blockers = [...taken, ...names];
    const free = (middle: MapPoint) => {
      const box = around(middle, across, down);
      return contains(view, box) && !blockers.some((blocker) => overlaps(blocker, box));
    };

    const beside = { x: at.x + (MARKER + 2) * pixel + across, y: at.y - (MARKER - 1) * pixel };
    let middle: MapPoint | null = free(beside) ? beside : null;
    if (!middle) {
      let best = Infinity;
      for (const { side, weight } of SIDES) {
        const place = pushOut(side, at, across, down, gap, blockers);
        const cost = weight * Math.hypot(place.x - at.x, place.y - at.y);
        if (cost < best && contains(view, around(place, across, down))) {
          best = cost;
          middle = place;
        }
      }
    }
    if (!middle) {
      // The images fill the view. Keep clear of the other names, at least.
      const x = Math.min(Math.max(at.x, view.left + across + gap), Math.max(view.right - across - gap, view.left + across + gap));
      middle = { x, y: view.bottom - down - gap };
      for (let hit = hitBy(names, middle, across, down); hit; hit = hitBy(names, middle, across, down)) {
        middle = { x, y: hit.top - down - gap };
      }
    }
    names.push(around(middle, across, down));
    places.set(id, { x: middle.x, y: middle.y + ((ASCENT - DESCENT) / 2) * pixel });
  }
  return places;
}

function hitBy(blockers: PixelBox[], middle: MapPoint, across: number, down: number): PixelBox | undefined {
  const box = around(middle, across, down);
  return blockers.find((blocker) => overlaps(blocker, box));
}

/** Moves a label away from `at` until it is past everything in its way. Each
 *  move passes one blocker for good, so it ends. */
function pushOut(side: Side, at: MapPoint, across: number, down: number, gap: number, blockers: PixelBox[]): MapPoint {
  let middle = at;
  for (let hit = hitBy(blockers, middle, across, down); hit; hit = hitBy(blockers, middle, across, down)) {
    if (side === 'above') middle = { x: at.x, y: hit.top - down - gap };
    else if (side === 'below') middle = { x: at.x, y: hit.bottom + down + gap };
    else if (side === 'right') middle = { x: hit.right + across + gap, y: at.y };
    else middle = { x: hit.left - across - gap, y: at.y };
  }
  return middle;
}
