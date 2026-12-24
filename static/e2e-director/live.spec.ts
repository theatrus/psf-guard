import { expect, test } from '@playwright/test';
import Database from 'better-sqlite3';
import { randomUUID } from 'node:crypto';
import { mkdtempSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { applyRealSchema, fitsLight } from '../e2e/fixtures/sync';
import { pageErrors } from './pageErrors';

test('the Rigs tab carries the fleet, opens Live, and shows each rig on the sky where it points', async ({ page, request }, testInfo) => {
  test.setTimeout(60_000);
  const errors = pageErrors(page);
  const slugs: string[] = [];
  try {
    const now = Math.floor(Date.now() / 1000);
    for (const name of ['Live north', 'Live south']) {
      const root = mkdtempSync(path.join(process.env.PSF_GUARD_DIRECTOR_E2E_TMP!, 'live-'));
      const dbPath = path.join(root, 'catalog.sqlite');
      const db = new Database(dbPath);
      applyRealSchema(db);
      db.prepare("INSERT INTO project (Id,profileId,name,description,state,priority,isMosaic,flatsHandling,guid) VALUES(1,'current-profile',?,'',1,1,0,0,?)").run(`${name} project`, randomUUID());
      // Andromeda for the north rig, Orion for the south one (RA in hours, as Target Scheduler stores it).
      const [ra, dec] = name === 'Live north' ? [0.712313, 41.2687] : [5.588, -5.39];
      db.prepare('INSERT INTO target (Id,name,active,ra,dec,epochcode,projectid,guid) VALUES(1,?,1,?,?,2,1,?)').run(`${name} target`, ra, dec, randomUUID());
      db.prepare("INSERT INTO exposuretemplate (Id,profileId,name,filtername,gain,offset,bin,readoutmode,guid) VALUES(1,'current-profile','Ha','Ha',100,30,1,0,?)").run(randomUUID());
      db.prepare("INSERT INTO exposureplan (Id,profileId,exposure,desired,acquired,accepted,targetid,exposureTemplateId,enabled,guid) VALUES(1,'current-profile',300,40,1,1,1,1,1,?)").run(randomUUID());
      db.prepare("INSERT INTO acquiredimage (Id,projectId,targetId,acquireddate,filtername,gradingStatus,metadata,profileId,exposureId,guid) VALUES(1,1,1,?,'Ha',1,?,'current-profile',1,?)").run(now - 86_400, JSON.stringify({ FileName: 'not-here.fits', RA: ra * 15, Dec: dec, ExposureDuration: 300 }), randomUUID());
      db.close();
      const slug = `live-${randomUUID().slice(0, 8)}`;
      const added = await request.post('/api/databases', { data: { name, slug, db_path: dbPath, image_dirs: [root] } });
      expect(added.ok(), await added.text()).toBeTruthy();
      slugs.push(slug);
    }
    // Listing plans takes both databases in as rigs.
    expect((await request.get('/api/director/v1/plans')).ok()).toBeTruthy();
    const instance = (await (await request.get('/api/director/v1/status')).json()).data.instance_id as string;
    const report = async (slug: string, status: Record<string, unknown>) => {
      const mapping = (await (await request.get(`/api/director/v1/catalogs/${slug}/mappings`)).json()).data;
      const posted = await request.post(`/api/director/v1/rigs/${mapping.rig.id}/status`, { data: { coordinator_instance_id: instance, catalog_id: mapping.catalog_identity.id, session_id: `s-${slug}`, reported_at_ms: Date.now(), status } });
      expect(posted.ok(), await posted.text()).toBeTruthy();
    };
    // The north rig names its target; the south one reports the mount's own pointing.
    await report(slugs[0], { phase: 'exposing', target_name: 'Live north target' });
    await report(slugs[1], { phase: 'slewing', target_name: 'Somewhere new', pointing: { ra_degrees: 83.82, dec_degrees: -5.39 } });

    await page.setViewportSize({ width: 1440, height: 1000 });
    await page.goto('/#/?db=parked-catalog');
    const chip = page.getByRole('button', { name: 'Rigs: 2 rigs · 1 exposing' });
    await expect(chip).toBeVisible();
    // Away from Rigs the tab shows its icon and status dot, like the other
    // views. The count appears below the icon on hover, and no tab moves.
    const count = chip.locator('.view-tab-name');
    await page.mouse.move(0, 500);
    await expect(count).toBeHidden();
    const resting = await chip.boundingBox();
    expect(resting!.width).toBeLessThan(60);
    await chip.hover();
    await expect(count).toBeVisible();
    await expect(count).toHaveText('2 rigs · 1 exposing');
    expect(await chip.boundingBox()).toEqual(resting);
    await chip.click();
    await expect(page).toHaveURL(/#\/rigs\?db=parked-catalog$/);
    await expect(chip).toHaveAttribute('aria-current', 'page');
    // Live shows every rig as a card, and links to them on the sky.
    await expect(page.getByRole('article', { name: 'Live north' })).toBeVisible();
    await page.getByRole('link', { name: 'Show the rigs on the sky' }).click();
    // The parked scope travels with the link.
    await expect(page).toHaveURL(/#\/sky\?db=parked-catalog&live=1$/);
    const panel = page.getByRole('complementary', { name: 'Live rigs on the sky' });
    await expect(panel.getByText('Live north', { exact: true })).toBeVisible();
    await expect(panel.getByText('exposing, Live north target')).toBeVisible();
    await expect(panel.getByRole('button', { name: 'Show Live south on the map' })).toContainText('Where it points');
    await expect(panel.getByRole('button', { name: 'Show Live north on the map' })).toContainText('At Live north target (its target)');
    // Both are on the map, at their places.
    await expect(page.locator('[data-rig="Live north"]')).toHaveClass(/is-exposing/);
    await expect(page.locator('[data-rig="Live north"]')).toHaveAttribute('data-source', 'target');
    await expect(page.locator('[data-rig="Live south"]')).toHaveAttribute('data-source', 'pointing');
    await expect(page.locator('[data-rig="Live south"]')).toBeVisible();
    await page.screenshot({ path: testInfo.outputPath('sky-live.png') });
    // Choosing a rig turns the map to it and comes in close.
    await panel.getByRole('button', { name: 'Show Live north on the map' }).click();
    await expect(page.locator('.sky-map')).toHaveAttribute('data-zoom', '4.00');
    await expect(page.locator('.sky-map')).toHaveAttribute('data-center', /^10\.7,41\.3$/);
    // The table is on the Rigs page, not under the map; the list links to it.
    await expect(page.getByTestId('director-dashboard')).toHaveCount(0);
    await expect(panel.getByRole('link', { name: 'Open Rigs › Live' })).toHaveAttribute('href', '#/rigs?db=parked-catalog');
    // The Live chip in the controls takes the rigs off the map.
    await page.locator('.sky-controls').getByRole('button', { name: 'Live', exact: true }).click();
    await expect(page.locator('[data-rig]')).toHaveCount(0);
    await expect(panel).toHaveCount(0);
    await page.getByRole('button', { name: 'Library', exact: true }).click();
    expect(page.url()).not.toContain('live=1');
    expect(errors).toEqual([]);
  } finally {
    for (const slug of slugs) await request.delete(`/api/databases/${slug}`);
  }
});

test("Live shows each rig as a card with its newest light, and the table as a second view", async ({ page, request }, testInfo) => {
  test.setTimeout(60_000);
  const errors = pageErrors(page);
  const slugs: string[] = [];
  try {
    const now = Math.floor(Date.now() / 1000);
    const root = mkdtempSync(path.join(process.env.PSF_GUARD_DIRECTOR_E2E_TMP!, 'cards-'));
    const dbPath = path.join(root, 'catalog.sqlite');
    const db = new Database(dbPath);
    applyRealSchema(db);
    db.prepare("INSERT INTO project (Id,profileId,name,description,state,priority,isMosaic,flatsHandling,guid) VALUES(1,'current-profile','Card project','',1,1,0,0,?)").run(randomUUID());
    db.prepare("INSERT INTO target (Id,name,active,ra,dec,epochcode,projectid,guid) VALUES(1,'Card nebula',1,5.588,-5.39,2,1,?)").run(randomUUID());
    db.prepare("INSERT INTO exposuretemplate (Id,profileId,name,filtername,gain,offset,bin,readoutmode,guid) VALUES(1,'current-profile','Ha','Ha',100,30,1,0,?)").run(randomUUID());
    db.prepare("INSERT INTO exposureplan (Id,profileId,exposure,desired,acquired,accepted,targetid,exposureTemplateId,enabled,guid) VALUES(1,'current-profile',300,40,3,3,1,1,1,?)").run(randomUUID());
    const light = db.prepare("INSERT INTO acquiredimage (Id,projectId,targetId,acquireddate,filtername,gradingStatus,metadata,profileId,exposureId,guid) VALUES(?,1,1,?,'Ha',1,?,'current-profile',1,?)");
    // Three lights tonight, the newest with a file on disk.
    for (const [id, minutes, hfr, rms] of [[1, 30, 2.1, 0.55], [2, 20, 2.6, 0.8], [3, 10, 2.3, 0.62]]) {
      const at = now - minutes * 60;
      const file = `card-${id}.fits`;
      writeFileSync(path.join(root, file), fitsLight('Card nebula', new Date(at * 1000).toISOString().slice(0, 19)));
      light.run(id, at, JSON.stringify({ FileName: path.join(root, file), ExposureDuration: 300, HFR: hfr, DetectedStars: 640 + id, GuidingRMSArcSec: rms, CameraTemp: -9.9, CameraTargetTemp: -10, Airmass: 1.155, PierSide: 'East' }), randomUUID());
    }
    db.close();
    const slug = `cards-${randomUUID().slice(0, 8)}`;
    const added = await request.post('/api/databases', { data: { name: 'Card rig', slug, db_path: dbPath, image_dirs: [root] } });
    expect(added.ok(), await added.text()).toBeTruthy();
    slugs.push(slug);
    expect((await request.get('/api/director/v1/plans')).ok()).toBeTruthy();

    await page.setViewportSize({ width: 1440, height: 1000 });
    await page.goto(`/#/rigs?db=${slug}`);
    const card = page.getByRole('article', { name: 'Card rig' });
    const caption = card.locator('.live-card-light figcaption');
    await expect(caption).toContainText('Card nebula · Ha · 300 s · Accepted');
    await expect(caption).toContainText(/Captured 10 min ago/);
    const value = (label: string) => card.locator('dt', { hasText: new RegExp(`^${label}$`) }).locator('+ dd');
    await expect(value('Guiding RMS')).toHaveText('0.62″');
    await expect(value('Camera')).toHaveText('-9.9 °C (set -10 °C)');
    await expect(value('HFR')).toHaveText('2.30');
    await expect(value('Stars')).toHaveText('643');
    await expect(value('Altitude')).toHaveText('60° at capture');
    await expect(card.getByRole('img', { name: /^Over 3 frames that night: HFR 2\.10 to 2\.60; Guiding RMS 0\.55 to 0\.80$/ })).toBeVisible();
    // The preview keeps its box while it loads, so the cards below do not move.
    const preview = card.getByRole('link', { name: 'Open the newest light, Card nebula, Ha' });
    const before = (await card.boundingBox())!.height;
    await expect.poll(async () => (await preview.locator('img').evaluate((img: HTMLImageElement) => img.naturalWidth))).toBeGreaterThan(0);
    expect((await card.boundingBox())!.height).toBe(before);
    await page.screenshot({ path: testInfo.outputPath('rig-cards.png') });

    // A new light shows on the card once the page reads again.
    const next = new Database(dbPath);
    next.prepare("INSERT INTO acquiredimage (Id,projectId,targetId,acquireddate,filtername,gradingStatus,metadata,profileId,exposureId,guid) VALUES(4,1,1,?,'OIII',0,?,'current-profile',1,?)").run(now - 60, JSON.stringify({ FileName: 'card-4.fits', ExposureDuration: 180, HFR: 2.4 }), randomUUID());
    next.close();
    await page.getByRole('button', { name: 'Refresh live status' }).click();
    await expect(caption).toContainText('Card nebula · OIII · 180 s');
    await expect(card.getByRole('img', { name: /^Over 4 frames that night/ })).toBeVisible();

    // The preview opens the light in Images, scoped to the rig's catalog.
    await page.getByRole('link', { name: 'Open the newest light, Card nebula, OIII' }).click();
    await expect(page).toHaveURL(new RegExp(`#/detail/4\\?db=${slug}&project=1&target=1`));
    await page.goBack();

    // The table is the second view, kept in the URL.
    await page.getByRole('button', { name: 'Table' }).click();
    await expect(page).toHaveURL(new RegExp(`#/rigs\\?db=${slug}&liveView=table$`));
    await expect(page.getByTestId('director-dashboard').getByText('Card rig', { exact: true })).toBeVisible();
    await page.reload();
    await expect(page.getByTestId('director-dashboard')).toBeVisible();
    await page.getByRole('button', { name: 'Cards' }).click();
    await expect(page.getByRole('article', { name: 'Card rig' })).toBeVisible();
    expect(errors).toEqual([]);
  } finally {
    for (const slug of slugs) await request.delete(`/api/databases/${slug}`);
  }
});

test('Live lists a rig that accepts uploads with nothing paired, and opens its pairings', async ({ page, request }, testInfo) => {
  test.setTimeout(60_000);
  const errors: string[] = [];
  page.on('pageerror', error => errors.push(error.message));
  const slug = `unpaired-${randomUUID().slice(0, 8)}`;
  try {
    const root = mkdtempSync(path.join(process.env.PSF_GUARD_DIRECTOR_E2E_TMP!, 'unpaired-'));
    const dbPath = path.join(root, 'catalog.sqlite');
    const db = new Database(dbPath);
    applyRealSchema(db);
    db.close();
    const added = await request.post('/api/databases', { data: { name: 'Unpaired rig', slug, db_path: dbPath, image_dirs: [root] } });
    expect(added.ok(), await added.text()).toBeTruthy();
    const opened = await request.put(`/api/databases/${slug}`, { data: { remote_image_upload: { enabled: true, image_directory: root } } });
    expect(opened.ok(), await opened.text()).toBeTruthy();
    expect((await request.get('/api/director/v1/plans')).ok()).toBeTruthy();

    await page.setViewportSize({ width: 1440, height: 1000 });
    await page.goto(`/#/rigs?db=${slug}`);
    const card = page.getByRole('article', { name: 'Unpaired rig' });
    const problem = card.getByTestId('rig-problem');
    await expect(problem).toContainText('No plugin is paired, so this rig sends no captures and gets no planning. Pair the Sync plugin in Rig setup.');
    await expect(card.locator('.live-card-problems')).toHaveText('1 problem');
    await card.screenshot({ path: testInfo.outputPath('rig-problem.png') });
    await problem.getByRole('button', { name: 'Open Rig setup' }).click();
    await expect(page.getByRole('button', { name: 'Generate Sync pairing code' })).toBeVisible();
    expect(errors).toEqual([]);
  } finally {
    await request.delete(`/api/databases/${slug}`);
  }
});
