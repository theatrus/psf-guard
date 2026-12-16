import type { RefObject } from 'react';
import { useLatestSearchParams } from './useUrlState';

/**
 * Keep a view's cursor ref, which its key and click handlers read and set,
 * in step with the cursor the view draws.
 *
 * A handler that moves the cursor sets the ref and writes the `current`
 * param. The router has the new URL at once; React draws it in a
 * transition, and the view may draw again before then with the URL from
 * before the move. Such a redraw leaves the ref alone, so the next key acts
 * on the image the last key moved to. Once the view draws the router's URL,
 * the ref follows `activeImageId` again.
 *
 * `activeImageId` is the cursor this render shows, and `urlCurrentImageId`
 * the `current` param this render read.
 */
export function useCursorRef(
  cursorRef: RefObject<number | null>,
  activeImageId: number | null,
  urlCurrentImageId: number | null,
) {
  const latestParams = useLatestSearchParams();
  const latestCurrent = latestParams().get('current');
  if (latestCurrent === null || parseInt(latestCurrent, 10) === urlCurrentImageId) {
    cursorRef.current = activeImageId;
  }
}
