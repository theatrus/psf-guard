import { expect, test } from '@playwright/test';
import Database from 'better-sqlite3';
import { randomUUID } from 'node:crypto';
import * as fs from 'node:fs';
import * as path from 'node:path';
import { applyRealSchema } from '../e2e/fixtures/sync';
import { openSettings } from '../e2e/helpers';

test("a rig's forecast timings save from Rig setup and inherit when cleared", async ({ page, request }, testInfo) => {
  const run = process.env.PSF_GUARD_DIRECTOR_E2E_TMP!;
  const dir = fs.mkdtempSync(path.join(run, 'forecast-timings-'));
  const slug = `forecast-timings-${randomUUID()}`;
  const file = path.join(dir, 'rig.sqlite');
  const database = new Database(file);
  applyRealSchema(database);
  const post = async (route: string, data: unknown) => {
    const response = await request.post(`/api${route}`, { data, timeout: 5000 });
    expect(response.ok(), await response.text()).toBe(true);
    return (await response.json()).data;
  };
  try {
    await post('/databases', { name: 'Timing rig', slug, db_path: file, image_dirs: [dir] });
    const catalog = randomUUID();
    const reviewed = await post(`/director/v1/catalogs/${slug}/rig/preview`, { catalog_id: catalog });
    await post(`/director/v1/catalogs/${slug}/rig/apply`, { plan: { catalog_id: catalog }, preview_digest: reviewed.preview_digest });
    const profiles = (await (await request.get('/api/director/v1/rigs/profiles')).json()).data as Array<{ rig: { id: string }; catalog_slug: string }>;
    const rigId = profiles.find(entry => entry.catalog_slug === slug)!.rig.id;
    const timing = async () => (await (await request.get(`/api/director/v1/preferences/rig/${rigId}`)).json()).data.timing ?? {};

    await page.goto('/#/sky');
    await openSettings(page);
    await page.getByRole('tab', { name: 'Overview', exact: true }).click();
    await page.getByRole('button', { name: 'Open Timing rig', exact: true }).click();
    await page.getByRole('tab', { name: 'Rig setup', exact: true }).click();
    await page.getByRole('tab', { name: 'Limits and delivery', exact: true }).click();
    const fields = page.getByRole('group', { name: 'Rig forecast timings' });
    await expect(fields.getByRole('spinbutton', { name: 'Download' })).toHaveAttribute('placeholder', '15 s');

    await fields.getByRole('spinbutton', { name: 'Download' }).fill('4.5');
    await fields.getByRole('spinbutton', { name: 'Autofocus run' }).fill('180');
    await fields.getByRole('spinbutton', { name: 'Autofocus every' }).fill('60');
    await page.getByRole('button', { name: 'Save rig profile', exact: true }).click();
    await expect.poll(timing).toEqual({ download_seconds: 4.5, autofocus_seconds: 180, autofocus_every_minutes: 60 });
    await expect(fields.getByText('set here')).toHaveCount(3);
    // Centered, clear of the sticky header.
    await fields.evaluate(element => element.scrollIntoView({ block: 'center' }));
    await fields.locator('..').screenshot({ path: testInfo.outputPath('forecast-timings.png') });

    await fields.getByRole('button', { name: 'Inherit download' }).click();
    await page.getByRole('button', { name: 'Save rig profile', exact: true }).click();
    await expect.poll(timing).toEqual({ autofocus_seconds: 180, autofocus_every_minutes: 60 });
    // Download and dither both show the default again.
    for (const name of ['Download', 'Dither']) {
      const input = fields.getByRole('spinbutton', { name, exact: true });
      await expect(input).toHaveAttribute('placeholder', '15 s');
      await expect(input.locator('../..').locator('.scheduling-source')).toHaveText('default');
    }

    await page.setViewportSize({ width: 390, height: 844 });
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
  } finally {
    await request.delete(`/api/databases/${slug}`, { timeout: 5000 });
    database.close();
    if (path.dirname(dir) === run && path.basename(dir).startsWith('forecast-timings-')) fs.rmSync(dir, { recursive: true, force: true, maxRetries: 3, retryDelay: 100 });
  }
});
