import { expect, test, type Page } from '@playwright/test';
import Database from 'better-sqlite3';
import { randomUUID } from 'node:crypto';
import * as fs from 'node:fs';
import * as path from 'node:path';
import { applyRealSchema } from '../e2e/fixtures/sync';
import { openSettings } from '../e2e/helpers';

/** Where Settings and the template table sit, and how far each scrolls. */
async function measure(page: Page) {
  return page.evaluate(() => {
    const box = (selector: string) => {
      const element = document.querySelector(selector)!;
      const rect = element.getBoundingClientRect();
      return { left: rect.left, right: rect.right, scrollLeft: element.scrollLeft, scrollWidth: element.scrollWidth, clientWidth: element.clientWidth };
    };
    return {
      viewport: innerWidth,
      window: box('.tauri-settings .modal-content'),
      layout: box('.tauri-settings .settings-layout'),
      page: box('.tauri-settings .settings-setups'),
      body: box('.tauri-settings .modal-body'),
      content: box('.rig-setup-content'),
      table: box('.rig-templates .director-table-scroll'),
    };
  });
}

// Settings keeps its full width and its place, and the template table scrolls
// inside its own box: a table wider than the page must not widen Settings or
// leave columns that only selecting text can reach (#1300).
test('Settings keeps its width and the rig template table scrolls on its own', async ({ page, request }) => {
  const run = process.env.PSF_GUARD_DIRECTOR_E2E_TMP!;
  const dir = fs.mkdtempSync(path.join(run, 'settings-width-'));
  const slug = `settings-width-${randomUUID()}`;
  const file = path.join(dir, 'rig.sqlite');
  const database = new Database(file);
  applyRealSchema(database);
  database.prepare(`INSERT INTO exposuretemplate (profileId, name, filtername, gain, offset, bin, readoutmode, twilightlevel,
    moonavoidanceenabled, moonavoidanceseparation, moonavoidancewidth, maximumhumidity, defaultexposure, moonrelaxscale,
    moonrelaxmaxaltitude, moonrelaxminaltitude, moondownenabled, ditherevery, minutesOffset, guid)
    VALUES ('profile', 'Ha 300', 'Ha', -1, -1, 1, -1, 0, 0, 60, 7, 0, 300, 0, 5, -15, 0, -1, 0, ?)`).run(randomUUID());
  const post = async (route: string, data: unknown) => {
    const response = await request.post(`/api${route}`, { data, timeout: 5000 });
    expect(response.ok(), await response.text()).toBe(true);
    return (await response.json()).data;
  };
  try {
    await post('/databases', { name: 'Width rig', slug, db_path: file, image_dirs: [dir] });
    const catalog = randomUUID();
    const reviewed = await post(`/director/v1/catalogs/${slug}/rig/preview`, { catalog_id: catalog });
    await post(`/director/v1/catalogs/${slug}/rig/apply`, { plan: { catalog_id: catalog }, preview_digest: reviewed.preview_digest });

    await page.setViewportSize({ width: 1600, height: 900 });
    await page.goto('/#/sky');
    await openSettings(page);
    await page.getByRole('tab', { name: 'Overview', exact: true }).click();
    await page.getByRole('button', { name: 'Open Width rig', exact: true }).click();
    await page.getByRole('tab', { name: 'Rig setup', exact: true }).click();
    await page.getByRole('tab', { name: 'Target Scheduler templates', exact: true }).click();
    const templates = page.getByRole('region', { name: 'Target Scheduler templates' });
    await expect(templates.getByRole('table')).toBeVisible();

    for (const width of [1920, 1366, 1100, 820]) {
      await page.setViewportSize({ width, height: 900 });
      await expect.poll(() => page.evaluate(() => innerWidth)).toBe(width);
      const at = await measure(page);
      const why = JSON.stringify(at);
      // Settings fills the window up to its maximum width, stays centered,
      // and is not shifted sideways.
      expect(at.window.scrollLeft, why).toBe(0);
      expect(at.layout.scrollLeft, why).toBe(0);
      expect(Math.abs(at.layout.left - (width - at.layout.right)), why).toBeLessThanOrEqual(1);
      expect(at.layout.right - at.layout.left, why).toBeGreaterThanOrEqual(Math.min(width, 1640) - 1);
      expect(at.body.scrollWidth, why).toBeLessThanOrEqual(at.body.clientWidth);
      // The rig's page uses the whole Settings page, not a narrow column.
      expect(at.page.right - at.page.left, why).toBeGreaterThanOrEqual(at.body.clientWidth - 2 * 32 - 1);
      // The table's box stays inside the rig's page; a wider table scrolls in it.
      expect(at.table.right, why).toBeLessThanOrEqual(at.content.right + 1);
      // From a common laptop width up, the whole table shows without scrolling.
      if (width >= 1366) expect(at.table.scrollWidth, why).toBeLessThanOrEqual(at.table.clientWidth);
    }

    // At 820 px the table is wider than its box. Reaching the last column with
    // the keyboard scrolls the table, not Settings.
    const moon = templates.getByRole('button', { name: 'Moon and twilight settings for Ha 300' });
    await moon.focus();
    await expect(moon).toBeInViewport();
    let at = await measure(page);
    expect(at.table.scrollWidth, JSON.stringify(at)).toBeGreaterThan(at.table.clientWidth);
    expect(at.table.scrollLeft, JSON.stringify(at)).toBeGreaterThan(0);
    expect(at.layout.scrollLeft, JSON.stringify(at)).toBe(0);

    // The Moon settings open inside the table's visible box.
    await moon.click();
    const moonFields = templates.getByRole('group', { name: 'Ha 300: Moon and twilight' });
    await expect(moonFields).toBeVisible();
    at = await measure(page);
    const fields = await moonFields.boundingBox();
    expect(at.layout.scrollLeft, JSON.stringify(at)).toBe(0);
    expect(fields!.x + fields!.width, JSON.stringify({ at, fields })).toBeLessThanOrEqual(at.content.right + 1);
  } finally {
    database.close();
  }
});
