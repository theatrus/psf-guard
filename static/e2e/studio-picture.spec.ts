import { readFileSync } from 'fs';
import { fileURLToPath } from 'url';
import { expect, test, type APIRequestContext, type Page } from '@playwright/test';
import { registerFixtureDb, resetDatabases, waitForCacheReady } from './helpers';

// A PSF Studio picture's page: its tree, the edits that need no canvas,
// Save, and the address that restores the view. The tree, the edits and the
// save are the real server's. The render is stubbed: rendering needs the
// target's channel stacks, which the render's own tests cover.
//
// Runs in Chromium and in WebKit (see playwright.config.ts): WebKit has no
// CSS scroll anchoring, so the tree keeps its place across an edit only by
// what the page does.

/** A new picture of H-alpha and OIII with a Tone and color step, as PSF
 *  Studio writes one. `the_e2e_picture_is_a_document_this_build_reads`
 *  checks that the server reads it, and says how to write it again. */
const DOCUMENT = JSON.parse(readFileSync(
  fileURLToPath(new URL('./fixtures/studio-document.json', import.meta.url)), 'utf8',
));

/** An 8 by 6 gray PNG. */
const PICTURE = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAgAAAAGCAIAAABxZ0isAAAAD0lEQVR4nGOwwQEYBlICAORdIcEFTSroAAAAAElFTkSuQmCC',
  'base64',
);

let dbId: string;
let documentId: string;

/** The picture as the page asks for it: the render answers at once. */
async function stubRender(page: Page) {
  await page.route(/\/studio-documents\/[^/]+\/render\/status/, (route) => route.fulfill({
    json: { success: true, error: null, data: { state: 'ready', not_drawn: [], tools_unavailable: [] } },
  }));
  await page.route(/\/studio-documents\/[^/]+\/render\?/, (route) =>
    route.fulfill({ status: 200, contentType: 'image/png', body: PICTURE }));
}

async function savePicture(request: APIRequestContext): Promise<string> {
  const res = await request.post(`/api/db/${encodeURIComponent(dbId)}/studio-documents`, {
    data: { name: 'M 27', project_id: 1, target_id: 1, document: DOCUMENT },
  });
  expect(res.ok(), await res.text()).toBe(true);
  return (await res.json()).data.id;
}

async function record(request: APIRequestContext) {
  const res = await request.get(`/api/db/${encodeURIComponent(dbId)}/studio-documents/${documentId}`);
  return (await res.json()).data as { revisions: { revision: number; saved_from?: string }[] };
}

function pictureUrl(extra = ''): string {
  return `/#/studio-picture/${documentId}?db=${encodeURIComponent(dbId)}&project=1${extra}`;
}

test.use({ viewport: { width: 1280, height: 640 } });

test.beforeEach(async ({ page, request }) => {
  await stubRender(page);
  await resetDatabases(request);
  const entry = await registerFixtureDb(request, { name: 'Imaging Rig e2e', slug: 'imaging-rig-e2e' });
  dbId = entry.id;
  await waitForCacheReady(request, dbId);
  documentId = await savePicture(request);
});

test.afterEach(async ({ request }) => {
  await request.delete(`/api/db/${encodeURIComponent(dbId)}/studio-documents/${documentId}`);
});

