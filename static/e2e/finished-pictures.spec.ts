import Database from 'better-sqlite3';
import { createHash, randomUUID } from 'crypto';
import { copyFileSync, readFileSync } from 'fs';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';
import { expect, test, type Page } from '@playwright/test';
import { fixtureDbPath, fixtureImageDir, resetDatabases, waitForCacheReady } from './helpers';

// A project's finished pictures: added on its Stacks page, placed by hand
// and drawn on the Sky. The fixture server has no index to find a place
// from stars with, which the pictures' own tests cover.
//
// Runs in Chromium and in WebKit (see playwright.config.ts).

/** An 8 by 6 gray PNG. */
const PICTURE = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAgAAAAGCAIAAABxZ0isAAAAD0lEQVR4nGOwwQEYBlICAORdIcEFTSroAAAAAElFTkSuQmCC',
  'base64',
);

let dbId: string;

test.beforeEach(async ({ request }) => {
  await resetDatabases(request);
  // The fixture's schema is from before projects had GUIDs, which their
  // pictures are kept under.
  const path = join(dirname(fixtureDbPath()), `finished-${randomUUID()}.sqlite`);
  copyFileSync(fixtureDbPath(), path);
  const db = new Database(path);
  db.exec("ALTER TABLE project ADD COLUMN guid TEXT; UPDATE project SET guid = 'finished-' || Id");
  db.close();
  const added = await request.post('/api/databases', {
    data: { name: 'Finished Rig', slug: 'finished-rig', db_path: path, image_dirs: [fixtureImageDir()] },
  });
  expect(added.ok(), await added.text()).toBe(true);
  dbId = (await added.json()).data.id;
  await waitForCacheReady(request, dbId);
});

test.afterEach(async ({ request }) => {
  const { data } = await (await request.get('/api/finished-pictures')).json();
  for (const { id } of data) await request.delete(`/api/finished-pictures/${id}`);
});

const openStacks = (page: Page) => page.goto(`/#/stacks?db=${encodeURIComponent(dbId)}&project=1`);
const row = (page: Page, name: string) => page.locator('.finished-picture', { hasText: name });

test('a picture file is placed by hand and drawn on the Sky', async ({ page }) => {
  await openStacks(page);
  await page.getByLabel('Picture file to add').setInputFiles({ name: 'Final.png', mimeType: 'image/png', buffer: PICTURE });
  const final = row(page, 'Final');
  await expect(final).toContainText('No place on the sky yet', { timeout: 15_000 });

  await final.getByRole('button', { name: 'Place by hand' }).click();
  const dialog = page.getByRole('dialog', { name: 'Place Final' });
  await expect(dialog.locator('.place-picture-field').first()).toBeAttached();
  await dialog.getByLabel(/Width/).fill('3');
  await dialog.getByRole('button', { name: 'Save place' }).click();
  await expect(final).toContainText('Placed by hand');

  await final.getByRole('button', { name: 'Show on Sky' }).click();
  await expect(page).toHaveURL(/#\/sky/);
  const drawn = page.locator('.sky-pictures [data-picture="Final"]');
  await expect(drawn).toBeAttached();
  const box = (await drawn.locator('use').first().boundingBox())!;
  expect(box.width).toBeGreaterThan(50);

  await page.getByLabel('Finished pictures').uncheck();
  await expect(drawn).toHaveCount(0);

  await page.goBack();
  page.once('dialog', (question) => question.accept());
  await final.getByRole('button', { name: 'Remove' }).click();
  await expect(final).toHaveCount(0);
});

test("a PSF Studio picture's export becomes a finished picture", async ({ page, request }) => {
  const document = JSON.parse(readFileSync(
    fileURLToPath(new URL('./fixtures/studio-document.json', import.meta.url)), 'utf8',
  ));
  const base = `/api/db/${encodeURIComponent(dbId)}/studio-documents`;
  const saved = await request.post(base, { data: { name: 'Nebula', project_id: 1, target_id: 1, document } });
  const { id } = (await saved.json()).data;
  const sha256 = createHash('sha256').update(PICTURE).digest('hex');
  await request.put(`${base}/files/${sha256}`, { data: PICTURE, headers: { 'Content-Type': 'application/octet-stream' } });
  const exported = await request.post(`${base}/${id}/exports`, { data: { revision: 1, name: 'Nebula.png', format: 'png', sha256 } });
  expect(exported.ok(), await exported.text()).toBe(true);

  await openStacks(page);
  const use = page.getByRole('button', { name: 'Use as finished picture' });
  await use.click();
  const nebula = row(page, 'Nebula');
  await expect(nebula).toContainText('From PSF Studio');
  await expect(nebula).toContainText('8 × 6 pixels', { timeout: 15_000 });
  await expect(use).toHaveCount(0);

  // A later revision leaves the picture as it is until Update is clicked.
  await expect(nebula).not.toContainText('Revision 2');
  const again = await request.put(`${base}/${id}`, { data: { base_revision: 1, document } });
  expect(again.ok(), await again.text()).toBe(true);
  await page.reload();
  await expect(nebula).toContainText('This is a copy of revision 1. Revision 2 is newer.');
  await expect(nebula.getByRole('button', { name: 'Update' })).toBeEnabled();
  await request.delete(`${base}/${id}`);
});
