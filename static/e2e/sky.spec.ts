import { expect, test, type Page } from '@playwright/test';
import { registerFixtureDb, resetDatabases, waitForCacheReady } from './helpers';

let dbId: string;

test.beforeEach(async ({ request, page }) => {
  // Keep the banner layout deterministic instead of depending on a live release.
  await page.route('**/api/update-notice', (route) => route.fulfill({ json: {
    success: true,
    data: {
      notice: {
        schema_version: 1,
        version: '999.0.0',
        release_url: 'https://github.com/theatrus/psf-guard/releases/latest',
        summary: 'A test release with an update notice above the sky map.',
        urgency: 'normal',
        minimum_supported_version: '0.0.0',
        published_at: '2026-07-26T18:00:00Z',
      },
      checking: false,
      checked_at_unix_seconds: 1_774_806_400,
    },
    error: null,
    status: 'ready',
  } }));
  await resetDatabases(request);
  const entry = await registerFixtureDb(request, { name: 'Sky Rig', slug: 'sky-rig' });
  dbId = entry.id;
  await waitForCacheReady(request, dbId);
});

async function dragMap(page: Page, dx: number, dy: number) {
  const map = page.locator('.sky-map');
  await expect(page.locator('.update-notice')).toBeVisible();
  // Raw mouse actions do not scroll their target into view like locator clicks.
  await map.scrollIntoViewIfNeeded();
  const box = await map.boundingBox();
  if (!box) throw new Error('no map');
  const x = box.x + box.width / 2;
  const y = box.y + box.height / 2;
  const endX = x + box.width * dx;
  const endY = y + box.height * dy;
  const viewport = page.viewportSize();
  if (!viewport) throw new Error('no viewport');
  for (const [point, limit] of [[x, viewport.width], [endX, viewport.width], [y, viewport.height], [endY, viewport.height]]) {
    expect(point).toBeGreaterThan(0);
    expect(point).toBeLessThan(limit);
  }
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(endX, endY, { steps: 8 });
  await page.mouse.up();
}

