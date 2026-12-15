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
 * WebKit logs "XMLHttpRequest cannot load <address> due to access control
 * checks." when a page is left while one of its requests is still under
 * way: a test that reloads the page or opens another plan cancels the
 * survey image the framing view was loading. Playwright reports the line
 * as a page error in WebKit, with the text before its first colon cut off.
 * Chromium cancels the request without one.
 *
 * Only a request to the page's own server is passed over. That request
 * cannot fail an access check, so the line can only mean it was cancelled.
 */
const CANCELLED_REQUEST = ' due to access control checks.';

function cancelledOwnRequest(page: Page, message: string): boolean {
  if (!message.endsWith(CANCELLED_REQUEST)) return false;
  let host: string;
  try {
    host = new URL(page.url()).host;
  } catch {
    return false;
  }
  return host !== '' && message.includes(`/${host}/`);
}

/**
 * Collects the page's uncaught errors as they arrive. A test asserts at its
 * end that the list is empty.
 */
export function pageErrors(page: Page): string[] {
  const errors: string[] = [];
  page.on('pageerror', (error) => {
    if (error.message === DEFERRED_RESIZE || cancelledOwnRequest(page, error.message)) return;
    errors.push(error.message);
  });
  return errors;
}
