import { expect, test, type Page, type Route } from '@playwright/test';
import type { ScoredSequence, TargetFilterRollup } from '../src/api/types';
import {
  registerFixtureDb,
  resetDatabases,
  waitForCacheReady,
} from './helpers';
import { jobRow, stubJobs } from './jobRows';

let dbId: string;

function compactTargetFilterRollup(sequence: ScoredSequence): TargetFilterRollup {
  return {
    target_id: sequence.target_id,
    target_name: sequence.target_name,
    filter_name: sequence.filter_name,
    session_start: sequence.session_start,
    session_end: sequence.session_end,
    image_count: sequence.image_count,
    unavailable_image_count: 0,
    images: sequence.images.map(image => ({
      image_id: image.image_id,
      quality_score: image.quality_score,
      normalized_metrics: image.normalized_metrics,
      details: image.details,
    })),
    summary: sequence.summary,
  };
}

test.beforeEach(async ({ request }) => {
  await resetDatabases(request);
  const entry = await registerFixtureDb(request, {
    name: 'Imaging Rig e2e',
    slug: 'imaging-rig-e2e',
  });
  dbId = entry.id;
  // Wait for the background cache refresh to settle so has_files flips true
  // and the image-grid action becomes available on the overview.
  await waitForCacheReady(request, dbId);
});

test('overview groups projects by activity and labels their database', async ({
  page,
}) => {
  await page.goto('/');
  await expect(page.getByRole('heading', { name: 'Earlier work' })).toBeVisible({
    timeout: 15_000,
  });
  await expect(page.getByText('Imaging Rig e2e')).toHaveCount(2);
  await expect(
    page.getByRole('button', { name: 'Open Project Alpha image grid' })
  ).toBeVisible();
  await expect(
    page.getByRole('button', { name: 'Open Project Beta image grid' })
  ).toBeVisible();
});

