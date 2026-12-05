import type { CSSProperties } from 'react';
import type { Size } from './imagePointer';

/** A rectangle in pixels, from the top left. */
export interface Region {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** A frame's size and the part of it the viewer draws. */
export interface FrameArea {
  width: number;
  height: number;
  /** The optical area when the frame's rig hides overscan in the viewer. */
  visible?: Region;
}

/** How far a bitmap's shape may differ from the frame's and still be the frame. */
const ASPECT_TOLERANCE = 0.02;

/**
 * The part of `bitmap` to draw, in the bitmap's pixels: the frame's
 * visible area scaled to the bitmap, which may be a reduced preview. Null
 * draws the whole bitmap: when the frame has no visible area, or when the
 * bitmap is not the frame's shape (a copy on another grid).
 */
export function bitmapWindow(frame: FrameArea | null | undefined, bitmap: Size): Region | null {
  const visible = frame?.visible;
  if (!frame || !visible || frame.width <= 0 || frame.height <= 0) return null;
  if (bitmap.width <= 0 || bitmap.height <= 0) return null;
  const frameAspect = frame.width / frame.height;
  const bitmapAspect = bitmap.width / bitmap.height;
  if (Math.abs(bitmapAspect / frameAspect - 1) > ASPECT_TOLERANCE) return null;
  const scaleX = bitmap.width / frame.width;
  const scaleY = bitmap.height / frame.height;
  const x = Math.round(visible.x * scaleX);
  const y = Math.round(visible.y * scaleY);
  const width = Math.min(bitmap.width - x, Math.round(visible.width * scaleX));
  const height = Math.min(bitmap.height - y, Math.round(visible.height * scaleY));
  if (width <= 0 || height <= 0) return null;
  if (x === 0 && y === 0 && width === bitmap.width && height === bitmap.height) return null;
  return { x, y, width, height };
}

/**
 * The style of one layer of the zoomed image: the bitmap or an overlay the
 * size of the bitmap. The zoom places the window's top left where it places
 * the image's, and the rest of the layer is clipped away.
 */
export function windowedLayer(
  zoom: { scale: number; offsetX: number; offsetY: number },
  bitmap: Size | null,
  window: Region | null
): Pick<CSSProperties, 'transform' | 'transformOrigin' | 'clipPath'> {
  const placed = `translate(${zoom.offsetX}px, ${zoom.offsetY}px) scale(${zoom.scale})`;
  if (!window || !bitmap) {
    return { transform: placed, transformOrigin: '0 0' };
  }
  const right = bitmap.width - window.x - window.width;
  const bottom = bitmap.height - window.y - window.height;
  return {
    transform: `${placed} translate(${-window.x}px, ${-window.y}px)`,
    transformOrigin: '0 0',
    clipPath: `inset(${window.y}px ${right}px ${bottom}px ${window.x}px)`,
  };
}
