import type { Page } from '@playwright/test';

/**
 * A browser raises this error when a ResizeObserver's callback changes a
 * size that the observer watches. The header does that: when a new window
 * width moves its views to a second row, `useHeaderFit` applies the change
 * before the frame is drawn, so no frame shows the views overlapping. The
 * browser then delivers the remaining sizes on the next frame, and the
 * header measures again. Playwright reports the error as a page error in
 * WebKit and not in Chromium.
 */
const DEFERRED_RESIZE = 'ResizeObserver loop completed with undelivered notifications.';

/**
 * Collects the page's uncaught errors as they arrive. A test asserts at its
 * end that the list is empty.
 */
export function pageErrors(page: Page): string[] {
  const errors: string[] = [];
  page.on('pageerror', (error) => {
    if (error.message !== DEFERRED_RESIZE) errors.push(error.message);
  });
  return errors;
}
