/** Which stack is on top where several cover the same place on the Sky. */
import type { MapPoint } from './skyImages';

interface Keyed {
  item: { target: { key: string } };
}

interface PlacedStack extends Keyed {
  at: MapPoint;
  outline: MapPoint[];
}

/** Whether `at` is inside a closed outline of any shape. */
export function insideOutline(outline: MapPoint[], at: MapPoint): boolean {
  let inside = false;
  outline.forEach((from, index) => {
    const to = outline[(index + 1) % outline.length];
    if (from.y > at.y === to.y > at.y) return;
    if (at.x < from.x + ((at.y - from.y) / (to.y - from.y)) * (to.x - from.x)) inside = !inside;
  });
  return inside;
}

/** The stacks that lie over each other where the viewer looks: at the middle
 *  of the view, or else at the middle of the nearest stack. Empty when fewer
 *  than two do. Keeps the order of `stacks`. */
export function overlappingStacks<T extends PlacedStack>(stacks: T[], middle: MapPoint): T[] {
  const over = (at: MapPoint) => stacks.filter(({ outline }) => insideOutline(outline, at));
  const distance = ({ at }: T) => Math.hypot(at.x - middle.x, at.y - middle.y);
  let group = over(middle);
  if (group.length === 0 && stacks.length > 0) {
    group = over(stacks.reduce((nearest, stack) => (distance(stack) < distance(nearest) ? stack : nearest)).at);
  }
  return group.length > 1 ? group : [];
}

/** `raised` with `key` moved to the end, which is the top. */
export const raiseStack = (raised: string[], key: string): string[] => [...raised.filter((other) => other !== key), key];

/** The entries in drawing order: the raised ones last, the newest on top. */
export function inDrawingOrder<T extends Keyed>(entries: T[], raised: string[]): T[] {
  if (raised.length === 0) return entries;
  const rank = new Map(raised.map((key, index) => [key, index]));
  const rankOf = ({ item }: T) => rank.get(item.target.key) ?? -1;
  return [...entries].sort((a, b) => rankOf(a) - rankOf(b));
}
