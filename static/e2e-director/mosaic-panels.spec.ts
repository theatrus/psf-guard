import { expect, test, type APIRequestContext, type Page } from '@playwright/test';
import Database from 'better-sqlite3';
import { randomUUID } from 'node:crypto';
import { mkdtempSync } from 'node:fs';
import path from 'node:path';
import { applyRealSchema } from '../e2e/fixtures/sync';

/** A database's rig profile. The server binds a new database to a rig in
 * the background, and the profile is found once it has. */
async function rigProfile(request: APIRequestContext, slug: string) {
  let view: { profile: { revision: number; limits: { value: unknown } } } | null = null;
  await expect.poll(async () => {
    const response = await request.get(`/api/director/v1/catalogs/${slug}/rig/profile`);
    view = response.ok() ? (await response.json()).data : null;
    return view !== null;
  }).toBe(true);
  return view!;
}

/** A panel's middle on the screen, from its outline on the sky. */
async function middleOf(page: Page, id: string): Promise<[number, number]> {
  const box = await page.locator(`[data-panel-id='${id}'] polygon`).boundingBox();
  if (!box) throw new Error(`panel ${id} is not drawn`);
  return [box.x + box.width / 2, box.y + box.height / 2];
}

test('a shot target stays put while panels are added round it, and activates as targets of one mosaic', async ({ page, request }) => {
  test.setTimeout(120_000);
  await page.setViewportSize({ width: 1440, height: 1000 });
  const root = mkdtempSync(path.join(process.env.PSF_GUARD_DIRECTOR_E2E_TMP!, 'mosaic-'));
  const dbPath = path.join(root, 'catalog.sqlite');
  const db = new Database(dbPath);
  applyRealSchema(db);
  db.prepare('INSERT INTO exposuretemplate (Id,profileId,name,filtername,gain,offset,bin,readoutmode,guid) VALUES(1,?,?,?,100,30,1,0,?)').run('p', 'Ha', 'Ha', randomUUID());
  db.prepare("INSERT INTO project (Id,profileId,name,description,state,priority,isMosaic,flatsHandling,guid) VALUES(1,'p','Heart Nebula','',1,1,0,0,?)").run(randomUUID());
  // One target with twelve frames shot: the framed target.
  db.prepare('INSERT INTO target (Id,name,active,ra,dec,epochcode,rotation,projectid,guid) VALUES(1,?,1,2.5466667,61.45,2,0,1,?)').run('Heart Nebula', randomUUID());
  db.prepare('INSERT INTO exposureplan (Id,profileId,exposure,desired,acquired,accepted,targetid,exposureTemplateId,enabled,guid) VALUES(1,?,300,60,12,10,1,1,1,?)').run('p', randomUUID());
  db.prepare('INSERT INTO acquiredimage (Id,projectId,targetId,acquireddate,filtername,gradingStatus,metadata,profileId,exposureId,guid) VALUES(1,1,1,1750000000,?,1,?,?,1,?)').run('Ha', JSON.stringify({ FileName: 'heart.fits' }), 'p', randomUUID());
  db.close();
  const slug = `mosaic-${randomUUID().slice(0, 8)}`;
  expect((await request.post('/api/databases', { data: { name: 'Askar data', slug, db_path: dbPath, image_dirs: [root] } })).ok()).toBeTruthy();
  try {
    await page.goto('/#/?db=parked');
    await expect(page.locator('[data-project-key]').filter({ hasText: 'Heart Nebula' })).toHaveCount(1);
    // A 1.8° by 1.2° field.
    const view = await rigProfile(request, slug);
    const optics = { sensor_width_px: 6248, sensor_height_px: 4176, pixel_size_um: 3.76, focal_length_mm: 749, aperture_mm: 107, rotation: { mode: 'manual', angle_degrees: 0 } };
    expect((await request.put(`/api/director/v1/catalogs/${slug}/rig/profile`, { data: { expected_revision: view.profile.revision, optics: { value: optics, source: { kind: 'manual' } }, site: null, horizon: null, sky_quality: null, limits: { value: view.profile.limits.value, source: { kind: 'manual' } }, peer_id: null } })).ok()).toBeTruthy();
    await page.reload();
    await page.locator('[data-project-key]').filter({ hasText: 'Heart Nebula' }).getByRole('button', { name: /^Open the .* plan$/ }).first().click();
    await expect(page.getByTestId('framing-panel-source')).toContainText('Size from Askar data');

    // The shot target is locked by its frames, and holds the center and angle.
    const panel = (id: string) => page.locator(`[data-panel-id='${id}']`);
    await expect(panel('r1c1')).toHaveAttribute('data-panel-state', 'locked');
    await expect(page.getByRole('list', { name: 'Panels' }).getByRole('button', { name: /r1c1/ })).toContainText('12 frames');
    await expect(page.getByLabel('Right ascension degrees')).toBeDisabled();
    await expect(page.getByLabel('Position angle degrees')).toBeDisabled();

    // A column east, then a row north across both.
    await page.getByRole('button', { name: "Add a column on the mosaic's east side" }).click();
    await page.getByRole('button', { name: "Add a row on the mosaic's north side" }).click();
    await expect(page.locator('.framing-panel')).toHaveCount(4);
    await expect(page.getByTestId('framing-issues')).toHaveCount(0);

    // Drag the east panel well out: too thin an overlap, so it goes back.
    await page.getByRole('button', { name: 'Drag moves one panel' }).click();
    const [ax] = await middleOf(page, 'r1c1');
    const [bx, by] = await middleOf(page, 'p2');
    const width = (Math.abs(bx - ax)) / 0.8;
    await page.mouse.move(bx, by);
    await page.mouse.down();
    await page.mouse.move(bx - width * 0.06, by, { steps: 4 });
    await page.mouse.move(bx - width * 0.12, by, { steps: 4 });
    await expect(panel('p2')).toHaveAttribute('data-panel-state', 'invalid');
    await page.mouse.up();
    await expect(page.getByText(/Not placed: r1c1 and p2 overlap by only/)).toBeVisible();
    await expect(panel('p2')).not.toHaveAttribute('data-panel-state', 'invalid');
    // The note offers to place it anyway, without Alt.
    await expect(page.getByTestId('framing-mosaic-notice').getByRole('button', { name: 'Place anyway' })).toBeVisible();
    // Escape in the middle of a drag puts the panel back.
    await page.mouse.move(bx, by);
    await page.mouse.down();
    await page.mouse.move(bx - width * 0.06, by, { steps: 4 });
    await page.keyboard.press('Escape');
    await page.mouse.up();
    await expect(page.getByTestId('framing-mosaic-notice')).toContainText('Put p2 back.');
    expect(Math.abs((await middleOf(page, 'p2'))[0] - bx)).toBeLessThan(2);

    // Turn the north-east panel ten degrees on its own. The rig has no
    // rotator; planning sets the angle all the same.
    await page.getByRole('list', { name: 'Panels' }).getByRole('button', { name: /p4/ }).click();
    await expect(page.getByTestId('framing-turn-handle')).toBeVisible();
    await page.getByTestId('framing-stage').focus();
    await page.keyboard.press('Shift+BracketRight');
    await expect(page.getByLabel('p4 turn degrees')).toHaveValue('10');
    await expect(page.getByTestId('framing-chosen-angle')).toContainText('turned +10.0° from the framing');

    // Save, then activate: three new targets beside the untouched one.
    const saveBar = page.getByRole('region', { name: 'Unsaved changes' });
    await saveBar.getByRole('button', { name: 'Save changes' }).click();
    await expect(saveBar).toContainText('All changes saved');
    await page.getByRole('region', { name: 'Activation needed' }).getByRole('button', { name: /^Preview activation/ }).click();
    const dialog = page.getByRole('dialog', { name: 'Activate on the rigs' });
    // The preview appears without a click.
    await expect(dialog.getByLabel('Askar data activation')).toContainText('Heart Nebula p2');
    // Each panel says the angle it is shot at, and nothing about how the rig gets there.
    await expect(dialog.getByLabel('Askar data activation')).toContainText('turned +10.0°');
    await expect(dialog.getByLabel('Askar data activation')).not.toContainText('by hand');
    await expect(dialog.getByRole('status')).toHaveText('Preview ready');
    // N.I.N.A. changes a row after the preview read its copy: Activate checks
    // the database itself, writes nothing, says so and previews once more.
    const nina = new Database(dbPath);
    nina.prepare('UPDATE exposureplan SET desired = 7 WHERE Id = 1').run();
    nina.close();
    await dialog.getByRole('button', { name: 'Activate', exact: true }).click();
    const refused = dialog.getByRole('alert').filter({ hasText: 'Changed since the preview' });
    await expect(refused).toContainText("Askar data's rows. Nothing was written.");
    await expect(refused).toContainText('Check the new preview, then activate.');
    await expect(dialog.getByLabel('Askar data activation')).toContainText('desired 7 →');
    await dialog.getByRole('button', { name: 'Activate', exact: true }).click();
    await expect(dialog.getByText(/^Activated/).first()).toBeVisible();

    const after = new Database(dbPath, { readonly: true });
    try {
      const targets = after.prepare('SELECT name, ra, dec FROM target ORDER BY Id').all() as Array<{ name: string; ra: number; dec: number }>;
      expect(targets.map(target => target.name)).toEqual(['Heart Nebula', 'Heart Nebula p2', 'Heart Nebula p3', 'Heart Nebula p4']);
      expect(targets[0]).toMatchObject({ ra: 2.5466667, dec: 61.45 });
      // The turned panel is shot at the framing angle plus its turn and north's lean at +61°.
      const turned = (after.prepare("SELECT rotation FROM target WHERE name = 'Heart Nebula p4'").get() as { rotation: number }).rotation;
      expect(Math.abs(turned - 10)).toBeLessThan(3);
      expect(turned).not.toBe(10);
      expect((after.prepare('SELECT isMosaic FROM project').get() as { isMosaic: number }).isMosaic).toBe(1);
      expect((after.prepare('SELECT acquired FROM exposureplan WHERE targetid = 1').get() as { acquired: number }).acquired).toBe(12);
    } finally {
      after.close();
    }
    // The Library reads the four as one mosaic from Director's record.
    const mosaic = (await (await request.get(`/api/db/${slug}/projects/1/mosaic`)).json()).data.mosaic;
    expect(mosaic.source).toBe('director');
    expect(mosaic.panels.map((entry: { panel_id: string }) => entry.panel_id).sort()).toEqual(['p2', 'p3', 'p4', 'r1c1']);
    expect([mosaic.rows, mosaic.columns]).toEqual([2, 2]);
  } finally {
    await request.delete(`/api/databases/${slug}`);
  }
});

