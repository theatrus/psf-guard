import { expect, test, type Page } from '@playwright/test';
import Database from 'better-sqlite3';
import { randomUUID } from 'node:crypto';
import * as fs from 'node:fs';
import * as path from 'node:path';
import { applyRealSchema } from '../e2e/fixtures/sync';
import { openSettings } from '../e2e/helpers';

/** Where Settings and the template list sit, and how far each scrolls. */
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
      list: box('.rig-templates .template-list'),
    };
  });
}

// The template list must not widen Settings or push actions offscreen (#1300).
test('Settings keeps its width and rig templates fit without sideways scrolling', async ({ page, request }, testInfo) => {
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
    await expect(templates.getByRole('list')).toBeVisible();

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
      expect(at.list.right, why).toBeLessThanOrEqual(at.content.right + 1);
      expect(at.list.scrollWidth, why).toBeLessThanOrEqual(at.list.clientWidth);
    }

    // Keyboard users can reach both editors without shifting the page.
    await templates.getByRole('button', { name: 'Edit Ha 300' }).click();
    const moon = templates.getByRole('button', { name: 'Moon and twilight settings for Ha 300' });
    await moon.focus();
    await expect(moon).toBeInViewport();
    let at = await measure(page);
    expect(at.list.scrollWidth, JSON.stringify(at)).toBeLessThanOrEqual(at.list.clientWidth);
    expect(at.list.scrollLeft, JSON.stringify(at)).toBe(0);
    expect(at.layout.scrollLeft, JSON.stringify(at)).toBe(0);

    // The Moon settings open inside the list's visible box.
    await moon.click();
    const moonFields = templates.getByRole('group', { name: 'Ha 300: Moon and twilight' });
    await expect(moonFields).toBeVisible();
    at = await measure(page);
    const fields = await moonFields.boundingBox();
    expect(at.layout.scrollLeft, JSON.stringify(at)).toBe(0);
    expect(fields!.x + fields!.width, JSON.stringify({ at, fields })).toBeLessThanOrEqual(at.content.right + 1);
    for (const width of [1100, 390]) {
      await page.setViewportSize({ width, height: 844 });
      await expect.poll(async () => {
        const { list } = await measure(page);
        return list.scrollWidth - list.clientWidth;
      }).toBeLessThanOrEqual(1);
      await templates.screenshot({ path: testInfo.outputPath(`Rig-templates-${width}.png`) });
    }
  } finally {
    database.close();
  }
});
