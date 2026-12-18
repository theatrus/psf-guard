import { expect, test } from '@playwright/test';
import Database from 'better-sqlite3';
import { randomUUID } from 'node:crypto';
import { mkdtempSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { applyRealSchema } from '../e2e/fixtures/sync';
import { pageErrors } from './pageErrors';

/** A FITS header with a TAN solution: `width` by `height` pixels of
 *  `scale` arcseconds, centered on `center`, camera up at `angle` east of
 *  north. */
function solvedHeader(file: string, width: number, height: number, scale: number, center: [number, number], angle: number) {
  const s = scale / 3600;
  const [sin, cos] = [Math.sin(angle * Math.PI / 180), Math.cos(angle * Math.PI / 180)];
  const value = (key: string, text: string) => `${key.padEnd(8)}= ${text.padStart(20)}`;
  const real = (key: string, number: number) => value(key, number.toExponential(12).toUpperCase());
  const cards = [
    value('SIMPLE', 'T'), value('BITPIX', '16'), value('NAXIS', '2'), value('NAXIS1', String(width)), value('NAXIS2', String(height)),
    "CTYPE1  = 'RA---TAN'", "CTYPE2  = 'DEC--TAN'",
    real('CRVAL1', center[0]), real('CRVAL2', center[1]), real('CRPIX1', (width + 1) / 2), real('CRPIX2', (height + 1) / 2),
    real('CD1_1', -s * cos), real('CD1_2', -s * sin), real('CD2_1', s * sin), real('CD2_2', -s * cos), 'END',
  ];
  const header = cards.map(card => card.padEnd(80)).join('');
  writeFileSync(file, header.padEnd(Math.ceil(header.length / 2880) * 2880));
}

test("a locked panel's target is planned at the angle its frames were shot at", async ({ page, request }, testInfo) => {
  test.setTimeout(120_000);
  const errors = pageErrors(page);
  await page.setViewportSize({ width: 1440, height: 1000 });
  const root = mkdtempSync(path.join(process.env.PSF_GUARD_DIRECTOR_E2E_TMP!, 'shot-angle-'));
  const dbPath = path.join(root, 'catalog.sqlite');
  const db = new Database(dbPath);
  applyRealSchema(db);
  db.prepare('INSERT INTO exposuretemplate (Id,profileId,name,filtername,gain,offset,bin,readoutmode,guid) VALUES(1,?,?,?,100,30,1,0,?)').run('p', 'Ha', 'Ha', randomUUID());
  db.prepare("INSERT INTO project (Id,profileId,name,description,state,priority,isMosaic,flatsHandling,guid) VALUES(1,'p','Sample Field','',1,1,0,0,?)").run(randomUUID());
  // The target is planned at 30°; its three frames were shot at 40°.
  db.prepare('INSERT INTO target (Id,name,active,ra,dec,epochcode,rotation,projectid,guid) VALUES(1,?,1,5.5,22.0,2,30,1,?)').run('Sample Field', randomUUID());
  db.prepare('INSERT INTO exposureplan (Id,profileId,exposure,desired,acquired,accepted,targetid,exposureTemplateId,enabled,guid) VALUES(1,?,300,60,3,3,1,1,1,?)').run('p', randomUUID());
  for (const n of [1, 2, 3]) {
    solvedHeader(path.join(root, `frame-${n}.fits`), 6248, 4176, 1.04, [82.5, 22.0], 40);
    db.prepare('INSERT INTO acquiredimage (Id,projectId,targetId,acquireddate,filtername,gradingStatus,metadata,profileId,exposureId,guid) VALUES(?,1,1,?,?,1,?,?,1,?)')
      .run(n, 1750000000 + n * 400, 'Ha', JSON.stringify({ FileName: `frame-${n}.fits` }), 'p', randomUUID());
  }
  db.close();
  const slug = `shot-angle-${randomUUID().slice(0, 8)}`;
  expect((await request.post('/api/databases', { data: { name: 'Field data', slug, db_path: dbPath, image_dirs: [root] } })).ok()).toBeTruthy();
  try {
    await page.goto('/#/?db=parked');
    await expect(page.locator('[data-project-key]').filter({ hasText: 'Sample Field' })).toHaveCount(1);
    // A 1.8° by 1.2° field.
    const view = (await (await request.get(`/api/director/v1/catalogs/${slug}/rig/profile`)).json()).data;
    const optics = { sensor_width_px: 6248, sensor_height_px: 4176, pixel_size_um: 3.76, focal_length_mm: 749, aperture_mm: 107, rotation: { mode: 'manual', angle_degrees: 0 } };
    expect((await request.put(`/api/director/v1/catalogs/${slug}/rig/profile`, { data: { expected_revision: view.profile.revision, optics: { value: optics, source: { kind: 'manual' } }, site: null, horizon: null, sky_quality: null, limits: { value: view.profile.limits.value, source: { kind: 'manual' } }, peer_id: null } })).ok()).toBeTruthy();
    await page.reload();
    await page.locator('[data-project-key]').filter({ hasText: 'Sample Field' }).getByRole('button', { name: /^Open the .* plan$/ }).first().click();
    const panel = page.locator("[data-panel-id='r1c1']");
    await expect(panel).toHaveAttribute('data-panel-state', 'locked', { timeout: 30_000 });
    await expect(panel).toHaveAttribute('data-shot', 'header');
    await page.getByRole('list', { name: 'Panels' }).getByRole('button', { name: /r1c1/ }).click();

    // The chosen panel shows both angles and what Sequence makes of them.
    const note = page.getByTestId('framing-shot-angle');
    await expect(note).toContainText('Its target is planned at 30.0°, 10.0° from the angle its frames were shot at.');
    await expect(note).toContainText('Sequence grades frames more than 5° from the planned angle as Rotation off plan.');
    const button = note.getByRole('button', { name: 'Plan at the shot angle' });
    await button.click();
    await expect(button).toHaveAttribute('aria-pressed', 'true');
    await expect(note).toContainText("Activation sets the target's angle to 40.0°");
    await page.getByTestId('framing-chosen').screenshot({ path: testInfo.outputPath('panel-shot-angle.png'), animations: 'disabled' });

    // Save, then activate: the same target turns to the shot angle.
    const saveBar = page.getByRole('region', { name: 'Unsaved changes' });
    await expect(saveBar).toContainText('r1c1 planned at the shot angle');
    await saveBar.getByRole('button', { name: 'Save changes' }).click();
    await expect(saveBar).toContainText('All changes saved');
    await page.getByRole('region', { name: 'Needs activating' }).getByRole('button', { name: /^Activate/ }).click();
    const dialog = page.getByRole('dialog', { name: 'Activate on the rigs' });
    const changes = dialog.getByLabel('Field data activation');
    await expect(changes).toContainText('angle 30.0° → 40.0°, the angle its 3 frames were shot at');
    await expect(changes).toContainText('a frame already rejected for Rotation off plan stays rejected until you grade it again');
    await expect(dialog.getByRole('status')).toHaveText('Preview ready');
    await dialog.getByRole('button', { name: 'Activate', exact: true }).click();
    await expect(dialog.getByText(/^Activated/).first()).toBeVisible();

    const after = new Database(dbPath, { readonly: true });
    try {
      const targets = after.prepare('SELECT Id, rotation FROM target').all() as Array<{ Id: number; rotation: number }>;
      expect(targets).toHaveLength(1);
      expect(targets[0].Id).toBe(1);
      expect(Math.abs(targets[0].rotation - 40)).toBeLessThan(0.01);
      expect((after.prepare('SELECT count(*) AS n FROM acquiredimage WHERE targetId = 1').get() as { n: number }).n).toBe(3);
    } finally {
      after.close();
    }
    expect(errors).toEqual([]);
  } finally {
    await request.delete(`/api/databases/${slug}`);
  }
});