test('panels are named by a pattern and by hand, and activation gives the names to the targets', async ({ page, request }) => {
  test.setTimeout(120_000);
  await page.setViewportSize({ width: 1440, height: 1000 });
  const root = mkdtempSync(path.join(process.env.PSF_GUARD_DIRECTOR_E2E_TMP!, 'names-'));
  const dbPath = path.join(root, 'catalog.sqlite');
  const db = new Database(dbPath);
  applyRealSchema(db);
  db.prepare('INSERT INTO exposuretemplate (Id,profileId,name,filtername,gain,offset,bin,readoutmode,guid) VALUES(1,?,?,?,100,30,1,0,?)').run('p', 'L', 'L', randomUUID());
  db.prepare("INSERT INTO project (Id,profileId,name,description,state,priority,isMosaic,flatsHandling,guid) VALUES(1,'p','Lantern Field','',1,1,0,0,?)").run(randomUUID());
  db.prepare('INSERT INTO target (Id,name,active,ra,dec,epochcode,rotation,projectid,guid) VALUES(1,?,1,9.2,-6,2,0,1,?)').run('Lantern Field', randomUUID());
  db.prepare('INSERT INTO exposureplan (Id,profileId,exposure,desired,acquired,accepted,targetid,exposureTemplateId,enabled,guid) VALUES(1,?,120,40,0,0,1,1,1,?)').run('p', randomUUID());
  db.close();
  const slug = `names-${randomUUID().slice(0, 8)}`;
  expect((await request.post('/api/databases', { data: { name: 'Ridge data', slug, db_path: dbPath, image_dirs: [root] } })).ok()).toBeTruthy();
  const targetNames = () => {
    const read = new Database(dbPath, { readonly: true });
    try {
      return (read.prepare('SELECT name FROM target ORDER BY Id').all() as Array<{ name: string }>).map(target => target.name);
    } finally {
      read.close();
    }
  };
  try {
    await page.goto('/#/?db=parked');
    // Nothing is shot yet, so the plan is listed among the plans, not the Library's projects.
    const plans = page.getByRole('region', { name: 'Plans without frames' });
    await expect(plans.getByTestId('plan-row').filter({ hasText: 'Lantern Field' })).toHaveCount(1);
    const view = await rigProfile(request, slug);
    const optics = { sensor_width_px: 6248, sensor_height_px: 4176, pixel_size_um: 3.76, focal_length_mm: 749, aperture_mm: 107, rotation: { mode: 'manual', angle_degrees: 0 } };
    expect((await request.put(`/api/director/v1/catalogs/${slug}/rig/profile`, { data: { expected_revision: view.profile.revision, optics: { value: optics, source: { kind: 'manual' } }, site: null, horizon: null, sky_quality: null, limits: { value: view.profile.limits.value, source: { kind: 'manual' } }, peer_id: null } })).ok()).toBeTruthy();
    await page.reload();
    await plans.getByRole('link', { name: 'Open Lantern Field' }).click();
    await expect(page.getByTestId('framing-panel-source')).toContainText('Size from Ridge data');

    // A second panel west of the target's own, called by their ids until a
    // way to name them is chosen.
    const list = page.getByRole('list', { name: 'Panels' });
    await page.getByRole('button', { name: "Add a column on the mosaic's west side" }).click();
    await expect(list.getByRole('button')).toHaveText([/^r1c1/, /^p2/]);
    const names = page.getByRole('combobox', { name: 'Panel names' });
    await expect(names).toHaveValue('id');
    await names.selectOption('number');
    await expect(list.getByRole('button')).toHaveText([/^Panel 1/, /^Panel 2/]);
    await expect(page.getByTestId('framing-mosaic-notice')).toContainText('Numbered the panels.');
    // The sky labels the panels by name too.
    await expect(page.locator("[data-panel-id='p2']")).toContainText('Panel 2');

    // One panel gets a name of its own; a name in use is refused.
    // The panel just added is the chosen one.
    await expect(list.getByRole('button', { name: /Panel 2/ })).toHaveAttribute('aria-pressed', 'true');
    const name = page.getByRole('textbox', { name: 'Name of panel p2' });
    await expect(name).toHaveValue('Panel 2');
    await name.fill('panel 1');
    await name.press('Enter');
    await expect(page.getByTestId('framing-chosen').getByRole('alert')).toHaveText('Name: another panel is called Panel 1.');
    await name.fill('West wing');
    await name.press('Enter');
    await expect(list.getByRole('button')).toHaveText([/^Panel 1/, /^West wing/]);
    // A third panel takes the number after the highest in use: 2, which the renamed panel gave up.
    await page.getByRole('button', { name: 'Beside West wing' }).click();
    await page.getByRole('button', { name: 'Add a panel west of West wing' }).click();
    await expect(list.getByRole('button')).toHaveText([/^Panel 1/, /^West wing/, /^Panel 2/]);
    // Undo takes the panel away again.
    await page.getByRole('button', { name: 'Undo panel change' }).click();
    await expect(list.getByRole('button')).toHaveCount(2);

    const saveBar = page.getByRole('region', { name: 'Unsaved changes' });
    await saveBar.getByRole('button', { name: 'Save changes' }).click();
    await expect(saveBar).toContainText('All changes saved');
    await page.getByRole('region', { name: 'Activation needed' }).getByRole('button', { name: /^Preview activation/ }).click();
    const dialog = page.getByRole('dialog', { name: 'Activate on the rigs' });
    const preview = dialog.getByLabel('Ridge data activation');
    // The target that was there is the first panel's, and takes its name.
    await expect(preview).toContainText('Lantern Field Panel 1');
    await expect(preview).toContainText('renamed from Lantern Field');
    await expect(preview).toContainText('Lantern Field West wing');
    await expect(dialog.getByRole('status')).toHaveText('Preview ready');
    await dialog.getByRole('button', { name: 'Activate', exact: true }).click();
    await expect(dialog.getByText(/^Activated/).first()).toBeVisible();
    expect(targetNames()).toEqual(['Lantern Field Panel 1', 'Lantern Field West wing']);
    await dialog.getByRole('button', { name: 'Close dialog' }).click();

    // Renamed after activation: the plan needs activating again, and the target follows.
    await list.getByRole('button', { name: /Panel 1/ }).click();
    const first = page.getByRole('textbox', { name: 'Name of panel r1c1' });
    await first.fill('Core');
    await first.press('Enter');
    await saveBar.getByRole('button', { name: 'Save changes' }).click();
    await expect(saveBar).toContainText('All changes saved');
    await page.getByRole('region', { name: 'Activation needed' }).getByRole('button', { name: /^Preview activation/ }).click();
    await expect(preview).toContainText('renamed from Lantern Field Panel 1');
    await expect(dialog.getByRole('status')).toHaveText('Preview ready');
    await dialog.getByRole('button', { name: 'Activate', exact: true }).click();
    await expect(dialog.getByText(/^Activated/).first()).toBeVisible();
    expect(targetNames()).toEqual(['Lantern Field Core', 'Lantern Field West wing']);
  } finally {
    await request.delete(`/api/databases/${slug}`);
  }
});

