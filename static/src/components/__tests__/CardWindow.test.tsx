import { act, render } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import CardWindow from '../CardWindow';
import { cardBlocks, gridColumnCount } from '../cardWindowLayout';

type Callback = (entries: Array<{ target: Element; isIntersecting: boolean }>) => void;

let observed: { callback: Callback; targets: Element[] } | null = null;

class FakeIntersectionObserver {
  constructor(callback: Callback) {
    observed = { callback, targets: [] };
  }
  observe(target: Element) { observed?.targets.push(target); }
  disconnect() {}
  unobserve() {}
  takeRecords() { return []; }
}

function show(blocks: Record<number, boolean>) {
  const targets = observed!.targets;
  act(() => observed!.callback(Object.entries(blocks).map(([block, isIntersecting]) => ({
    target: targets.find((target) => (target as HTMLElement).dataset.block === block)!,
    isIntersecting,
  }))));
}

function drawnCards(container: HTMLElement): number[] {
  return Array.from(container.querySelectorAll<HTMLElement>('[data-card]')).map((card) => Number(card.dataset.card));
}

function drawnBlocks(container: HTMLElement): number[] {
  return Array.from(container.querySelectorAll<HTMLElement>('[data-drawn="true"]'))
    .map((block) => Number(block.dataset.block));
}

const renderCard = (index: number) => <div key={index} data-card={index}>{index}</div>;

describe('CardWindow', () => {
  beforeEach(() => {
    observed = null;
    vi.stubGlobal('IntersectionObserver', FakeIntersectionObserver);
  });
  afterEach(() => vi.unstubAllGlobals());

  it('draws the blocks near the visible part of the page and keeps the rest as empty blocks', () => {
    // Three columns: six rows of three cards make a block of 18.
    const { container } = render(
      <CardWindow className="grid" style={{ gridTemplateColumns: '100px 100px 100px' }}
        count={100} keep={null} renderCard={renderCard} />,
    );
    expect(container.querySelectorAll('.card-window-block')).toHaveLength(6);
    expect(drawnBlocks(container)).toEqual([0]);
    expect(drawnCards(container)).toEqual(Array.from({ length: 18 }, (_, index) => index));

    show({ 0: false, 4: true, 5: true });
    expect(drawnBlocks(container)).toEqual([4, 5]);
    expect(drawnCards(container)[0]).toBe(72);
    expect(drawnCards(container).at(-1)).toBe(99);
    // A block left out keeps a height, so the page does not shrink.
    const empty = container.querySelector<HTMLElement>('[data-block="0"]')!;
    expect(empty.style.height).not.toBe('');
  });

  it("always draws the cursor card's block and the blocks on each side of it", () => {
    const { container } = render(
      <CardWindow className="grid" style={{ gridTemplateColumns: '100px 100px 100px' }}
        count={100} keep={60} renderCard={renderCard} />,
    );
    show({ 0: false });
    expect(drawnBlocks(container)).toEqual([2, 3, 4]);
    expect(drawnCards(container)).toContain(60);
  });

  it('draws every card when the column count cannot be read', () => {
    const { container } = render(
      <CardWindow className="grid" style={{ gridTemplateColumns: 'repeat(auto-fill, minmax(200px, 1fr))' }}
        count={40} keep={null} renderCard={renderCard} />,
    );
    expect(drawnCards(container)).toHaveLength(40);
  });
});

describe('Card window layout', () => {
  it('splits cards into blocks with a short last block', () => {
    expect(cardBlocks(40, 18)).toEqual([{ start: 0, end: 18 }, { start: 18, end: 36 }, { start: 36, end: 40 }]);
    expect(cardBlocks(0, 18)).toEqual([]);
  });

  it("reads a grid's column count from its laid-out columns", () => {
    const grid = document.createElement('div');
    grid.style.gridTemplateColumns = '120px 120px 120px 120px';
    document.body.append(grid);
    expect(gridColumnCount(grid)).toBe(4);
    grid.style.gridTemplateColumns = 'repeat(auto-fill, minmax(200px, 1fr))';
    expect(gridColumnCount(grid)).toBeNull();
    grid.remove();
  });
});
