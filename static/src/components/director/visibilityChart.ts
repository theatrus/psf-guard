import { useEffect, useRef, useState } from 'react';
import type { DirectorRigFeasibility } from '../../api/types';

/** The charts of one night are drawn at one unit per CSS pixel and share
 *  their time axis: their width follows the box they sit in. */
export const DEFAULT_W = 720;
export const PAD = { left: 34, right: 12, top: 10, bottom: 26 };

const HOUR_MS = 3_600_000;

/** From an hour before dusk to an hour after dawn; a night without darkness
 *  runs noon to noon. */
export function chartSpan(rig: DirectorRigFeasibility): { start: number; end: number } {
  const night = rig.curve.night;
  return {
    start: night.dusk_ms !== null ? night.dusk_ms - HOUR_MS : night.noon_ms,
    end: night.dawn_ms !== null ? night.dawn_ms + HOUR_MS : night.noon_ms + 24 * HOUR_MS,
  };
}

export function clock(ms: number): string {
  return new Date(ms).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
}

/** The width of an element in CSS pixels, kept up to date as it is resized. */
export function useMeasuredWidth<T extends HTMLElement>(fallback: number): [React.RefObject<T | null>, number] {
  const ref = useRef<T>(null);
  const [width, setWidth] = useState(fallback);
  useEffect(() => {
    const element = ref.current;
    if (!element || typeof ResizeObserver === 'undefined') return;
    const measure = () => { const w = Math.round(element.getBoundingClientRect().width); if (w > 0) setWidth(w); };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  }, []);
  return [ref, width];
}
