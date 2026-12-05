import { describe, expect, it } from 'vitest';
import { bitmapWindow, windowedLayer } from '../visibleArea';

const QHY600 = {
  width: 9600,
  height: 6422,
  visible: { x: 24, y: 0, width: 9576, height: 6388 },
};

describe('bitmapWindow', () => {
  it('scales the optical area to a reduced preview', () => {
    // A 2000-pixel preview of the 9600-pixel frame.
    const window = bitmapWindow(QHY600, { width: 2000, height: 1338 });
    expect(window).toEqual({ x: 5, y: 0, width: 1995, height: 1331 });
  });

  it('draws the whole bitmap without a visible area', () => {
    expect(bitmapWindow({ width: 9600, height: 6422 }, { width: 2000, height: 1338 })).toBeNull();
    expect(bitmapWindow(undefined, { width: 2000, height: 1338 })).toBeNull();
  });

  it('draws the whole bitmap when it is not the frame’s shape', () => {
    // A copy on another grid, such as a trimmed calibrated light.
    expect(bitmapWindow(QHY600, { width: 2000, height: 1600 })).toBeNull();
  });

  it('draws the whole bitmap when the visible area is all of it', () => {
    const whole = { width: 100, height: 50, visible: { x: 0, y: 0, width: 100, height: 50 } };
    expect(bitmapWindow(whole, { width: 100, height: 50 })).toBeNull();
  });
});

describe('windowedLayer', () => {
  const zoom = { scale: 0.5, offsetX: 10, offsetY: 20 };

  it('places the window where the zoom places the image, and clips the rest', () => {
    const style = windowedLayer(zoom, { width: 100, height: 50 }, { x: 4, y: 2, width: 90, height: 40 });
    expect(style.transform).toBe('translate(10px, 20px) scale(0.5) translate(-4px, -2px)');
    expect(style.clipPath).toBe('inset(2px 6px 8px 4px)');
    expect(style.transformOrigin).toBe('0 0');
  });

  it('leaves a whole image as the zoom places it', () => {
    const style = windowedLayer(zoom, { width: 100, height: 50 }, null);
    expect(style.transform).toBe('translate(10px, 20px) scale(0.5)');
    expect(style.clipPath).toBeUndefined();
  });
});
