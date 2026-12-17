import { useCallback, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type ReactNode } from 'react';
import {
  DRAW_MARGIN_PX,
  ESTIMATED_ROW_PX,
  ROWS_PER_BLOCK,
  SCROLLER,
  cardBlocks,
  gridColumnCount,
} from './cardWindowLayout';

interface CardWindowProps {
  /** Cards in the group. */
  count: number;
  /** The index in the group of a card that is always drawn, such as the
   *  cursor's card; null when the cursor is in another group. */
  keep: number | null;
  /** Draws the card at an index in the group. */
  renderCard: (index: number) => ReactNode;
  className: string;
  style?: CSSProperties;
}

/**
 * A group's grid of cards that draws only the blocks of rows within
 * DRAW_MARGIN_PX of the visible part of the page. Every other block keeps
 * its height with no cards in it, so the page scrolls as if every card
 * were drawn. A block keeps the height it had when it was last drawn; one
 * never drawn takes the height of the group's drawn blocks. The block that
 * holds `keep` and the blocks on each side of it are always drawn, so the
 * arrow keys find the card above and below the cursor.
 */
export default function CardWindow({ count, keep, renderCard, className, style }: CardWindowProps) {
  const gridRef = useRef<HTMLDivElement>(null);
  const [columns, setColumns] = useState<number | null>(null);
  const [near, setNear] = useState<ReadonlySet<number>>(() => new Set([0]));
  const heights = useRef(new Map<number, number>());
  const [rowHeight, setRowHeight] = useState<number | null>(null);

  // Until the column count is known, and where it cannot be read, every
  // card is drawn as one block.
  const size = columns === null ? Math.max(count, 1) : columns * ROWS_PER_BLOCK;
  const blocks = useMemo(() => cardBlocks(count, size), [count, size]);
  const keepBlock = keep === null ? null : Math.floor(keep / size);

  // The grid's column count, read again whenever the grid resizes. A new
  // count lays the blocks out again, so the measured heights no longer fit.
  useLayoutEffect(() => {
    const grid = gridRef.current;
    if (!grid) return;
    const read = () => {
      const next = gridColumnCount(grid);
      setColumns((previous) => {
        if (previous !== next) heights.current.clear();
        return next;
      });
    };
    read();
    if (typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(read);
    observer.observe(grid);
    return () => observer.disconnect();
  }, []);

  // Which blocks are near the visible part of the page.
  useLayoutEffect(() => {
    const grid = gridRef.current;
    if (!grid || typeof IntersectionObserver === 'undefined') return;
    const root = grid.closest<HTMLElement>(SCROLLER);
    const observer = new IntersectionObserver((entries) => {
      setNear((previous) => {
        const next = new Set(previous);
        for (const entry of entries) {
          const block = Number((entry.target as HTMLElement).dataset.block);
          if (entry.isIntersecting) next.add(block);
          else next.delete(block);
        }
        return next.size === previous.size && [...next].every((block) => previous.has(block)) ? previous : next;
      });
    }, { root, rootMargin: `${DRAW_MARGIN_PX}px 0px` });
    for (const element of Array.from(grid.children)) observer.observe(element);
    return () => observer.disconnect();
  }, [blocks]);

  const drawn = useCallback((block: number) =>
    near.has(block) || (keepBlock !== null && Math.abs(block - keepBlock) <= 1), [near, keepBlock]);

  // Each drawn block's height, kept for when it is left out. A block grows
  // as its previews load, so its height is read again on every resize.
  useLayoutEffect(() => {
    const grid = gridRef.current;
    if (!grid) return;
    const drawnBlocks = (Array.from(grid.children) as HTMLElement[])
      .filter((element) => element.dataset.drawn === 'true');
    const record = (element: Element) => {
      const block = Number((element as HTMLElement).dataset.block);
      const height = element.getBoundingClientRect().height;
      if (height <= 0) return;
      heights.current.set(block, height);
      const { start, end } = blocks[block] ?? { start: 0, end: 0 };
      if (columns !== null && end - start === columns * ROWS_PER_BLOCK) {
        setRowHeight((previous) => previous ?? height / ROWS_PER_BLOCK);
      }
    };
    drawnBlocks.forEach(record);
    if (typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver((entries) => entries.forEach((entry) => record(entry.target)));
    drawnBlocks.forEach((element) => observer.observe(element));
    return () => observer.disconnect();
  }, [blocks, columns, near, keepBlock]);

  const heightOf = (block: number) => {
    const measured = heights.current.get(block);
    if (measured !== undefined) return measured;
    const { start, end } = blocks[block];
    const rows = Math.ceil((end - start) / (columns ?? 1));
    return rows * (rowHeight ?? ESTIMATED_ROW_PX);
  };

  return (
    <div ref={gridRef} className={className} style={style} data-windowed="true">
      {blocks.map(({ start, end }, block) => {
        const isDrawn = drawn(block);
        return (
          <div
            key={`${size}:${block}`}
            className="card-window-block"
            data-block={block}
            data-drawn={isDrawn ? 'true' : 'false'}
            style={isDrawn ? undefined : { height: heightOf(block) }}
          >
            {isDrawn && Array.from({ length: end - start }, (_, offset) => renderCard(start + offset))}
          </div>
        );
      })}
    </div>
  );
}
