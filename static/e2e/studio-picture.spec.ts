import { readFileSync } from 'fs';
import { fileURLToPath } from 'url';
import { expect, test, type APIRequestContext, type Page } from '@playwright/test';
import { registerFixtureDb, resetDatabases, waitForCacheReady } from './helpers';

// A PSF Studio picture's page: its tree, the edits that need no canvas,
// Save, and the address that restores the view. The tree, the edits and the
// save are the real server's, and so is the render's status, which reads
// the place and the draft the page sends and needs no stacks. Only the
// rendered image is stubbed: rendering needs the target's channel stacks,
// which the render's own tests cover.
//
// Runs in Chromium and in WebKit (see playwright.config.ts): WebKit has no
// CSS scroll anchoring, so the tree keeps its place across an edit, and
// when another row is selected, only by what the page does.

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

/** The picture as the page asks for it: the image answers at once. The
 *  status route is left to the server. */
async function stubRender(page: Page) {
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
  await expect(names.nth(1)).toHaveText('Tone and color');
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
  // Once the draft's picture has loaded, the page asks the server what the
  // picture is without, with the draft and the selected row's place.
  const statusOfDraft = page.waitForResponse((response) =>
    /\/render\/status\?/.test(response.url()) && /draft=[0-9a-f]{64}/.test(response.url()));
  await exposure.focus();
  await page.keyboard.press('ArrowRight');
  await page.keyboard.press('ArrowRight');
  await expect(page.getByText('Unsaved changes', { exact: true })).toBeVisible();
  // The draft's picture takes the place once the edit is answered.
  await expect(picture).toHaveAttribute('src', /draft=[0-9a-f]{64}/);
  await expect(exposure).toHaveValue('0.02');
  expect((await record(request)).revisions).toHaveLength(1);
  // The server read the draft and the place and found the picture. This
  // fixture's picture has no channel stacks on the server, so the answer is
  // the refusal that says so (409), not a refusal of the draft or the
  // place (400 or 404). A picture with stacks answers 200 with a state.
  const status = await statusOfDraft;
  expect(JSON.parse(new URL(status.url()).searchParams.get('place')!)).toHaveProperty('layer');
  expect([200, 409], await status.text()).toContain(status.status());
  if (status.status() === 200) {
    expect((await status.json()).data.state).toMatch(/^(ready|generating|error)$/);
  } else {
    expect((await status.json()).error).toMatch(/channel stacks/);
  }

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
  const dialog = page.getByRole('dialog');
  await expect(dialog).toContainText('The picture returns to revision 1.');
  await dialog.getByRole('button', { name: 'Discard changes' }).click();
  await expect(page.getByText('Unsaved changes', { exact: true })).toHaveCount(0);
  await expect(shown).toHaveAttribute('aria-checked', 'true');
  expect((await record(request)).revisions).toHaveLength(1);
});

