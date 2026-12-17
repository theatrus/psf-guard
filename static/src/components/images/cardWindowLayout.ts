/** How many cards Images shows at once before it draws only the cards near
 *  the visible part of the page. Fewer cards are all drawn, as before. */
export const WINDOWED_CARD_THRESHOLD = 2000;

/** Rows of cards in one block, the unit that is drawn or left out. */
export const ROWS_PER_BLOCK = 6;

/** How far above and below the visible part of the page blocks are drawn,
 *  so cards are ready before they scroll into view. */
export const DRAW_MARGIN_PX = 1600;

/** A block's height before any block of the group has been measured. */
export const ESTIMATED_ROW_PX = 260;

/** The scrolling region a view's cards live in. */
export const SCROLLER = '.app-main';

/** The number of columns a grid lays out, or null when it cannot be read. */
export function gridColumnCount(grid: HTMLElement): number | null {
  const template = getComputedStyle(grid).gridTemplateColumns;
  if (!template || template === 'none' || template.includes('(')) return null;
  const count = template.trim().split(/\s+/).length;
  return count > 0 ? count : null;
}

/** The blocks of `count` cards, `size` cards each; the last may be short. */
export function cardBlocks(count: number, size: number): Array<{ start: number; end: number }> {
  const blocks: Array<{ start: number; end: number }> = [];
  for (let start = 0; start < count; start += size) {
    blocks.push({ start, end: Math.min(count, start + size) });
  }
  return blocks;
}