test('open a project image grid from overview with the correct DB scope', async ({
  page,
}) => {
  await page.goto('/');
  await expect(page.getByRole('heading', { name: 'Earlier work' })).toBeVisible({
    timeout: 15_000,
  });

  await page
    .getByRole('button', { name: 'Open Project Alpha image grid' })
    .click();

  // URL carries both the db slug and a project id atomically.
  await expect(page).toHaveURL(/[#?].*db=imaging-rig-e2e/);
  await expect(page).toHaveURL(/[#?].*project=\d+/);

  // With auto-expand on first data arrival, the cards mount directly.
  const firstCard = page.locator('.image-card').first();
  await expect(firstCard).toBeVisible({ timeout: 15_000 });
});

test('combined project tree expands and finds targets as the user types', async ({ page }) => {
  await page.goto(`/#/grid?db=${encodeURIComponent(dbId)}&project=1`);
  await expect(page.locator('.image-card')).toHaveCount(3, { timeout: 15_000 });

  await page.locator('#scope-select').click();
  const picker = page.getByRole('dialog', { name: 'Choose a project or target' });
  await expect(picker).toBeVisible();
  const stackingLayers = await page.evaluate(() => ({
    header: Number.parseInt(getComputedStyle(document.querySelector('.app-header')!).zIndex, 10),
    controls: Number.parseInt(
      getComputedStyle(document.querySelector('.image-controls.sticky')!).zIndex,
      10
    ),
  }));
  expect(stackingLayers.header).toBeGreaterThan(stackingLayers.controls);
  await expect(picker.getByRole('button', { name: /^Alpha M44/ })).toBeVisible();
  await expect(picker.locator('[aria-current="true"]')).toHaveCount(1);
  await expect(picker.getByRole('button', { name: /^All images/ })).toHaveAttribute(
    'aria-current',
    'true'
  );

  const search = page.getByLabel('Search projects or targets');
  await search.fill('Beta Field');
  const betaProject = picker.getByRole('button', { name: /^Project Beta/ });
  await expect(betaProject).toBeVisible();
  await expect(picker.getByRole('button', { name: /^Project Alpha/ })).toHaveCount(0);
  await expect(betaProject).toHaveAttribute('aria-expanded', 'true');
  await betaProject.click();
  await expect(betaProject).toHaveAttribute('aria-expanded', 'false');
  await expect(picker.getByRole('button', { name: /^Beta Field/ })).toHaveCount(0);
  await betaProject.click();
  await picker.getByRole('button', { name: /^Beta Field/ }).click();
  await expect(page).toHaveURL(new RegExp(`db=${dbId}.*project=2.*target=2`));
});

test('combined project tree reports target loading failures', async ({ page }) => {
  await page.route(`**/api/db/${dbId}/targets`, (route) =>
    route.fulfill({ status: 500, json: { success: false, error: 'fixture failure' } })
  );

  await page.goto(`/#/grid?db=${encodeURIComponent(dbId)}&project=1`);
  await expect(page.locator('.image-card')).toHaveCount(3, { timeout: 15_000 });
  await page.locator('#scope-select').click();

  const picker = page.getByRole('dialog', { name: 'Choose a project or target' });
  await expect(picker.getByRole('alert')).toContainText('Some targets could not be loaded.', {
    timeout: 15_000,
  });
  await expect(picker.getByRole('button', { name: 'Retry' })).toBeVisible();
  await expect(picker.getByText('No matching targets.')).toHaveCount(0);
});

test('recent projects rise to a highlighted group', async ({ page }) => {
  const now = Math.floor(Date.now() / 1000);
  await page.route(`**/api/db/${dbId}/projects/overview?with_frames=true`, async (route) => {
    const response = await route.fetch();
    const body = await response.json();
    const beta = body.data.find((project: { id: number }) => project.id === 2);
    beta.date_range.latest = now;
    beta.recent_images[0].acquired_date = now;
    await route.fulfill({ response, json: body });
  });

  await page.goto('/');
  const recentGroup = page.locator('.project-activity-group.is-recent');
  await expect(
    recentGroup.getByRole('heading', { name: 'Last 7 days' })
  ).toBeVisible({ timeout: 15_000 });
  await expect(recentGroup).toContainText('Project Beta');
  await expect(recentGroup).not.toContainText('Project Alpha');
  await expect(recentGroup.getByText('Recent', { exact: true })).toHaveCount(2);
});

test('closed projects stay in collapsed archives', async ({ page }) => {
  const markBetaClosed = async (route: Route) => {
    const response = await route.fetch();
    const body = await response.json();
    body.data.find((project: { id: number }) => project.id === 2).state = 3;
    await route.fulfill({ response, json: body });
  };
  await page.route(`**/api/db/${dbId}/projects/overview?with_frames=true`, markBetaClosed);
  await page.route(`**/api/db/${dbId}/projects?with_frames=true`, markBetaClosed);

  await page.goto('/');
  await expect(
    page.getByRole('button', { name: 'Open Project Alpha image grid' })
  ).toBeVisible({ timeout: 15_000 });
  await expect(
    page.getByRole('button', { name: 'Open Project Beta image grid' })
  ).toHaveCount(0);

  const overviewArchive = page.getByRole('button', { name: /Archived projects.*1/ });
  await expect(overviewArchive).toHaveAttribute('aria-expanded', 'false');
  await overviewArchive.click();
  await expect(page.locator('.project-archive-item')).toContainText('Project Beta');

  await page.goto(`/#/grid?db=${encodeURIComponent(dbId)}&project=1`);
  await page.locator('#scope-select').click();
  const selectorArchive = page.locator('.selector-archive');
  await expect(selectorArchive).not.toHaveAttribute('open', '');
  await selectorArchive.locator('summary').click();
  await expect(
    selectorArchive.getByRole('button', { name: /^Project Beta/ })
  ).toBeVisible();
});

test('direct deep link to the grid loads when ?db= matches a configured DB', async ({
  page,
}) => {
  // Hash-router URLs: /#/grid?... GroupedImageGrid auto-expands its filter
  // groups the first time image data arrives, so a deep link with no
  // `expanded=` param should still show cards.
  await page.goto(`/#/grid?db=${encodeURIComponent(dbId)}&project=1`);
  await expect(page.locator('.image-card').first()).toBeVisible({
    timeout: 15_000,
  });
});

test('the Library keeps the project scope and points back at it', async ({
  page,
}) => {
  await page.goto(`/#/grid?db=${encodeURIComponent(dbId)}&project=1`);
  await expect(page.locator('.image-card').first()).toBeVisible({ timeout: 15_000 });

  await page.getByRole('button', { name: 'Library', exact: true }).click();

  // The project the user left is marked, and the scope stays in the URL.
  const current = page.locator('[data-current-project="true"]');
  await expect(current).toHaveCount(1);
  await expect(current).toContainText('Project Alpha');
  expect(page.url()).toContain(`db=${encodeURIComponent(dbId)}`);
  expect(page.url()).toContain('project=1');

  // Going back to Images returns to the same project rather than an empty view.
  await page.getByRole('button', { name: 'Images', exact: true }).click();
  expect(page.url()).toContain('project=1');
  await expect(page.locator('.image-card').first()).toBeVisible({ timeout: 15_000 });
});

test('session grouping opens the newest time run and keeps its URL state intact', async ({
  page,
}) => {
  await page.goto(
    `/#/sequence?db=${encodeURIComponent(dbId)}&project=1&grouping=session`
  );
  await page.getByRole('button', { name: 'Images', exact: true }).click();

  const sessionHeader = page.locator('.filter-header').first();
  await expect(sessionHeader).toContainText('Alpha M44 · B ·');
  await expect(page.locator('.image-card')).toHaveCount(3);

  // Session labels contain commas. Closing and reopening the group proves the
  // URL-backed expanded key survives round-tripping as one value.
  await sessionHeader.click();
  await expect(page.locator('.image-card')).toHaveCount(0);
  await sessionHeader.click();
  await expect(page.locator('.image-card')).toHaveCount(3);
});

test('multi-select stays active without changing the toolbar height', async ({ page }) => {
  await page.goto(`/#/grid?db=${encodeURIComponent(dbId)}&project=1`);

  const cards = page.locator('.image-card');
  await expect(cards).toHaveCount(3, { timeout: 15_000 });
  const controls = page.locator('.image-controls');
  const before = await controls.boundingBox();
  expect(before).not.toBeNull();

  await cards.nth(0).click();
  const additiveModifier: 'Meta' | 'Control' = process.platform === 'darwin' ? 'Meta' : 'Control';
  await cards.nth(1).click({ modifiers: [additiveModifier] });

  const actions = page.locator('.selection-action-bar');
  await expect(actions).toBeVisible();
  await expect(actions).toContainText('2 selected');
  await expect(actions.getByRole('button', { name: 'Stack selected' })).toBeEnabled();

  const after = await controls.boundingBox();
  expect(after).not.toBeNull();
  expect(after!.height).toBeCloseTo(before!.height, 1);

  // The old filter effect cleared the selection on the next render.
  await page.waitForTimeout(250);
  await expect(actions).toBeVisible();
  await expect(page.locator('.image-card-wrapper.multi-selected')).toHaveCount(2);

  await cards.nth(2).click({ modifiers: ['Shift'] });
  await expect(actions).toContainText('3 selected');
  await expect(page.locator('.image-card-wrapper.multi-selected')).toHaveCount(3);

  // A selection travels to Stacks as the set to stack.
  await actions.getByRole('button', { name: 'Stack selected' }).click();
  await expect(page).toHaveURL(/#\/stacks\?/);
  await expect(page.locator('.stacks-selection')).toContainText('3 images selected in Images');
  await expect(page.locator('.stack-preview-heading p')).toContainText('3 selected images');
  await page.getByRole('button', { name: 'Stack every image instead' }).click();
  await expect(page.locator('.stacks-selection')).toHaveCount(0);
});

test('Grid Shift-click selects a range from a plain-click anchor', async ({ page }) => {
  await page.goto(`/#/grid?db=${encodeURIComponent(dbId)}&project=1`);

  const cards = page.locator('.image-card');
  const wrappers = page.locator('.image-card-wrapper');
  await expect(cards).toHaveCount(3, { timeout: 15_000 });
  await cards.nth(0).click();
  await cards.nth(2).click({ modifiers: ['Shift'] });

  await expect(page.locator('.image-card-wrapper.multi-selected')).toHaveCount(3);
  await expect(page.locator('.selection-action-bar')).toContainText('3 selected');

  await cards.nth(1).click({ modifiers: ['Shift'] });
  await expect(page.locator('.image-card-wrapper.multi-selected')).toHaveCount(2);
  await expect(wrappers.nth(2)).not.toHaveClass(/multi-selected/);
});

test('Grid Shift-click resets an anchor from another project', async ({ page }) => {
  await page.goto(`/#/grid?db=${encodeURIComponent(dbId)}&project=1`);

  const cards = page.locator('.image-card');
  await expect(cards).toHaveCount(3, { timeout: 15_000 });
  await cards.first().click();

  await page.locator('#scope-select').click();
  const picker = page.getByRole('dialog', { name: 'Choose a project or target' });
  const betaProject = picker.locator('.selector-project-tree').filter({ hasText: 'Project Beta' });
  const betaToggle = betaProject.getByRole('button', { name: /^Project Beta/ });
  if (await betaToggle.getAttribute('aria-expanded') === 'false') await betaToggle.click();
  await betaProject.getByRole('button', { name: /^All images/ }).click();

  await expect(page).toHaveURL(new RegExp(`db=${dbId}.*project=2`));
  await expect(cards).toHaveCount(1);
  await cards.first().click({ modifiers: ['Shift'] });
  await expect(page.locator('.image-card-wrapper.multi-selected')).toHaveCount(1);
  await expect(page.locator('.selection-action-bar')).toContainText('1 selected');
});

test('arrow keys move through the image grid', async ({ page }) => {
  await page.setViewportSize({ width: 760, height: 720 });
  await page.goto(
    `/#/grid?db=${encodeURIComponent(dbId)}&project=1&size=300`
  );

  const wrappers = page.locator('.image-card-wrapper');
  await expect(wrappers).toHaveCount(3, { timeout: 15_000 });
  await expect(wrappers.nth(0)).toHaveClass(/current-selection/);

  // At this width the third card is below the first two. Vertical movement
  // follows the nearest card in the next row; horizontal movement follows
  // image order.
  await page.keyboard.press('ArrowDown');
  await expect(wrappers.nth(2)).toHaveClass(/current-selection/);
  const thirdId = await wrappers.nth(2).getAttribute('data-image-id');
  expect(thirdId).not.toBeNull();
  await expect(page).toHaveURL(new RegExp(`current=${thirdId}`));
  await expect(page).not.toHaveURL(/selected=/);
  await expect(page).not.toHaveURL(/(?:groupIndex|imageIndex)=/);

  await page.keyboard.press('ArrowUp');
  await expect(wrappers.nth(0)).toHaveClass(/current-selection/);

  await page.keyboard.press('ArrowRight');
  await expect(wrappers.nth(1)).toHaveClass(/current-selection/);

  await page.keyboard.press('ArrowLeft');
  await expect(wrappers.nth(0)).toHaveClass(/current-selection/);
});

test('Space toggles the current image without losing keyboard selection', async ({ page }) => {
  await page.goto(`/#/grid?db=${encodeURIComponent(dbId)}&project=1`);

  const wrappers = page.locator('.image-card-wrapper');
  await expect(wrappers).toHaveCount(3, { timeout: 15_000 });
  await expect(wrappers.nth(0)).toHaveClass(/current-selection/);

  await page.keyboard.press('Space');
  await expect(wrappers.nth(0)).toHaveClass(/multi-selected/);

  await page.keyboard.press('ArrowRight');
  await expect(wrappers.nth(1)).toHaveClass(/current-selection/);
  await expect(wrappers.nth(0)).toHaveClass(/multi-selected/);

  await page.keyboard.press('Space');
  await expect(page.locator('.image-card-wrapper.multi-selected')).toHaveCount(2);
  await expect(page.locator('.selection-action-bar')).toContainText('2 selected');

  await page.keyboard.press('Space');
  await expect(wrappers.nth(1)).not.toHaveClass(/multi-selected/);
  await expect(wrappers.nth(0)).toHaveClass(/multi-selected/);
});

test('focused grid controls keep arrow and Space keystrokes', async ({ page }) => {
  await page.goto(`/#/grid?db=${encodeURIComponent(dbId)}&project=1`);

  const wrappers = page.locator('.image-card-wrapper');
  await expect(wrappers).toHaveCount(3, { timeout: 15_000 });
  await expect(wrappers.nth(0)).toHaveClass(/current-selection/);

  const search = page.getByLabel('Search', { exact: true });
  await search.focus();
  await page.keyboard.press('ArrowRight');
  await page.keyboard.press('Space');

  await expect(search).toHaveValue(' ');
  await expect(wrappers.nth(0)).toHaveClass(/current-selection/);
  await expect(page.locator('.image-card-wrapper.multi-selected')).toHaveCount(0);
});

test('image-ID cursor and selection survive regrouping and reload', async ({ page }) => {
  await page.goto(`/#/grid?db=${encodeURIComponent(dbId)}&project=1`);

  const wrappers = page.locator('.image-card-wrapper');
  await expect(wrappers).toHaveCount(3, { timeout: 15_000 });
  const firstId = await wrappers.nth(0).getAttribute('data-image-id');
  const secondId = await wrappers.nth(1).getAttribute('data-image-id');
  expect(firstId).not.toBeNull();
  expect(secondId).not.toBeNull();

  await page.keyboard.press('Space');
  await page.keyboard.press('ArrowRight');
  await page.keyboard.press('Space');
  await expect(page.locator('.image-card-wrapper.multi-selected')).toHaveCount(2);

  // Grouping is under View, with the other display settings.
  await page.getByRole('button', { name: 'View', exact: true }).click();
  await page.getByLabel('Group', { exact: true }).selectOption('session');
  const current = page.locator(`[data-image-id="${secondId}"]`);
  await expect(current).toHaveClass(/current-selection/);
  await expect(page.locator(`[data-image-id="${firstId}"]`)).toHaveClass(/multi-selected/);
  await expect(current).toHaveClass(/multi-selected/);

  await page.reload();
  await expect(page.locator('.image-card-wrapper')).toHaveCount(3, { timeout: 15_000 });
  await expect(current).toHaveClass(/current-selection/);
  await expect(page.locator('.image-card-wrapper.multi-selected')).toHaveCount(2);
});

test('grid shortcuts do not leak into the detail overlay', async ({ page }) => {
  await page.goto(`/#/grid?db=${encodeURIComponent(dbId)}&project=1`);

  const wrappers = page.locator('.image-card-wrapper');
  await expect(wrappers).toHaveCount(3, { timeout: 15_000 });
  const firstId = await wrappers.nth(0).getAttribute('data-image-id');
  const secondId = await wrappers.nth(1).getAttribute('data-image-id');
  expect(firstId).not.toBeNull();
  expect(secondId).not.toBeNull();

  await page.keyboard.press('Enter');
  await expect(page).toHaveURL(new RegExp(`#/detail/${firstId}`));

  await page.keyboard.press('Space');
  await expect(page).not.toHaveURL(/selected=/);

  await page.keyboard.press('ArrowRight');
  await expect(page).toHaveURL(new RegExp(`#/detail/${secondId}`));
  await expect(page).toHaveURL(new RegExp(`current=${firstId}`));
});

// A key can reach the page after the router has changed the URL but before
// React has drawn the view that URL names. These tests press their second
// key at exactly that moment: in a microtask queued by the history call that
// moves to `urlPattern`. The view the URL names must already be listening.
async function pressWhenUrlChanges(page: Page, urlPattern: RegExp, keys: string[]) {
  await page.evaluate(({ source, flags, keys }) => {
    const pattern = new RegExp(source, flags);
    const press = (key: string) => {
      const code = key === ' ' ? 'Space' : key.length === 1 ? `Key${key.toUpperCase()}` : key;
      const target = document.activeElement ?? document.body;
      for (const type of ['keydown', 'keyup']) {
        target.dispatchEvent(new KeyboardEvent(type, { key, code, bubbles: true, cancelable: true }));
      }
    };
    const originals = { pushState: history.pushState, replaceState: history.replaceState };
    for (const name of ['pushState', 'replaceState'] as const) {
      history[name] = function (this: History, ...args: Parameters<History['pushState']>) {
        originals[name].apply(this, args);
        if (pattern.test(location.href)) {
          history.pushState = originals.pushState;
          history.replaceState = originals.replaceState;
          queueMicrotask(() => keys.forEach(press));
        }
      };
    }
  }, { source: urlPattern.source, flags: urlPattern.flags, keys });
}

test('an arrow pressed as the detail opens goes to the detail', async ({ page }) => {
  await page.goto(`/#/grid?db=${encodeURIComponent(dbId)}&project=1`);

  const wrappers = page.locator('.image-card-wrapper');
  await expect(wrappers).toHaveCount(3, { timeout: 15_000 });
  const firstId = await wrappers.nth(0).getAttribute('data-image-id');
  const secondId = await wrappers.nth(1).getAttribute('data-image-id');

  await pressWhenUrlChanges(page, /#\/detail\//, ['ArrowRight']);
  await page.keyboard.press('Enter');

  await expect(page).toHaveURL(new RegExp(`#/detail/${secondId}\\?`));
  await expect(page).toHaveURL(new RegExp(`current=${firstId}`));
});

test('arrows pressed back to back each move the detail one image', async ({ page }) => {
  await page.goto(`/#/grid?db=${encodeURIComponent(dbId)}&project=1`);

  const wrappers = page.locator('.image-card-wrapper');
  await expect(wrappers).toHaveCount(3, { timeout: 15_000 });
  const [firstId, secondId, thirdId] = await Promise.all(
    [0, 1, 2].map(index => wrappers.nth(index).getAttribute('data-image-id')),
  );
  await wrappers.nth(0).locator('.image-card').dblclick();
  await expect(page).toHaveURL(new RegExp(`#/detail/${firstId}\\?`));
  await expect(page.locator('.image-detail-overlay')).toBeVisible();

  await pressWhenUrlChanges(page, new RegExp(`#/detail/${secondId}\\?`), ['ArrowRight']);
  await page.keyboard.press('ArrowRight');

  await expect(page).toHaveURL(new RegExp(`#/detail/${thirdId}\\?`));
});

test('an arrow pressed as the detail closes moves the grid cursor', async ({ page }) => {
  await page.goto(`/#/grid?db=${encodeURIComponent(dbId)}&project=1`);

  const wrappers = page.locator('.image-card-wrapper');
  await expect(wrappers).toHaveCount(3, { timeout: 15_000 });
  const firstId = await wrappers.nth(0).getAttribute('data-image-id');
  const secondId = await wrappers.nth(1).getAttribute('data-image-id');
  await page.keyboard.press('Enter');
  await expect(page).toHaveURL(new RegExp(`#/detail/${firstId}\\?`));
  await expect(page.locator('.image-detail-overlay')).toBeVisible();

  await pressWhenUrlChanges(page, /#\/grid\?/, ['ArrowRight']);
  await page.keyboard.press('Escape');

  await expect(wrappers.nth(1)).toHaveClass(/current-selection/);
  await expect(page).toHaveURL(new RegExp(`#/grid\\?.*current=${secondId}`));
  await expect(page.locator('.image-detail-overlay')).toHaveCount(0);
});

test('an arrow pressed as Compare opens moves its right image', async ({ page }) => {
  await page.goto(`/#/grid?db=${encodeURIComponent(dbId)}&project=1`);

  const wrappers = page.locator('.image-card-wrapper');
  await expect(wrappers).toHaveCount(3, { timeout: 15_000 });
  const [firstId, , thirdId] = await Promise.all(
    [0, 1, 2].map(index => wrappers.nth(index).getAttribute('data-image-id')),
  );

  await pressWhenUrlChanges(page, /#\/compare\//, ['ArrowRight']);
  await page.keyboard.press('c');

  await expect(page).toHaveURL(new RegExp(`#/compare/${firstId}/${thirdId}\\?`));
});

test('an arrow pressed as the detail opens from Sequence stays in the detail', async ({ page }) => {
  await page.goto(
    `/#/sequence?db=${encodeURIComponent(dbId)}&project=1&target=1`
  );

  const cards = page.locator('.sequence-image-card');
  await expect(cards).toHaveCount(3, { timeout: 15_000 });
  const secondId = await cards.nth(1).getAttribute('data-card-image-id');

  await pressWhenUrlChanges(page, /#\/detail\//, ['ArrowRight']);
  await cards.nth(0).dblclick();

  await expect(page).toHaveURL(new RegExp(`#/detail/${secondId}\\?`));
  await expect(page.locator('.image-detail-overlay')).toBeVisible();

  await pressWhenUrlChanges(page, /#\/sequence\?/, ['ArrowRight']);
  await page.keyboard.press('Escape');

  await expect(page).toHaveURL(/#\/sequence\?/);
  await expect(cards.nth(2)).toHaveClass(/current-selection/);
  await expect(page.locator('.image-detail-overlay')).toHaveCount(0);
});

test('sequence mode uses arrows and Space for the same keyboard selection flow', async ({ page }) => {
  await page.goto(
    `/#/sequence?db=${encodeURIComponent(dbId)}&project=1&target=1`
  );

  const cards = page.locator('.sequence-image-card');
  await expect(cards).toHaveCount(3, { timeout: 15_000 });
  await expect(cards.nth(0)).toHaveClass(/current-selection/);

  await page.keyboard.press('Space');
  await expect(cards.nth(0)).toHaveClass(/selected/);

  await page.keyboard.press('ArrowRight');
  await expect(cards.nth(1)).toHaveClass(/current-selection/);
  await expect(cards.nth(0)).toHaveClass(/selected/);

  await page.keyboard.press('Space');
  await expect(page.locator('.sequence-image-card.selected')).toHaveCount(2);

  await page.keyboard.press('ArrowLeft');
  await expect(cards.nth(0)).toHaveClass(/current-selection/);
});

test('Sequence opens the only target in a project', async ({ page }) => {
  await page.goto(`/#/sequence?db=${encodeURIComponent(dbId)}&project=1`);

  await expect(page).toHaveURL(/target=1/);
  await expect(page.locator('.sequence-image-card')).toHaveCount(3, { timeout: 15_000 });
});

test('Sequence keeps the current Grid image and opens its session', async ({ page }) => {
  await page.goto(`/#/grid?db=${encodeURIComponent(dbId)}&project=1&size=300`);
  const gridCards = page.locator('.image-card-wrapper');
  await expect(gridCards).toHaveCount(3, { timeout: 15_000 });
  const chosenId = await gridCards.nth(1).getAttribute('data-image-id');
  expect(chosenId).not.toBeNull();
  await gridCards.nth(1).click();

  await page.getByRole('button', { name: 'Sequence', exact: true }).click();

  await expect(page).toHaveURL(/target=1/);
  await expect(page).toHaveURL(new RegExp(`current=${chosenId}`));
  await expect(
    page.locator(`.sequence-image-card[data-card-image-id="${chosenId}"]`)
  ).toHaveClass(/current-selection/);
});

test('Sequence keeps a Grid selection that spans session tabs', async ({ page }) => {
  const secondSessionStart = Math.floor(Date.UTC(2026, 3, 17, 0, 25, 0) / 1000);
  await page.route(`**/api/db/${dbId}/analysis/sequence*`, async (route) => {
    const response = await route.fetch();
    const body = await response.json() as {
      data: {
        sequences: ScoredSequence[];
        target_filter_rollups?: TargetFilterRollup[];
      };
    };
    const original = body.data.sequences[0];
    const [firstImage, ...laterImages] = original.images;
    body.data.target_filter_rollups = [compactTargetFilterRollup(original)];
    body.data.sequences = [
      {
        ...original,
        image_count: 1,
        images: [firstImage],
      },
      {
        ...original,
        session_start: secondSessionStart,
        session_end: secondSessionStart + 132,
        image_count: laterImages.length,
        images: laterImages,
      },
    ];
    await route.fulfill({ response, json: body });
  });

  await page.goto(`/#/grid?db=${encodeURIComponent(dbId)}&project=1`);
  const gridCards = page.locator('.image-card-wrapper');
  await expect(gridCards).toHaveCount(3, { timeout: 15_000 });
  await gridCards.nth(0).click();
  const additiveModifier: 'Meta' | 'Control' = process.platform === 'darwin' ? 'Meta' : 'Control';
  await gridCards.nth(2).click({ modifiers: [additiveModifier] });
  await expect(page.locator('.image-card-wrapper.multi-selected')).toHaveCount(2);

  await page.getByRole('button', { name: 'Sequence', exact: true }).click();

  await expect(page.locator('.sequence-tab')).toHaveCount(3, { timeout: 15_000 });
  await expect(page.locator('.sequence-tab-selection-count')).toHaveCount(3);
  await expect(page.locator('.sequence-selection-bar')).toContainText('2 selected');
  await expect(page.locator('.sequence-image-card.selected')).toHaveCount(1);
  await expect(page.locator('.sequence-tab').nth(2)).toHaveAttribute('aria-pressed', 'true');

  await page.getByRole('button', { name: /All sessions/ }).click();
  await expect(page.locator('.sequence-image-card')).toHaveCount(3);
  await expect(page.locator('.sequence-score-context')).toContainText(
    'matching capture settings across all sessions'
  );
  await expect(page).toHaveURL(/scoreScope=target-filter%3A/);
});

test('Sequence vertical arrows follow the rendered thumbnail grid', async ({ page }) => {
  await page.setViewportSize({ width: 760, height: 720 });
  await page.goto(
    `/#/sequence?db=${encodeURIComponent(dbId)}&project=1&target=1&size=300`
  );

  const cards = page.locator('.sequence-image-card');
  await expect(cards).toHaveCount(3, { timeout: 15_000 });
  await expect(cards.nth(0)).toHaveClass(/current-selection/);

  await page.keyboard.press('ArrowDown');
  await expect(cards.nth(2)).toHaveClass(/current-selection/);
  await page.keyboard.press('ArrowUp');
  await expect(cards.nth(0)).toHaveClass(/current-selection/);
});

test('Sequence Shift-click selects a visible range', async ({ page }) => {
  await page.goto(
    `/#/sequence?db=${encodeURIComponent(dbId)}&project=1&target=1`
  );

  const cards = page.locator('.sequence-image-card');
  await expect(cards).toHaveCount(3, { timeout: 15_000 });
  await cards.nth(2).click({ modifiers: ['Shift'] });

  await expect(page.locator('.sequence-image-card.selected')).toHaveCount(3);
  await expect(page.locator('.sequence-selection-bar')).toContainText('3 selected');

  await cards.nth(1).click({ modifiers: ['Shift'] });
  await expect(page.locator('.sequence-image-card.selected')).toHaveCount(2);
  await expect(cards.nth(2)).not.toHaveClass(/selected/);
});

test('Sequence keeps flagged image thumbnails at full opacity', async ({ page }) => {
  await page.route(`**/api/db/${dbId}/analysis/sequence*`, async (route) => {
    const response = await route.fetch();
    const body = await response.json();
    body.data.sequences[0].images[0].quality_score = 0.2;
    body.data.sequences[0].images[0].category = 'likely_clouds';
    await route.fulfill({ response, json: body });
  });
  await page.goto(
    `/#/sequence?db=${encodeURIComponent(dbId)}&project=1&target=1`
  );

  const flaggedCard = page.locator('.sequence-image-card.below-threshold').first();
  await expect(flaggedCard).toBeVisible({ timeout: 15_000 });
  await expect(flaggedCard).toHaveCSS('opacity', '1');
});

test('Sequence shows long score reasons in a popover without resizing the card', async ({ page }) => {
  // The reason button is on the full card; small cards are simplified.
  await page.addInitScript(() => {
    window.localStorage.setItem(
      'psf-guard.display-preferences',
      JSON.stringify({ sequenceSimplifyCards: 'off' })
    );
  });
  const reason = 'Star count and background are outside the normal range for matching capture settings across all available sessions.';
  await page.route(`**/api/db/${dbId}/analysis/sequence*`, async (route) => {
    const response = await route.fetch();
    const body = await response.json();
    body.data.sequences[0].images[0].details = reason;
    await route.fulfill({ response, json: body });
  });
  await page.goto(
    `/#/sequence?db=${encodeURIComponent(dbId)}&project=1&target=1`
  );

  const card = page.locator('.sequence-image-card').first();
  await expect(card).toBeVisible({ timeout: 15_000 });
  const before = await card.boundingBox();
  await card.getByRole('button', { name: 'Show quality reason' }).click();

  const popover = page.getByRole('dialog', { name: 'Quality reason' });
  await expect(popover).toContainText(reason);
  const after = await card.boundingBox();
  expect(after?.height).toBeCloseTo(before?.height ?? 0, 2);

  await popover.getByRole('button', { name: 'Close quality reason' }).click();
  await expect(popover).not.toBeVisible();
});

test('quality reasons remain available in Grid and image details', async ({ page }) => {
  const reviewReason = 'Tracking error: elongated stars';
  const evidence = 'HFR and eccentricity are poor compared with this capture sequence.';
  let perImageQualityRequests = 0;
  page.on('request', (request) => {
    if (request.url().includes('/analysis/image/')) perImageQualityRequests += 1;
  });
  await page.route(`**/api/db/${dbId}/analysis/sequence*`, async (route) => {
    const response = await route.fetch();
    const body = await response.json();
    body.data.sequences[0].images[0].regrade_reason = reviewReason;
    body.data.sequences[0].images[0].details = evidence;
    await route.fulfill({ response, json: body });
  });

  await page.goto(`/#/grid?db=${encodeURIComponent(dbId)}&project=1`);
  const card = page.locator('[data-card-image-id="1"]');
  await expect(card).toBeVisible({ timeout: 15_000 });
  await card.getByRole('button', { name: 'Show quality reason' }).click();
  const popover = page.getByRole('dialog', { name: 'Quality reason' });
  await expect(popover).toContainText(reviewReason);
  await expect(popover).toContainText(evidence);
  await popover.getByRole('button', { name: 'Close quality reason' }).click();

  await card.dblclick();
  const detail = page.locator('.detail-quality-analysis');
  await expect(detail.getByRole('heading', { name: 'Quality analysis' })).toBeVisible();
  await expect(detail).toContainText(reviewReason);
  await expect(detail).toContainText(evidence);
  expect(perImageQualityRequests).toBe(0);
});

test('All Projects loads scores without starting a quality scan', async ({
  page,
}) => {
  let sequenceRequests = 0;
  let qualityScanStarts = 0;
  let databaseScope = false;
  page.on('request', (request) => {
    if (request.url().includes('/analysis/sequence')) {
      sequenceRequests += 1;
      databaseScope = new URL(request.url()).searchParams.get('all_projects') === 'true';
    }
    if (request.url().includes('/analysis/quality-scan') && request.method() === 'POST') {
      qualityScanStarts += 1;
    }
  });

  await page.goto(`/#/grid?db=${encodeURIComponent(dbId)}`);
  await expect(page.locator('.image-card')).toHaveCount(4, { timeout: 15_000 });
  const state = page.locator('.grid-quality-state');
  await expect(state).toHaveText('Quality: 4 scored');
  await expect(page.locator('.image-card .quality-badge')).toHaveCount(4);
  expect(sequenceRequests).toBe(1);
  expect(databaseScope).toBe(true);
  expect(qualityScanStarts).toBe(0);
});

test('Grid starts target quality analysis and keeps progress in the global header', async ({
  page,
}) => {
  await page.setViewportSize({ width: 420, height: 900 });
  let running = false;
  let posted: Record<string, unknown> | null = null;
  const runningStatus = () => ({
    success: true,
    data: {
      started: true,
      progress: {
        running: true,
        stage: 'astrometry',
        target_id: 1,
        filter_name: null,
        total: 3,
        processed: 1,
        skipped_cached: 0,
        spatial_processed: 3,
        astrometry_processed: 1,
        solved: 1,
        solve_failed: 0,
        operational_errors: 0,
        errors: 0,
        current_file: 'alpha-2.fits',
        started_at: Math.floor(Date.now() / 1000),
        finished_at: null,
        last_error: null,
      },
      cached_count: 3,
    },
    error: null,
    status: 'ready',
  });
  await page.route(`**/api/db/${dbId}/analysis/quality-scan*`, async (route) => {
    if (route.request().method() === 'POST') {
      posted = route.request().postDataJSON();
      running = true;
      await route.fulfill({ json: runningStatus() });
      return;
    }
    if (running) {
      await route.fulfill({ json: runningStatus() });
      return;
    }
    if (new URL(route.request().url()).searchParams.has('target_id')) {
      const status = runningStatus();
      status.data.started = false;
      status.data.progress.running = false;
      Object.assign(status.data, {
        scope: {
          target_id: 1,
          filter_name: null,
          total_frames: 3,
          pending_frames: 1,
          new_frames: 1,
          outdated_frames: 0,
          needs_analysis: true,
        },
      });
      await route.fulfill({ json: status });
      return;
    }
    await route.continue();
  });

  // The job list, as the server builds it from the scan above.
  await stubJobs(page, () => (running
    ? [jobRow({
        key: `scan:${dbId}`, kind: 'quality', title: 'Analyzing quality', scope: 'Imaging Rig e2e',
        detail: 'Solving 1/3 frames', percent: 100 / 3, hint: 'alpha-2.fits',
        link: { view: 'sequence', db: dbId, project: 1, target: 1 },
      })]
    : []));

  await page.goto(`/#/grid?db=${encodeURIComponent(dbId)}&project=1&target=1`);
  const analyzeQuality = page.getByRole('button', { name: 'Analyze Quality' });
  await expect(analyzeQuality).toHaveCSS('white-space', 'nowrap');
  const buttonFitsToolbar = await analyzeQuality.evaluate((button) => {
    const toolbar = button.closest('.view-toolbar-tools');
    if (!toolbar) return false;
    const buttonBounds = button.getBoundingClientRect();
    const toolbarBounds = toolbar.getBoundingClientRect();
    return buttonBounds.left >= toolbarBounds.left
      && buttonBounds.right <= toolbarBounds.right;
  });
  expect(buttonFitsToolbar).toBe(true);
  await analyzeQuality.click();

  await expect.poll(() => posted).toMatchObject({ target_id: 1 });
  // The header keeps the job to a small chip; hovering it opens the queue.
  const activity = page.getByRole('button', { name: /Background jobs/ });
  const queue = page.getByRole('region', { name: 'Background jobs' });
  await expect(activity).toContainText('1 running');
  await activity.hover();
  await expect(queue).toContainText('Analyzing quality');
  await expect(queue).toContainText('Solving 1/3 frames');

  // The open queue can lie over the views; moving the pointer away puts it
  // away. (Escape does too, but only while the chip has focus.)
  await page.mouse.move(10, 600);
  await expect(queue).toBeHidden();
  await page.getByRole('button', { name: 'Sequence' }).click();
  await activity.hover();
  await expect(queue).toContainText('Analyzing quality');
});

test('Grid selection marker leaves the quality score visible', async ({ page }) => {
  await page.goto(`/#/grid?db=${encodeURIComponent(dbId)}`);

  const cards = page.locator('.image-card');
  await expect(cards).toHaveCount(4, { timeout: 15_000 });
  await expect(page.locator('.image-card .quality-badge')).toHaveCount(4);
  await cards.nth(0).click();

  const selected = page.locator('.image-card-wrapper.multi-selected');
  await expect(selected).toHaveCount(1);
  const gap = await selected.evaluate((wrapper) => {
    const marker = getComputedStyle(wrapper, '::after');
    const wrapperBounds = wrapper.getBoundingClientRect();
    const scoreBounds = wrapper.querySelector('.quality-badge')!.getBoundingClientRect();
    const markerLeft = wrapperBounds.right
      - Number.parseFloat(marker.right)
      - Number.parseFloat(marker.width);
    return markerLeft - scoreBounds.right;
  });

  expect(gap).toBeGreaterThanOrEqual(4);
});

test('Sequence chart Shift-click selects a visible range', async ({ page }) => {
  await page.goto(
    `/#/sequence?db=${encodeURIComponent(dbId)}&project=1&target=1`
  );

  const bars = page.locator('.sequence-timeline rect[data-image-id]');
  await expect(bars).toHaveCount(3, { timeout: 15_000 });
  await bars.nth(0).click();
  await bars.nth(2).click({ modifiers: ['Shift'] });

  await expect(page.locator('.sequence-image-card.selected')).toHaveCount(3);
  await expect(page.locator('.sequence-selection-bar')).toContainText('3 selected');
});

test('many Sequence tabs wrap into a stable grid without horizontal scrolling', async ({ page }) => {
  await page.route(`**/api/db/${dbId}/analysis/sequence*`, async (route) => {
    const response = await route.fetch();
    const body = await response.json() as {
      data: {
        sequences: ScoredSequence[];
        target_filter_rollups?: TargetFilterRollup[];
      };
    };
    const template = body.data.sequences[0];
    body.data.sequences = Array.from({ length: 12 }, (_, sequenceIndex) => ({
      ...template,
      session_start: template.session_start - sequenceIndex * 86_400,
      session_end: template.session_end - sequenceIndex * 86_400,
      images: template.images.map((image, imageIndex) => ({
        ...image,
        image_id: 1_000 + sequenceIndex * 10 + imageIndex,
      })),
    }));
    const rollupImages = body.data.sequences.flatMap(sequence => sequence.images);
    body.data.target_filter_rollups = [compactTargetFilterRollup({
      ...template,
      session_start: body.data.sequences.at(-1)?.session_start,
      image_count: rollupImages.length,
      images: rollupImages,
    })];
    await route.fulfill({ response, json: body });
  });
  await page.setViewportSize({ width: 760, height: 720 });
  await page.goto(`/#/sequence?db=${encodeURIComponent(dbId)}&project=1&target=1`);

  const tabs = page.locator('.sequence-tab');
  await expect(tabs).toHaveCount(13, { timeout: 15_000 });
  const before = await tabs.evaluateAll(elements => elements.map(element => ({
    top: element.getBoundingClientRect().top,
    width: element.getBoundingClientRect().width,
  })));
  expect(new Set(before.map(tab => Math.round(tab.top))).size).toBeGreaterThan(1);

  await tabs.last().click();
  await expect(tabs.last()).toHaveAttribute('aria-pressed', 'true');
  const after = await tabs.evaluateAll(elements => elements.map(element => ({
    top: element.getBoundingClientRect().top,
    width: element.getBoundingClientRect().width,
  })));
  expect(after.map(tab => Math.round(tab.top - after[0].top))).toEqual(
    before.map(tab => Math.round(tab.top - before[0].top))
  );
  expect(after.map(tab => Math.round(tab.width))).toEqual(
    before.map(tab => Math.round(tab.width))
  );
  const overflow = await page.locator('.sequence-tabs').evaluate(element => ({
    clientWidth: element.clientWidth,
    scrollWidth: element.scrollWidth,
  }));
  expect(overflow.scrollWidth).toBe(overflow.clientWidth);
});

test('sequence arrows reveal a normal card that is only partly visible', async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 800 });
  await page.goto(
    `/#/sequence?db=${encodeURIComponent(dbId)}&project=1&target=1&size=300`
  );

  const cards = page.locator('.sequence-image-card');
  await expect(cards).toHaveCount(3, { timeout: 15_000 });
  await expect(cards.nth(0)).toHaveClass(/current-selection/);
  const nextCard = cards.nth(1);

  await nextCard.evaluate((card) => {
    const container = document.querySelector<HTMLElement>('.app-main')!;
    const cardRect = card.getBoundingClientRect();
    const containerRect = container.getBoundingClientRect();
    container.scrollTop += cardRect.top - containerRect.bottom + 20;
  });
  const visibleBefore = await nextCard.evaluate((card) => {
    const container = document.querySelector<HTMLElement>('.app-main')!;
    const cardRect = card.getBoundingClientRect();
    const containerRect = container.getBoundingClientRect();
    return {
      partlyVisible: cardRect.top < containerRect.bottom && cardRect.bottom > containerRect.bottom,
      fitsViewport: cardRect.height <= containerRect.height,
    };
  });
  expect(visibleBefore).toEqual({ partlyVisible: true, fitsViewport: true });

  await page.keyboard.press('ArrowRight');
  await expect(nextCard).toHaveClass(/current-selection/);
  await expect.poll(async () => {
    return nextCard.evaluate((card) => {
      const container = document.querySelector<HTMLElement>('.app-main')!;
      const cardRect = card.getBoundingClientRect();
      const containerRect = container.getBoundingClientRect();
      return cardRect.top >= containerRect.top - 1
        && cardRect.bottom <= containerRect.bottom + 1;
    });
  }).toBe(true);
});

test('sequence thumbnail size can be changed and survives reload', async ({ page }) => {
  await page.goto(
    `/#/sequence?db=${encodeURIComponent(dbId)}&project=1&target=1`
  );

  const cards = page.locator('.sequence-image-card');
  await expect(cards).toHaveCount(3, { timeout: 15_000 });
  const size = page.getByLabel('Size', { exact: true });
  await expect(size).toHaveValue('150');

  await size.fill('500');

  await expect(page).toHaveURL(/size=500/);
  const strip = page.locator('.sequence-strip');
  await expect(strip).toHaveAttribute(
    'style',
    /grid-template-columns: repeat\(auto-fill, minmax\(min\(500px, 100%\), 1fr\)\)/
  );
  await expect(page.getByText('500px')).toBeVisible();

  await page.reload();
  await expect(page.getByLabel('Size', { exact: true })).toHaveValue('500');
  await expect(page.locator('.sequence-strip')).toHaveAttribute(
    'style',
    /grid-template-columns: repeat\(auto-fill, minmax\(min\(500px, 100%\), 1fr\)\)/
  );

  // Each view keeps its own size: Sequence's 500 stays behind.
  await page.getByRole('button', { name: 'Images', exact: true }).click();
  await expect(page.locator('.image-card')).toHaveCount(3);
  const gridSize = page.getByLabel('Size', { exact: true });
  await expect(gridSize).toHaveValue('300');
  await gridSize.fill('450');
  await expect(page).toHaveURL(/size=450/);

  await page.getByRole('button', { name: 'Sequence', exact: true }).click();
  await expect(page.getByLabel('Size', { exact: true })).toHaveValue('500');

  await page.setViewportSize({ width: 760, height: 720 });
  // At this width the view settings fold behind the Filters button.
  await page.getByRole('button', { name: /^Filters/ }).click();
  await page.getByLabel('Size', { exact: true }).fill('1200');
  await expect(page).toHaveURL(/size=1200/);
  await expect(page.locator('.sequence-strip')).toHaveAttribute(
    'style',
    /grid-template-columns: repeat\(auto-fill, minmax\(min\(1200px, 100%\), 1fr\)\)/
  );
  const widths = await page.evaluate(() => {
    const controls = document.querySelector<HTMLElement>('.sequence-controls')!;
    const strip = document.querySelector<HTMLElement>('.sequence-strip')!;
    return {
      controls: { client: controls.clientWidth, scroll: controls.scrollWidth },
      strip: { client: strip.clientWidth, scroll: strip.scrollWidth },
    };
  });
  expect(widths.controls.scroll).toBeLessThanOrEqual(widths.controls.client);
  expect(widths.strip.scroll).toBeLessThanOrEqual(widths.strip.client);
});

test('sequence thumbnail resizing keeps the active image visible', async ({ page }) => {
  await page.route(`**/api/db/${dbId}/analysis/sequence*`, async (route) => {
    const response = await route.fetch();
    const body = await response.json() as {
      data: {
        sequences: Array<{
          image_count: number;
          images: Array<Record<string, unknown> & { image_id: number }>;
        }>;
      };
    };
    const sequence = body.data.sequences[0];
    const template = sequence.images[0];
    sequence.images = Array.from({ length: 30 }, (_, index) => ({
      ...template,
      image_id: 101 + index,
    }));
    sequence.image_count = sequence.images.length;
    await route.fulfill({ response, json: body });
  });

  await page.goto(
    `/#/sequence?db=${encodeURIComponent(dbId)}&project=1&target=1&current=125`
  );

  const cards = page.locator('.sequence-image-card');
  await expect(cards).toHaveCount(30, { timeout: 15_000 });
  const current = page.locator('.sequence-image-card.current-selection');
  await expect(current).toBeInViewport();

  await page.getByLabel('Size', { exact: true }).fill('500');

  await expect(page).toHaveURL(/size=500/);
  await expect(current).toBeInViewport();
});

test('detail closes back to the Sequence session that opened it', async ({ page }) => {
  const secondSessionStart = Math.floor(Date.UTC(2026, 3, 17, 0, 25, 0) / 1000);
  await page.route(`**/api/db/${dbId}/analysis/sequence*`, async (route) => {
    const response = await route.fetch();
    const body = await response.json() as {
      data: {
        sequences: Array<{
          session_start?: number;
          session_end?: number;
          image_count: number;
          images: Array<{ image_id: number }>;
        }>;
      };
    };
    const original = body.data.sequences[0];
    const [firstImage, ...laterImages] = original.images;
    body.data.sequences = [
      {
        ...original,
        image_count: 1,
        images: [firstImage],
      },
      {
        ...original,
        session_start: secondSessionStart,
        session_end: secondSessionStart + 132,
        image_count: laterImages.length,
        images: laterImages,
      },
    ];
    await route.fulfill({ response, json: body });
  });

  await page.goto(
    `/#/sequence?db=${encodeURIComponent(dbId)}&project=1&target=1`
  );

  const tabs = page.locator('.sequence-tab');
  await expect(tabs).toHaveCount(2, { timeout: 15_000 });
  await tabs.nth(1).click();
  await expect(tabs.nth(1)).toHaveAttribute('aria-pressed', 'true');
  await expect(page).toHaveURL(/current=2/);

  const cards = page.locator('.sequence-image-card');
  await expect(cards).toHaveCount(2);
  await cards.nth(0).dblclick();
  await expect(page).toHaveURL(/#\/detail\/2/);
  await expect(page).toHaveURL(/returnTo=sequence/);
  await expect(page.locator('.image-card-wrapper')).toHaveCount(0);
  await page.keyboard.press('ArrowRight');
  await expect(page).toHaveURL(/#\/detail\/3/);
  await expect(page).toHaveURL(/current=3/);
  await page.reload();

  await page.locator('.image-detail-overlay .close-button').click();

  await expect(page).toHaveURL(/#\/sequence\?/);
  await expect(page).not.toHaveURL(/returnTo=/);
  await expect(page).toHaveURL(/current=3/);
  await expect(tabs.nth(1)).toHaveAttribute('aria-pressed', 'true');
  await expect(cards.nth(1)).toHaveClass(/current-selection/);
});

test('detail restores the exact Sequence scroll position', async ({ page }) => {
  await page.goto(
    `/#/sequence?db=${encodeURIComponent(dbId)}&project=1&target=1&current=2&size=1200`
  );

  const cards = page.locator('.sequence-image-card');
  await expect(cards).toHaveCount(3, { timeout: 15_000 });
  const current = cards.nth(1);
  await expect(current).toHaveClass(/current-selection/);
  await current.evaluate((element) => element.scrollIntoView({ block: 'center' }));
  await expect(current).toBeInViewport();
  const scroller = page.locator('.app-main');
  const before = await scroller.evaluate((element) => element.scrollTop);
  expect(before).toBeGreaterThan(0);

  // Dispatch directly so Playwright does not reposition this oversized card
  // while making it actionable; a real user can double-click its visible area.
  await current.dispatchEvent('dblclick');
  await expect(page).toHaveURL(/#\/detail\/2/);
  expect(await page.evaluate(() => window.history.state.usr?.sequenceReturn.scrollTop)).toBe(before);
  await page.locator('.image-detail-overlay .close-button').click();

  await expect(page).toHaveURL(/#\/sequence\?/);
  await expect(cards.nth(1)).toHaveClass(/current-selection/);
  await expect.poll(
    () => scroller.evaluate((element) => element.scrollTop)
  ).toBeCloseTo(before, 0);
});

test('detail opened from Images still closes back to Images', async ({ page }) => {
  await page.goto(
    `/#/grid?db=${encodeURIComponent(dbId)}&project=1&returnTo=sequence`
  );
  const cards = page.locator('.image-card');
  await expect(cards).toHaveCount(3, { timeout: 15_000 });
  await cards.nth(0).dblclick();
  await expect(page).toHaveURL(/#\/detail\/1/);
  await expect(page).not.toHaveURL(/returnTo=/);

  await page.locator('.image-detail-overlay .close-button').click();

  await expect(page).toHaveURL(/#\/grid\?/);
});

test('sequence keyboard shortcuts pause while the rejection dialog is open', async ({ page }) => {
  await page.goto(
    `/#/sequence?db=${encodeURIComponent(dbId)}&project=1&target=1`
  );

  const cards = page.locator('.sequence-image-card');
  await expect(cards).toHaveCount(3, { timeout: 15_000 });
  await page.keyboard.press('Space');
  await page.keyboard.press('ArrowRight');
  await page.keyboard.press('Space');
  await expect(page.locator('.sequence-image-card.selected')).toHaveCount(2);
  await expect(cards.nth(1)).toHaveClass(/current-selection/);

  await page.getByRole('button', { name: 'Review rejection' }).click();
  const dialog = page.getByRole('dialog', { name: /Review 2 selected frames/ });
  await expect(dialog).toBeVisible();
  await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());

  await page.keyboard.press('ArrowRight');
  await page.keyboard.press('Space');
  await expect(cards.nth(1)).toHaveClass(/current-selection/);
  await expect(page.locator('.sequence-image-card.selected')).toHaveCount(2);

  await page.keyboard.press('Escape');
  await expect(dialog).not.toBeVisible();
  await page.keyboard.press('ArrowRight');
  await expect(cards.nth(2)).toHaveClass(/current-selection/);
});

test('small header wraps without horizontal overflow', async ({ page }) => {
  await page.setViewportSize({ width: 420, height: 720 });
  await page.goto(`/#/grid?db=${encodeURIComponent(dbId)}&project=1`);

  const header = page.locator('.app-header');
  const brand = page.locator('.header-brand');
  // On a phone the strip dissolves into the header's two rows; the views
  // of the scope sit on the second.
  const tabs = header.getByRole('button', { name: 'Images', exact: true });
  await expect(header).toBeVisible();

  const [brandBox, tabsBox, headerWidth] = await Promise.all([
    brand.boundingBox(),
    tabs.boundingBox(),
    header.evaluate((element) => ({
      client: element.clientWidth,
      scroll: element.scrollWidth,
    })),
  ]);
  expect(brandBox).not.toBeNull();
  expect(tabsBox).not.toBeNull();
  expect(tabsBox!.y).toBeGreaterThan(brandBox!.y);
  expect(headerWidth.scroll).toBeLessThanOrEqual(headerWidth.client);
});

test('scoped view without ?db= renders no image cards', async ({ page }) => {
  // Loading /grid with no db param means the route can't resolve a database.
  // The query is gated on !!dbId && !!projectId, so no .image-card renders.
  await page.goto('/#/grid');
  await expect(page.locator('.image-card')).toHaveCount(0);
});

test('advanced frame query edits the grid filters and survives reload and Sequence', async ({ page }) => {
  await page.goto(`/#/grid?db=${encodeURIComponent(dbId)}&project=1&target=1&search=a`);
  const query = page.getByRole('region', { name: 'Frame query' });
  const view = page.locator('.view-toolbar').getByRole('button', { name: /^View\b/ });
  const toggle = page.getByRole('button', { name: 'Advanced query' });
  const openEditor = async () => {
    await view.click();
    await expect(toggle).toHaveAttribute('aria-expanded', 'false');
    await toggle.click();
    await expect(view).toHaveAttribute('aria-expanded', 'false');
  };
  await expect(toggle).toBeHidden();
  await expect(query).toHaveCount(0);
  await expect(page.getByText("includes(target, 'a')")).toHaveCount(0);
  await openEditor();
  await expect(query.getByLabel('Scope')).toHaveValue("includes(target, 'a')");
  await query.getByLabel('Scope').fill("id >= 1");
  await query.getByLabel('Match').fill('id == min(id)');
  await query.getByRole('button', { name: 'Apply query' }).click();
  await expect(page.locator('.image-card')).toHaveCount(1);
  await expect(page).not.toHaveURL(/search=/);
  await page.reload();
  await expect(page.locator('.image-card')).toHaveCount(1);
  await page.getByRole('button', { name: 'Sequence', exact: true }).click();
  await expect(page).toHaveURL(/#\/sequence\?.*where=/);
  await expect(page.locator('.sequence-summary-bar')).toBeVisible();
  await expect(query).toHaveCount(0);
  await expect(page.locator('.sequence-controls .view-toolbar-status')).toBeHidden();
  await openEditor();
  await expect(query).toContainText('1 match');
  await query.getByLabel('Match').fill('id > typo');
  await query.getByRole('button', { name: 'Apply query' }).click();
  await expect(query.getByRole('alert')).toContainText('Unknown field typo at column 6');
  await query.getByRole('button', { name: 'Close query editor' }).click();
  await expect(query).toHaveCount(0);
  await expect(view).toHaveAccessibleName(/query error/);
  await openEditor();
  await expect(query.getByRole('alert')).toContainText('Unknown field typo');
  await query.getByLabel('Scope').fill('bad_field');
  await query.getByLabel('Match').fill('accepted');
  await query.getByRole('button', { name: 'Apply query' }).click();
  await expect(query.getByRole('alert').locator('pre')).toHaveText('bad_field');
  await expect(page.locator('.sequence-summary-bar')).toHaveCount(0);
  await query.getByRole('button', { name: 'Reset query' }).click();
  await expect(page).not.toHaveURL(/where=|scopeExpr=/);
});