test('a Pixel math step is added, written and saved, and an expression that cannot run is refused', async ({ page, request }) => {
  await page.goto(pictureUrl('&revision=1'));
  const tree = page.getByTestId('studio-picture-tree');
  await tree.getByRole('button', { name: /^Final picture/ }).click();
  await page.getByLabel('Step to add').selectOption('Pixel math');
  await page.getByRole('button', { name: 'Add step' }).click();
  await tree.getByRole('button', { name: /^Pixel math/ }).click();

  // A new step's one expression is each channel as it is.
  const expression = page.getByRole('textbox', { name: 'Red, green and blue' });
  await expect(expression).toHaveValue('t');
  await expect(page.getByLabel('Expressions')).toHaveValue('rgb');

  // The picture has no SII: the server refuses the expression with what is
  // wrong, and the field keeps it so it can be corrected.
  await expression.fill('t * sii');
  await expression.press('ControlOrMeta+Enter');
  const refused = page.getByRole('alert').filter({ hasText: 'There is no input `sii`' });
  await expect(refused).toBeVisible();
  await expect(refused).toContainText('ha, oiii');
  await expect(expression).toHaveValue('t * sii');
  // The field is marked, with the reason under it.
  await expect(expression).toHaveAttribute('aria-invalid', 'true');
  await expect(expression).toHaveAccessibleDescription(/^Not applied .*There is no input `sii`/);

  // Corrected, it is applied when the field is left.
  await expression.fill('t * ~OIII');
  await expression.blur();
  await expect(refused).toHaveCount(0);
  await expect(expression).not.toHaveAttribute('aria-invalid');
  await expect(page.getByText('Unsaved changes', { exact: true })).toBeVisible();

  // A template replaces the expression shown.
  await page.getByLabel('Template').selectOption('Invert');
  await page.getByRole('button', { name: 'Use template' }).click();
  await expect(expression).toHaveValue('~t');

  // Split has an expression for each channel, and keeps the one for all.
  await page.getByLabel('Expressions').selectOption('split');
  const blue = page.getByRole('textbox', { name: 'Blue' });
  await expect(blue).toHaveValue('b');
  await blue.fill('OIII');
  await blue.blur();
  await page.getByLabel('Result').selectOption('rescale');
  await expect(page.getByLabel('Result')).toHaveValue('rescale');

  await page.getByRole('button', { name: 'Save', exact: true }).click();
  await expect(page).toHaveURL(/revision=2/);
  expect((await record(request)).revisions).toHaveLength(2);
  await page.reload();
  await expect(page.getByRole('textbox', { name: 'Blue' })).toHaveValue('OIII');
  await expect(page.getByLabel('Result')).toHaveValue('rescale');
  await page.getByLabel('Expressions').selectOption('rgb');
  await expect(page.getByRole('textbox', { name: 'Red, green and blue' })).toHaveValue('~t');
});

test('a recipe is used only after it is clicked and confirmed', async ({ page }) => {
  let edits = 0;
  page.on('request', (sent) => {
    if (sent.method() === 'POST' && /\/studio-documents\/[^/]+\/edit/.test(sent.url())) edits += 1;
  });
  await page.goto(pictureUrl('&revision=1'));
  await expect(page.getByTestId('studio-picture-tree')).toBeVisible();

  await page.getByRole('button', { name: 'Recipe', exact: true }).click();
  const dialog = page.getByRole('dialog');
  const use = dialog.getByRole('button', { name: 'Use this recipe' });
  await expect(use).toBeDisabled();

  // The whole card is the control, and a click on it only selects.
  const recipe = dialog.getByRole('button', { name: 'Narrowband', exact: true });
  await expect(recipe).toHaveAttribute('aria-pressed', 'false');
  await recipe.click();
  await expect(recipe).toHaveAttribute('aria-pressed', 'true');
  await expect(dialog.getByRole('status')).toContainText('Use the recipe Narrowband?');
  expect(edits).toBe(0);

  // Cancel changes nothing.
  await dialog.getByRole('button', { name: 'Cancel' }).click();
  await expect(dialog).toHaveCount(0);
  expect(edits).toBe(0);

  // Use this recipe sends the edit, and the recipe then shows In use.
  await page.getByRole('button', { name: 'Recipe', exact: true }).click();
  await dialog.getByRole('button', { name: 'Narrowband', exact: true }).click();
  await dialog.getByRole('button', { name: 'Use this recipe' }).click();
  await expect(dialog).toHaveCount(0);
  await expect.poll(() => edits).toBe(1);
  await expect(page.getByRole('alert')).toHaveCount(0);
  await page.getByRole('button', { name: 'Recipe', exact: true }).click();
  await expect(dialog.getByRole('button', { name: 'Narrowband', exact: true })).toContainText('In use');
});