test('the tree lists the picture top first, and an edit is saved as the next revision', async ({ page, request }) => {
  await page.goto(pictureUrl());
  const tree = page.getByTestId('studio-picture-tree');
  await expect(tree).toBeVisible();
  // The address takes the newest revision once the page has it.
  await expect(page).toHaveURL(/revision=1/);

  // PSF Studio's order: the final picture on top, the inputs last, an
  // input's steps folded until its row is opened.
  const names = tree.getByTestId('studio-picture-tree-row').locator('strong');
  await expect(names.first()).toHaveText('Final picture');
  await expect(names.nth(1)).toHaveText('Combined');
  await expect(names.nth(2)).toHaveText('Tone and color');
  await expect(names.last()).toHaveText('OIII');
  await page.getByRole('button', { name: 'Show the steps of OIII' }).click();
  await expect(names.last()).toHaveText('Stack');

  // The server's render of the selected row.
  await tree.getByRole('button', { name: /^Tone and color/ }).click();
  const picture = page.getByTestId('studio-picture-render');
  await expect(picture).toBeVisible();
  await expect(picture).toHaveAttribute('src', /revision=1/);

  // A control from the schema: Exposure, with the range PSF Studio has.
  const exposure = page.getByRole('slider', { name: /^Exposure/ });
  await expect(exposure).toHaveAttribute('min', '-3');
  await expect(exposure).toHaveAttribute('max', '3');
  await expect(page.getByRole('button', { name: 'Save', exact: true })).toBeDisabled();
  await exposure.focus();
  await page.keyboard.press('ArrowRight');
  await page.keyboard.press('ArrowRight');
  await expect(page.getByText('Unsaved changes', { exact: true })).toBeVisible();
  // The draft's picture takes the place once the edit is answered.
  await expect(picture).toHaveAttribute('src', /draft=[0-9a-f]{64}/);
  await expect(exposure).toHaveValue('0.02');
  expect((await record(request)).revisions).toHaveLength(1);

  await page.getByRole('button', { name: 'Save', exact: true }).click();
  await expect(page).toHaveURL(/revision=2/);
  await expect(page.getByText('Unsaved changes', { exact: true })).toHaveCount(0);
  const saved = await record(request);
  expect(saved.revisions.map((revision) => revision.revision)).toEqual([1, 2]);
  expect(saved.revisions[1].saved_from).toBe('PSF Guard web');

  // A reload shows the same revision, the same row and the saved value.
  await page.reload();
  await expect(page.getByRole('slider', { name: /^Exposure/ })).toHaveValue('0.02');
  await expect(tree.getByRole('button', { name: /^Tone and color/ })).toHaveAttribute('aria-current', 'true');
});

test('Discard changes asks first and returns to the saved revision', async ({ page, request }) => {
  await page.goto(pictureUrl('&revision=1'));
  const tree = page.getByTestId('studio-picture-tree');
  await tree.getByRole('button', { name: /^Ha as red/ }).click();
  const shown = page.getByRole('switch', { name: 'Show Ha as red' });
  await expect(shown).toHaveAttribute('aria-checked', 'true');
  await shown.click();
  await expect(shown).toHaveAttribute('aria-checked', 'false');
  await expect(page.getByText('Unsaved changes', { exact: true })).toBeVisible();

  await page.getByRole('button', { name: 'Discard changes' }).click();
  const dialog = page.getByRole('alertdialog');
  await expect(dialog).toContainText('The picture returns to revision 1.');
  await dialog.getByRole('button', { name: 'Discard changes' }).click();
  await expect(page.getByText('Unsaved changes', { exact: true })).toHaveCount(0);
  await expect(shown).toHaveAttribute('aria-checked', 'true');
  expect((await record(request)).revisions).toHaveLength(1);
});

test('the tree keeps its place when an edit refreshes it', async ({ page }) => {
  await page.goto(pictureUrl('&revision=1'));
  const tree = page.getByTestId('studio-picture-tree');
  // Both inputs open, so the tree is longer than its box.
  await page.getByRole('button', { name: 'Show the steps of Ha' }).click();
  await page.getByRole('button', { name: 'Show the steps of OIII' }).click();
  const rows = tree.getByTestId('studio-picture-tree-row');
  const last = rows.last();
  await last.scrollIntoViewIfNeeded();
  const scrolled = await tree.evaluate((element) => element.scrollTop);
  expect(scrolled).toBeGreaterThan(0);

  // The last step of the last input, turned off: the server answers a new
  // tree, and the rows are drawn from it.
  const step = rows.filter({ has: page.getByRole('switch') }).last();
  const offset = () => step.evaluate((element) => {
    const scroller = element.closest('[data-testid="studio-picture-tree"]')!;
    return element.getBoundingClientRect().top - scroller.getBoundingClientRect().top;
  });
  const before = await offset();
  const toggle = step.getByRole('switch');
  await toggle.click();
  await expect(toggle).toHaveAttribute('aria-checked', 'false');
  await expect(page.getByText('Unsaved changes', { exact: true })).toBeVisible();
  expect(await tree.evaluate((element) => element.scrollTop)).toBe(scrolled);
  expect(Math.abs((await offset()) - before)).toBeLessThanOrEqual(1);
});
