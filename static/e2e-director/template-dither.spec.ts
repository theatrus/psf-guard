import { expect, test } from '@playwright/test';
import Database from 'better-sqlite3';
import { randomUUID } from 'node:crypto';
import * as fs from 'node:fs';
import * as path from 'node:path';
import { applyRealSchema } from '../e2e/fixtures/sync';
import { openSettings } from '../e2e/helpers';

type LibraryTemplate = { id: string; revision: number; name: string; dither_every?: number | null };

test("a library template copies a rig template's dither interval, saves a new one and keeps it after a reload", async ({ page, request }, testInfo) => {
  const run = process.env.PSF_GUARD_DIRECTOR_E2E_TMP!;
  const dir = fs.mkdtempSync(path.join(run, 'template-dither-'));
  const slug = `template-dither-${randomUUID()}`;
  const name = `Ha dither ${slug.slice(-8)}`;
  const file = path.join(dir, 'rig.sqlite');
  const database = new Database(file);
  applyRealSchema(database);
  // A template made in N.I.N.A. that dithers every fifth H-alpha frame.
  database.prepare(`INSERT INTO exposuretemplate (profileId, name, filtername, gain, offset, bin, readoutmode, twilightlevel,
    moonavoidanceenabled, moonavoidanceseparation, moonavoidancewidth, maximumhumidity, defaultexposure, moonrelaxscale,
    moonrelaxmaxaltitude, moonrelaxminaltitude, moondownenabled, ditherevery, minutesOffset, guid)
    VALUES ('profile', ?, 'Ha', -1, -1, 1, -1, 0, 0, 60, 7, 0, 300, 0, 5, -15, 0, 5, 0, ?)`).run(name, randomUUID());
  const post = async (route: string, data: unknown) => {
    const response = await request.post(`/api${route}`, { data, timeout: 5000 });
    expect(response.ok(), await response.text()).toBe(true);
    return (await response.json()).data;
  };
  const library = async (): Promise<LibraryTemplate[]> =>
    ((await (await request.get('/api/director/v1/templates')).json()).data as LibraryTemplate[]).filter(t => t.name === name);
  try {
    await post('/databases', { name: 'Dither rig', slug, db_path: file, image_dirs: [dir] });
    const catalog = randomUUID();
    const reviewed = await post(`/director/v1/catalogs/${slug}/rig/preview`, { catalog_id: catalog });
    await post(`/director/v1/catalogs/${slug}/rig/apply`, { plan: { catalog_id: catalog }, preview_digest: reviewed.preview_digest });

    const open = async () => {
      // A new empty server opens Settings automatically.
      const alreadyOpen = await page.getByRole('tab', { name: 'Exposure templates', exact: true })
        .waitFor({ state: 'visible', timeout: 2000 }).then(() => true, () => false);
      if (!alreadyOpen) await openSettings(page);
      await page.getByRole('tab', { name: 'Exposure templates', exact: true }).click();
      return page.getByRole('region', { name: 'Exposure template library' });
    };
    await page.goto('/#/sky');
    let section = await open();
    await section.getByLabel('Copy templates from').selectOption({ label: 'Dither rig' });
    await section.getByRole('group', { name: 'Templates to copy' }).getByRole('button', { name: new RegExp(`^${name} `) }).click();
    await expect.poll(async () => (await library()).map(t => t.dither_every)).toEqual([5]);

    await section.getByRole('button', { name: `Edit ${name}` }).click();
    const row = section.getByRole('listitem').filter({ has: page.getByRole('textbox', { name: 'Template name' }).and(page.locator(`[value="${name}"]`)) });
    const dither = row.getByRole('spinbutton', { name: 'Frames between dithers' });
    await expect(dither).toHaveValue('5');
    await dither.fill('1');
    await row.getByRole('button', { name: `Save ${name}`, exact: true }).click();
    await expect(section.getByText(`Saved ${name}.`, { exact: true })).toBeVisible();
    await expect.poll(async () => (await library()).map(t => t.dither_every)).toEqual([1]);

    await page.reload();
    section = await open();
    await expect(section.getByText('Dither every frame', { exact: true })).toBeVisible();
    await section.getByRole('button', { name: `Edit ${name}` }).click();
    await expect(section.getByRole('listitem').filter({ has: page.locator(`[value="${name}"]`) })
      .getByRole('spinbutton', { name: 'Frames between dithers' })).toHaveValue('1');
    await section.screenshot({ path: testInfo.outputPath('template-dither.png'), animations: 'disabled' });
  } finally {
    for (const template of await library())
      await request.delete(`/api/director/v1/templates/${template.id}?revision=${template.revision}`, { timeout: 5000 });
    await request.delete(`/api/databases/${slug}`, { timeout: 5000 });
    database.close();
    if (path.dirname(dir) === run && path.basename(dir).startsWith('template-dither-')) fs.rmSync(dir, { recursive: true, force: true, maxRetries: 3, retryDelay: 100 });
  }
});
