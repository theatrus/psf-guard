/** One map as shades of gray: the cells' values, and the value drawn white. */
export interface ShadedMap {
  width: number;
  height: number;
  /** One value for each cell: the mean of the cell's channels. */
  values: Float32Array;
  lowest: number;
  highest: number;
  /** The value drawn white. Cells at or above it are white. */
  white: number;
}

/**
 * A map's cells as one value each, with the value to draw white.
 * `whiteShare` is the share of cells at or below white: 1 draws only the
 * highest cell white, and less keeps a few bright cells from leaving the
 * rest black.
 */
export function shadeMap(
  values: number[],
  width: number,
  height: number,
  channels: number,
  whiteShare = 1
): ShadedMap {
  const cells = new Float32Array(width * height);
  let lowest = Infinity;
  let highest = 0;
  for (let cell = 0; cell < cells.length; cell += 1) {
    let sum = 0;
    for (let channel = 0; channel < channels; channel += 1) sum += values[cell * channels + channel] ?? 0;
    const value = sum / channels;
    cells[cell] = value;
    lowest = Math.min(lowest, value);
    highest = Math.max(highest, value);
  }
  let white = highest;
  if (whiteShare < 1 && cells.length > 0) {
    const sorted = Float32Array.from(cells).sort();
    const at = Math.min(sorted.length - 1, Math.floor(whiteShare * sorted.length));
    if (sorted[at] > 0) white = sorted[at];
  }
  return { width, height, values: cells, lowest: Number.isFinite(lowest) ? lowest : 0, highest, white };
}