test('a partial recipe lists its changes and makes them only after Make these changes', async ({ page }) => {
  let edits = 0;
  page.on('request', (sent) => {
    if (sent.method() === 'POST' && /\/studio-documents\/[^/]+\/edit/.test(sent.url())) edits += 1;
  });
  await page.goto(pictureUrl('&revision=1'));
  await expect(page.getByTestId('studio-picture-tree')).toBeVisible();

  // A narrowband picture can take hydrogen as its luminance.
  await page.getByRole('button', { name: 'Recipe', exact: true }).click();
  const dialog = page.getByRole('dialog');
  await dialog.getByRole('button', { name: 'Narrowband', exact: true }).click();
  await dialog.getByRole('button', { name: 'Use this recipe' }).click();
  await expect(dialog).toHaveCount(0);
  await expect.poll(() => edits).toBe(1);

  await page.getByRole('button', { name: 'Recipe', exact: true }).click();
  await expect(dialog.getByRole('heading', { name: 'Add to this picture' })).toBeVisible();
  const partial = dialog.getByRole('button', { name: 'Hydrogen as luminance', exact: true });
  await partial.click();
  await expect(partial).toHaveAttribute('aria-pressed', 'true');
  const question = dialog.getByRole('status');
  await expect(question).toContainText('Add Hydrogen as luminance to this picture?');
  await expect(question.getByRole('listitem')).toHaveCount(1);
  await expect(question).toContainText('Everything else stays.');
  expect(edits).toBe(1);

  await dialog.getByRole('button', { name: 'Make these changes' }).click();
  await expect(dialog).toHaveCount(0);
  await expect.poll(() => edits).toBe(2);
  await expect(page.getByRole('alert')).toHaveCount(0);
  // The picture has it now, so it cannot be chosen again.
  await page.getByRole('button', { name: 'Recipe', exact: true }).click();
  await expect(partial).toBeDisabled();
  await expect(partial).toContainText('In the picture');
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

test('selecting a row leaves an open input open, so no row moves', async ({ page, request }) => {
  // A step of Ha, by its key in the server's tree.
  const res = await request.get(
    `/api/db/${encodeURIComponent(dbId)}/studio-documents/${documentId}/tree?revision=1`,
  );
  const listed = (await res.json()).data.rows as { key: string; name: string; section: string; input?: string }[];
  const head = listed.find((row) => row.section === 'inputs' && row.name === 'Ha')!;
  const step = listed.find((row) => row.input === head.input && row.key !== head.key)!;

  // The address names the step, so Ha lists its steps after a reload.
  await page.goto(pictureUrl(`&revision=1&row=${encodeURIComponent(step.key)}`));
  const tree = page.getByTestId('studio-picture-tree');
  const foldHa = page.getByRole('button', { name: 'Hide the steps of Ha' });
  await expect(foldHa).toHaveAttribute('aria-expanded', 'true');
  await page.getByRole('button', { name: 'Show the steps of OIII' }).click();
  const rows = tree.getByTestId('studio-picture-tree-row');
  const last = rows.last();
  await last.scrollIntoViewIfNeeded();
  const scrolled = await tree.evaluate((element) => element.scrollTop);
  expect(scrolled).toBeGreaterThan(0);
  const offset = () => last.evaluate((element) => {
    const scroller = element.closest('[data-testid="studio-picture-tree"]')!;
    return element.getBoundingClientRect().top - scroller.getBoundingClientRect().top;
  });
  const before = await offset();

  // A row below Ha is selected. Ha's steps, above it, stay listed, so the
  // row clicked is still under the pointer.
  const name = last.locator('.studio-picture-tree-name');
  await name.click();
  await expect(name).toHaveAttribute('aria-current', 'true');
  await expect(foldHa).toHaveAttribute('aria-expanded', 'true');
  expect(await tree.evaluate((element) => element.scrollTop)).toBe(scrolled);
  expect(Math.abs((await offset()) - before)).toBeLessThanOrEqual(1);

  // Only the arrow folds an input, whatever row is selected.
  await tree.getByRole('button', { name: new RegExp(`^${step.name}`) }).first().click();
  await foldHa.click();
  await expect(page.getByRole('button', { name: 'Show the steps of Ha' })).toHaveAttribute('aria-expanded', 'false');
});