test('the sky page maps every target, tells its story on hover, and opens it in Images', async ({ page }) => {
  await page.goto('/');
  await page.getByRole('button', { name: 'Sky', exact: true }).click();
  await expect(page).toHaveURL(/#\/sky/);

  const hero = page.locator('.sky-hero');
  await expect(hero).toBeVisible({ timeout: 15_000 });
  await expect(hero.locator('[data-stat="frames"]')).toHaveText('4');
  await expect(hero.locator('[data-stat="targets"]')).toHaveText('2');

  const targets = page.locator('.sky-target');
  await expect(targets).toHaveCount(2);

  const alpha = page.locator('.sky-target[data-target="Alpha M44"]');
  await alpha.hover();
  const card = page.locator('.sky-card');
  await expect(card).toBeVisible();
  await expect(card).toContainText('Alpha M44');
  await expect(card).toContainText('Sky Rig · Project Alpha');
  await expect(card).toContainText('3 frames');

  await alpha.click();
  await expect(page).toHaveURL(new RegExp(`#/grid\\?db=${dbId}&project=1&target=1`));
});

test('the timeline scrubs the map back through the nights', async ({ page }) => {
  await page.goto('/#/sky');
  await expect(page.locator('.sky-timeline')).toBeVisible({ timeout: 15_000 });
  await expect(page.locator('.sky-lane-name').first()).toHaveText('Sky Rig');

  const scrubber = page.locator('.sky-scrubber-to');
  const start = page.locator('.sky-scrubber-from');
  const nights = Number(await scrubber.getAttribute('max')) + 1;
  expect(nights).toBeGreaterThanOrEqual(1);
  await expect(page.locator('.sky-timeline-asof')).toContainText('every night');

  if (nights > 1) {
    await scrubber.fill('0');
    await expect(page.locator('.sky-timeline-asof')).toContainText('as of');
    const shownEarly = await page.locator('.sky-target').count();
    expect(shownEarly).toBeLessThanOrEqual(2);
    await scrubber.fill(String(nights - 1));
    await expect(page.locator('.sky-timeline-asof')).toContainText('every night');
    // The start thumb cuts the early nights away instead.
    await start.fill(String(nights - 1));
    await expect(page.locator('.sky-timeline-asof')).toContainText('from ');
    await start.fill('0');
    await expect(page.locator('.sky-timeline-asof')).toContainText('every night');
  }

  await page.getByRole('radio', { name: 'Galactic' }).click();
  await expect(page.locator('.sky-map')).toHaveAttribute('aria-label', /galactic/);
  await expect(page.locator('.sky-target')).toHaveCount(2);
});

test('the map zooms, shows constellations, and stays whole-sky by default', async ({ page }) => {
  await page.goto('/#/sky');
  const map = page.locator('.sky-map');
  await expect(map).toBeVisible({ timeout: 15_000 });
  await expect(map).toHaveAttribute('data-zoom', '1.00');
  await expect(page.locator('.sky-constellations path').first()).toBeAttached();
  await expect(page.locator('.sky-constellation-names text', { hasText: 'Cancer' })).toBeAttached();

  await page.getByRole('button', { name: 'Zoom in' }).click();
  await page.getByRole('button', { name: 'Zoom in' }).click();
  await expect(map).toHaveAttribute('data-zoom', '2.56');
  await expect(page.locator('.sky-target')).toHaveCount(2);

  await page.getByRole('button', { name: 'Whole sky' }).click();
  await expect(map).toHaveAttribute('data-zoom', '1.00');

  await page.getByLabel('Constellations').uncheck();
  await expect(page.locator('.sky-constellations')).toHaveCount(0);
  // The sky a rig can shoot is drawn in Planning, not here.
  await expect(page.getByRole('button', { name: 'Visible sky' })).toHaveCount(0);
  await expect(page.locator('.sky-visible, .sky-visible-shade')).toHaveCount(0);
});

test('a rig label outline and a target glow keep their size on screen as the map zooms in', async ({ page }) => {
  const now = Date.now();
  const id = 'aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa';
  await page.route('**/api/director/v1/rigs/summary', (route) => route.fulfill({ json: {
    success: true, error: null, status: 'ready', data: [{
      rig: { id, name: 'Simulator', revision: 1 }, catalog_slug: 'sky-rig', catalog_name: 'Sky Rig',
      status: { rig_id: id, session_id: 'session', reported_at_ms: now, received_at_ms: now,
        payload: { phase: 'exposing', pointing: { ra_degrees: 180, dec_degrees: 0 } } },
      status_age_ms: 0, status_stale: false, connectivity: { state: 'online', last_contact_ms: now, age_ms: 0 },
      report: 'director', sync: null, running: true, exposing: true,
    }],
  } }));
  await page.goto('/#/sky?live=1');
  const map = page.locator('.sky-map');
  const label = page.locator('.sky-rig text');
  const target = page.locator('.sky-target').first();
  await expect(label).toHaveText('Sky Rig', { timeout: 15_000 });

  /** The outline and the glow as drawn, in pixels of the whole-sky view. */
  const drawn = async () => {
    await target.focus();
    const zoom = Number(await map.getAttribute('data-zoom'));
    const outline = await label.evaluate((node) => parseFloat(getComputedStyle(node).strokeWidth));
    const glow = await target.evaluate((node) => {
      const lengths = getComputedStyle(node).filter.match(/[\d.e-]+px/g) ?? [];
      return parseFloat(lengths[lengths.length - 1] ?? 'NaN');
    });
    return { outline: outline * zoom, glow: glow * zoom };
  };
  const whole = await drawn();
  expect(whole.outline).toBeCloseTo(3, 1);
  expect(whole.glow).toBeCloseTo(4, 1);

  const zoomIn = page.getByRole('button', { name: 'Zoom in' });
  for (let step = 0; step < 9; step += 1) await zoomIn.click();
  await expect(map).toHaveAttribute('data-zoom', '60.00');
  const near = await drawn();
  expect(near.outline).toBeCloseTo(3, 1);
  expect(near.glow).toBeCloseTo(4, 1);
});

test('a live rig keeps its name outside the image it points at as the map zooms in', async ({ page }) => {
  const now = Date.now();
  const rigs = [
    { id: 'aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa', slug: 'sky-rig', name: 'Wide field' },
    { id: 'bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb', slug: 'other-rig', name: 'Long focal length' },
  ];
  const field = { width_deg: 3, height_deg: 2, rotation_deg: 30, source: 'solved', vertices: null };
  let place = { ra: 0, dec: 0 };
  await page.route('**/sky/coverage', async (route) => {
    const response = await route.fetch();
    const body = await response.json();
    for (const target of body.data.targets) target.footprint = field;
    const alpha = body.data.targets.find((target: { name: string }) => target.name === 'Alpha M44');
    place = { ra: alpha.ra_deg, dec: alpha.dec_deg };
    await route.fulfill({ response, json: body });
  });
  await page.route('**/api/director/v1/rigs/summary', async (route) => {
    await expect.poll(() => place.ra).toBeGreaterThan(0);
    await route.fulfill({ json: { success: true, error: null, status: 'ready', data: rigs.map(({ id, slug, name }) => ({
      rig: { id, name, revision: 1 }, catalog_slug: slug, catalog_name: name,
      status: { rig_id: id, session_id: 'session', reported_at_ms: now, received_at_ms: now,
        payload: { phase: 'exposing', pointing: { ra_degrees: place.ra, dec_degrees: place.dec } } },
      status_age_ms: 0, status_stale: false, connectivity: { state: 'online', last_contact_ms: now, age_ms: 0 },
      report: 'director', sync: null, running: true, exposing: true,
    })) } });
  });
  await page.goto('/#/sky?live=1');
  const map = page.locator('.sky-map');
  const names = page.locator('.sky-rig text');
  await expect(names).toHaveText(['Wide field', 'Long focal length'], { timeout: 15_000 });
  await page.locator('.sky-live').getByRole('button', { name: /Wide field/ }).click();
  await expect(map).toHaveAttribute('data-zoom', '4.00');

  const apart = (a: DOMRect, b: DOMRect) => a.right <= b.left || b.right <= a.left || a.bottom <= b.top || b.bottom <= a.top;
  const boxes = async () => ({
    names: await names.evaluateAll((nodes) => nodes.map((node) => node.getBoundingClientRect().toJSON())) as DOMRect[],
    image: await page.locator('.sky-target[data-target="Alpha M44"]').evaluate((node) => node.getBoundingClientRect().toJSON()) as DOMRect,
    map: await map.evaluate((node) => node.getBoundingClientRect().toJSON()) as DOMRect,
  });
  for (const zoom of ['10.24', '16.38', '26.21']) {
    while ((await map.getAttribute('data-zoom')) !== zoom) await page.getByRole('button', { name: 'Zoom in' }).click();
    const at = await boxes();
    expect(at.image.width).toBeGreaterThan(50);
    expect(apart(at.names[0], at.names[1])).toBe(true);
    for (const name of at.names) {
      expect(apart(name, at.image), `the name and the image at ${zoom}×`).toBe(true);
      expect(name.top).toBeGreaterThanOrEqual(at.map.top);
      expect(name.bottom).toBeLessThanOrEqual(at.map.bottom);
    }
  }
});

test('Stack on top chooses which of two overlapping stacks is drawn and is under the pointer', async ({ page }) => {
  const picture = (color: string) =>
    `data:image/svg+xml,${encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" width="300" height="200"><rect width="300" height="200" fill="${color}"/></svg>`)}`;
  await page.route('**/sky/coverage', async (route) => {
    const response = await route.fetch();
    const body = await response.json();
    // Both targets in the middle of the map, turned against each other.
    body.data.targets.forEach((target: Record<string, unknown>, index: number) => Object.assign(target, {
      ra_deg: 180, dec_deg: 0,
      footprint: { width_deg: 3, height_deg: 2, rotation_deg: index * 60, source: 'solved', vertices: null },
      preview: { url: picture(index === 0 ? 'teal' : 'maroon'), width: 300, height: 200, kind: index === 0 ? 'color' : 'mono', filter: 'Ha', wcs: null },
    }));
    await route.fulfill({ response, json: body });
  });
  await page.goto('/#/sky');
  const map = page.locator('.sky-map');
  await expect(map).toBeVisible({ timeout: 15_000 });
  const choice = page.getByRole('radiogroup', { name: 'Stack on top' });
  await expect(choice).toHaveCount(0);
  const zoomIn = page.getByRole('button', { name: 'Zoom in' });
  for (let step = 0; step < 6; step += 1) await zoomIn.click();

  const stacks = choice.getByRole('radio');
  await expect(stacks).toHaveCount(2);
  const top = page.locator('.sky-stacks image').last();
  const shown = await top.getAttribute('href');
  await expect(stacks.nth(1)).toHaveAttribute('aria-checked', 'true');

  await stacks.nth(0).click();
  await expect(stacks.nth(0)).toHaveAttribute('aria-checked', 'true');
  await expect(stacks.nth(1)).toHaveAttribute('aria-checked', 'false');
  await expect(top).not.toHaveAttribute('href', shown!);
  const name = (await stacks.nth(0).textContent())!.split(' · ')[0];

  // The stack on top is also the one under the pointer, and stays on top
  // after a visit to another view.
  await map.hover();
  await expect(page.locator('.sky-card-title')).toHaveText(name);
  await page.getByRole('button', { name: 'Library', exact: true }).click();
  await page.getByRole('button', { name: 'Sky', exact: true }).click();
  await expect(stacks.nth(0)).toHaveAttribute('aria-checked', 'true', { timeout: 15_000 });
});

test('the sky remembers its turn and zoom while you are away in another view', async ({ page }) => {
  await page.goto('/#/sky');
  const map = page.locator('.sky-map');
  await expect(map).toBeVisible({ timeout: 15_000 });
  await page.getByRole('button', { name: 'Zoom in' }).click();
  await page.getByRole('button', { name: 'Zoom in' }).click();
  await expect(map).toHaveAttribute('data-zoom', '2.56');
  await dragMap(page, 1 / 8, 1 / 8);
  await expect(map).not.toHaveAttribute('data-center', '180.0,0.0');
  await page.getByRole('radio', { name: 'Galactic' }).click();
  await expect(map).toHaveAttribute('data-zoom', '1.00');
  await page.getByRole('button', { name: 'Zoom in' }).click();

  await page.getByRole('button', { name: 'Library', exact: true }).click();
  await expect(page).toHaveURL(/#\/(\?|$)/);
  await page.getByRole('button', { name: 'Sky', exact: true }).click();
  await expect(page.locator('.sky-map')).toBeVisible({ timeout: 15_000 });
  await expect(page.locator('.sky-map')).toHaveAttribute('data-zoom', '1.60');
  await expect(page.locator('.sky-map')).toHaveAttribute('aria-label', /galactic/);
  await expect(page.getByRole('radio', { name: 'Galactic' })).toHaveAttribute('aria-checked', 'true');
});

test('the globe turns when dragged and the flat map spins its central meridian', async ({ page }) => {
  await page.goto('/#/sky');
  const map = page.locator('.sky-map');
  await expect(map).toBeVisible({ timeout: 15_000 });
  await expect(map).toHaveAttribute('data-center', '180.0,0.0');

  const dustBefore = await page.locator('.sky-stars circle').first().getAttribute('cx');
  await dragMap(page, 1 / 4, 0);
  await expect(map).toHaveAttribute('data-center', '270.0,0.0');
  // The stars turn with the sky: nothing on the map stays put.
  expect(await page.locator('.sky-stars circle').first().getAttribute('cx')).not.toBe(dustBefore);
  // A vertical drag tilts the flat map too: the viewer is inside the sphere.
  await dragMap(page, 0, 1 / 4);
  await expect(map).toHaveAttribute('data-center', '270.0,45.0');
  // Zoomed in, a drag still turns the sky rather than sliding a picture.
  await page.getByRole('button', { name: 'Zoom in' }).click();
  await expect(map).toHaveAttribute('data-zoom', '1.60');
  await dragMap(page, -1 / 8, 0);
  await expect(map).toHaveAttribute('data-center', /^241\.9,45\.0$/);
  await page.getByRole('button', { name: 'Whole sky' }).click();
  await expect(map).toHaveAttribute('data-center', '180.0,0.0');

  await page.getByRole('radio', { name: 'Globe' }).click();
  await expect(map).toHaveAttribute('data-center', '180.0,25.0');
  await dragMap(page, 0, -1 / 4);
  await expect(map).toHaveAttribute('data-center', '180.0,-5.0');
  await expect(page.locator('.sky-target')).toHaveCount(2);

  await page.getByRole('button', { name: 'Whole sky' }).click();
  await expect(map).toHaveAttribute('data-center', '180.0,25.0');
});
