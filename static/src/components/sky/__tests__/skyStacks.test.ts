import { describe, expect, it } from 'vitest';
import { inDrawingOrder, insideOutline, overlappingStacks, raiseStack } from '../skyStacks';

const square = (key: string, x: number, y: number, half = 10) => ({
  item: { target: { key } },
  at: { x, y },
  outline: [
    { x: x - half, y: y - half },
    { x: x + half, y: y - half },
    { x: x + half, y: y + half },
    { x: x - half, y: y + half },
  ],
});
const keys = (entries: Array<{ item: { target: { key: string } } }>) => entries.map(({ item }) => item.target.key);

describe('stacks over stacks', () => {
  it('tells what is inside an outline', () => {
    const { outline } = square('a', 0, 0);
    expect(insideOutline(outline, { x: 3, y: -4 })).toBe(true);
    expect(insideOutline(outline, { x: 11, y: 0 })).toBe(false);
    expect(insideOutline([], { x: 0, y: 0 })).toBe(false);
  });

  it('lists the stacks over the middle of the view, in their own order', () => {
    const stacks = [square('a', 0, 0), square('far', 100, 0), square('b', 5, 5)];
    expect(keys(overlappingStacks(stacks, { x: 2, y: 2 }))).toEqual(['a', 'b']);
  });

  it('uses the nearest stack when none is in the middle', () => {
    const stacks = [square('a', 30, 0), square('b', 35, 0), square('far', 100, 0)];
    expect(keys(overlappingStacks(stacks, { x: 0, y: 0 }))).toEqual(['a', 'b']);
  });

  it('lists nothing where only one stack is', () => {
    expect(overlappingStacks([square('a', 0, 0), square('b', 100, 0)], { x: 0, y: 0 })).toEqual([]);
    expect(overlappingStacks([], { x: 0, y: 0 })).toEqual([]);
  });

  it('draws the last raised stack on top and leaves the rest in order', () => {
    const stacks = [square('a', 0, 0), square('b', 0, 0), square('c', 0, 0)];
    expect(keys(inDrawingOrder(stacks, []))).toEqual(['a', 'b', 'c']);
    const once = raiseStack([], 'a');
    expect(keys(inDrawingOrder(stacks, once))).toEqual(['b', 'c', 'a']);
    const twice = raiseStack(once, 'b');
    expect(keys(inDrawingOrder(stacks, twice))).toEqual(['c', 'a', 'b']);
    expect(raiseStack(twice, 'a')).toEqual(['b', 'a']);
  });
});