test('a plan made from a Target Scheduler mosaic calls its panels what the targets are called', async ({ page, request }) => {
  test.setTimeout(120_000);
  await page.setViewportSize({ width: 1440, height: 1000 });
  const root = mkdtempSync(path.join(process.env.PSF_GUARD_DIRECTOR_E2E_TMP!, 'taken-'));
  const dbPath = path.join(root, 'catalog.sqlite');
  const db = new Database(dbPath);
  applyRealSchema(db);
  db.prepare('INSERT INTO exposuretemplate (Id,profileId,name,filtername,gain,offset,bin,readoutmode,guid) VALUES(1,?,?,?,100,30,1,0,?)').run('p', 'L', 'L', randomUUID());
  db.prepare("INSERT INTO project (Id,profileId,name,description,state,priority,isMosaic,flatsHandling,guid) VALUES(1,'p','Quarry Field','',1,1,1,0,?)").run(randomUUID());
  // Two targets 1.44° apart along right ascension, named as N.I.N.A.'s
  // framing assistant names a mosaic's panels. East is the first.
  const step = 1.44 / 15 / Math.cos(6 * Math.PI / 180) / 2;
  const target = db.prepare('INSERT INTO target (Id,name,active,ra,dec,epochcode,rotation,projectid,guid) VALUES(?,?,1,?,-6,2,0,1,?)');
  target.run(1, 'Quarry Field Panel 1', 9.2 + step, randomUUID());
  target.run(2, 'Quarry Field Panel 2', 9.2 - step, randomUUID());
  const plan = db.prepare('INSERT INTO exposureplan (profileId,exposure,desired,acquired,accepted,targetid,exposureTemplateId,enabled,guid) VALUES(?,120,40,0,0,?,1,1,?)');
  plan.run('p', 1, randomUUID());
  plan.run('p', 2, randomUUID());
  db.close();
  const slug = `taken-${randomUUID().slice(0, 8)}`;
  expect((await request.post('/api/databases', { data: { name: 'Quarry data', slug, db_path: dbPath, image_dirs: [root] } })).ok()).toBeTruthy();
  try {
    await page.goto('/#/?db=parked');
    const plans = page.getByRole('region', { name: 'Plans without frames' });
    await expect(plans.getByTestId('plan-row').filter({ hasText: 'Quarry Field' })).toHaveCount(1);
    await plans.getByRole('link', { name: 'Open Quarry Field' }).click();
    // The panels have the targets' names, and later panels are numbered on.
    await expect(page.getByRole('list', { name: 'Panels' }).getByRole('button')).toHaveText([/^Panel 1/, /^Panel 2/]);
    await expect(page.getByRole('combobox', { name: 'Panel names' })).toHaveValue('number');
    // The plan matches Target Scheduler, so there is nothing to activate.
    await expect(page.getByRole('region', { name: 'Activation needed' })).toHaveCount(0);
    // The Library reads the same names for its mosaic views.
    const mosaic = (await (await request.get(`/api/db/${slug}/projects/1/mosaic`)).json()).data.mosaic;
    expect(mosaic.panels.map((entry: { panel_id: string; panel_name?: string }) => [entry.panel_id, entry.panel_name])).toEqual([['r1c1', 'Panel 1'], ['r1c2', 'Panel 2']]);
  } finally {
    await request.delete(`/api/databases/${slug}`);
  }
});
