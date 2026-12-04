import { expect, test } from '@playwright/test';
import * as fs from 'fs';
import * as path from 'path';
import { registerFixtureDb, resetDatabases, waitForCacheReady } from './helpers';

test.beforeEach(async ({ request }) => {
  await resetDatabases(request);
  const entry = await registerFixtureDb(request, {
    name: 'Imaging Rig e2e',
    slug: 'imaging-rig-e2e',
  });
  await waitForCacheReady(request, entry.id);
});

test.afterEach(async ({ request }) => {
  await resetDatabases(request);
});

test('an export can leave the calibration frames out', async ({ page }, testInfo) => {
  await page.goto('/');
  await expect(page.getByRole('heading', { name: 'Earlier work' })).toBeVisible({
    timeout: 15_000,
  });
  const exportButton = page.getByRole('button', { name: /Export/ }).first();
  await exportButton.scrollIntoViewIfNeeded();
  await exportButton.click();
  const dialog = page.locator('.export-dialog');
  await expect(dialog).toBeVisible();

  const calibration = dialog.getByRole('checkbox', { name: /Include calibration frames/ });
  await expect(calibration).toBeChecked();
  await expect(dialog.getByText(/and their calibration frames/)).toBeVisible();
  await expect(dialog.getByRole('link', { name: 'Download zip' })).not.toHaveAttribute(
    'href',
    /exclude_calibration/
  );

  const shotDir = process.env.PSF_GUARD_E2E_SHOT_DIR;
  const shoot = async (name: string) => {
    const shot = await dialog.screenshot();
    await testInfo.attach(`${name}.png`, { body: shot, contentType: 'image/png' });
    if (shotDir) {
      fs.mkdirSync(shotDir, { recursive: true });
      fs.writeFileSync(path.join(shotDir, `${testInfo.project.name}-${name}.png`), shot);
    }
  };
  await shoot('export-dialog-with-calibration');

  await calibration.uncheck();
  await expect(dialog.getByText(/No calibration frames\./)).toBeVisible();
  // The fixture has no server export directory, so the browser downloads a zip.
  await expect(dialog.getByRole('link', { name: 'Download zip' })).toHaveAttribute(
    'href',
    /exclude_calibration=true/
  );
  await shoot('export-dialog-without-calibration');
});
