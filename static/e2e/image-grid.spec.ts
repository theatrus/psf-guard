import { expect, test, type Page } from '@playwright/test';
import { registerFixtureDb, resetDatabases, waitForCacheReady } from './helpers';

// The Images tab's Status filter against the real server. Project Alpha's
// three frames are graded Pending, Accepted, Pending, so each choice has a
// known answer.

let dbId: string;

test.beforeEach(async ({ request }) => {
  await resetDatabases(request);
  const entry = await registerFixtureDb(request, {
    name: 'Imaging Rig e2e',
    slug: 'imaging-rig-e2e',
  });
  dbId = entry.id;
  await waitForCacheReady(request, dbId);
});

// The Status list opens from its toolbar button and stays open while its
// boxes are ticked.
async function openStatus(page: Page) {
  const button = page.getByRole('button', { name: /^Status:/ });
  if (await button.getAttribute('aria-expanded') !== 'true') await button.click();
}

test('the Status boxes keep any mix of grades and say so in the summary', async ({ page }) => {
  await page.goto(`/#/grid?db=${encodeURIComponent(dbId)}&project=1`);
  const cards = page.locator('.image-card');
  await expect(cards).toHaveCount(3, { timeout: 15_000 });
  const box = (name: string) => page.getByRole('checkbox', { name, exact: true });
  // The boxes follow the address, which changes a moment after the click,
  // so each click waits for the box rather than check() reading it at once.
  const set = async (name: string, on: boolean) => {
    await openStatus(page);
    await box(name).click();
    await expect(box(name)).toBeChecked({ checked: on });
  };
  const stats = page.locator('.grid-stats');

  // Everything but rejected: one box off.
  await set('Rejected', false);
  await expect(cards).toHaveCount(3);
  await expect(page).toHaveURL(/status=accepted(%2C|,)pending/);
  await expect(stats).toContainText('Accepted and Pending');

  await set('Pending', false);
  await expect(cards).toHaveCount(1);
  await expect(stats).toContainText('1 of 3 images');
  await expect(stats).toContainText('Accepted');
  await expect(page).toHaveURL(/status=accepted(?!%2C|,)/);

  await set('Pending', true);
  await set('Accepted', false);
  await expect(cards).toHaveCount(2);
  await expect(stats).toContainText('2 of 3 images');

  await set('Rejected', true);
  await set('Pending', false);
  await expect(cards).toHaveCount(0);
  await expect(page.getByText('No images found')).toBeVisible();

  // The last box unticked is All again, not an empty grid.
  await box('Rejected').click();
  await expect(cards).toHaveCount(3);
  for (const name of ['Accepted', 'Rejected', 'Pending']) await expect(box(name)).toBeChecked();
  await expect(page).not.toHaveURL(/status=/);

  await set('Rejected', false);
  await page.getByRole('button', { name: 'Clear filters' }).click();
  await expect(cards).toHaveCount(3);
  await openStatus(page);
  await expect(box('Rejected')).toBeChecked();
});

test('a link saved with the old numeric status still filters', async ({ page }) => {
  // Before the fix the select emitted the grade number, so shared links
  // carry ?status=1. They must keep meaning Accepted.
  await page.goto(`/#/grid?db=${encodeURIComponent(dbId)}&project=1&status=1`);
  await expect(page.locator('.image-card')).toHaveCount(1, { timeout: 15_000 });
  await openStatus(page);
  await expect(page.getByRole('checkbox', { name: 'Accepted' })).toBeChecked();
  await expect(page.getByRole('checkbox', { name: 'Pending' })).not.toBeChecked();
});

test('a settled grid runs no animations', async ({ page }) => {
  // Every card once carried a hidden spinner that turned forever. With
  // thousands of cards the browser restyled each one on every frame, and
  // scrolling fell to ten frames a second.
  await page.goto(`/#/grid?db=${encodeURIComponent(dbId)}&project=1`);
  await expect(page.locator('.image-card')).toHaveCount(3, { timeout: 15_000 });
  await expect(page.locator('.filter-images .loading-spinner')).toHaveCount(0, { timeout: 30_000 });
  await expect
    .poll(() => page.evaluate(() => document.getAnimations()
      .filter((animation) => {
        const target = (animation.effect as KeyframeEffect | null)?.target;
        return target instanceof Element && target.closest('.filter-images') !== null;
      })
      .map((animation) => (animation as CSSAnimation).animationName ?? 'transition')))
    .toEqual([]);
});

test('the toolbar keeps its shape: one height for every control, and a long choice moves nothing', async ({ page }) => {
  await page.goto(`/#/grid?db=${encodeURIComponent(dbId)}&project=1`);
  await expect(page.locator('.image-card')).toHaveCount(3, { timeout: 15_000 });
  const bar = page.locator('.image-controls').first();
  const shape = () => bar.evaluate((element) => ({
    height: Math.round(element.getBoundingClientRect().height),
    controls: [...element.querySelectorAll('button, select, input[type="text"]')]
      .filter((control) => (control as HTMLElement).offsetParent && !control.closest('.selection-action-bar, .toolbar-menu'))
      .map((control) => Math.round(control.getBoundingClientRect().height)),
  }));
  const plain = await shape();
  expect(new Set(plain.controls)).toEqual(new Set([30]));
  // Long filter and flag choices are cut short, not given room.
  await page.goto(`/#/grid?db=${encodeURIComponent(dbId)}&project=1&filter=Ha,OIII,SII&flag=stray_light_gradient,satellite_trail`);
  await expect(page.getByRole('button', { name: /^Flag:/ })).toContainText('Stray Light');
  const chosen = await shape();
  expect(chosen.height).toBe(plain.height);
  expect(new Set(chosen.controls)).toEqual(new Set([30]));
});

test('Simplify cards chooses which cards show only their preview, facts and grade dot', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  const card = page.locator('.image-card').first();
  const borderWidth = () => card.evaluate((node) => getComputedStyle(node).borderTopWidth);
  const simplified = async (yes: boolean) => {
    if (yes) await expect(card.locator('.image-status')).toBeHidden();
    else await expect(card.locator('.image-status')).toBeVisible();
    await expect(card.locator('.image-facts')).toBeVisible();
    if (yes) await expect(card.locator('.grade-dot')).toBeVisible();
    else await expect(card.locator('.grade-dot')).toBeHidden();
    expect(await borderWidth()).toBe(yes ? '1px' : '2px');
    // The room a card holds off screen is the room it takes when drawn, so
    // rows do not shift as they scroll into view.
    // The layout height: the current card is drawn scaled up a little.
    const { held, drawn } = await card.evaluate((node: HTMLElement) => ({
      held: parseFloat(getComputedStyle(node).containIntrinsicHeight.split(' ').pop()!),
      drawn: node.offsetHeight,
    }));
    expect(Math.abs(held - drawn)).toBeLessThanOrEqual(4);
    // A simplified card takes that room as its height, so Safari lays out a
    // card coming into view without laying out the rest of the grid. Its
    // preview and facts line still fit inside it.
    const fit = await card.evaluate((node: HTMLElement) => ({
      contained: getComputedStyle(node).contain,
      content: node.scrollHeight,
      box: node.clientHeight,
      grid: getComputedStyle(node.closest('.filter-images')!).contain,
    }));
    expect(fit.grid).toContain('layout');
    if (yes) expect(fit.contained).toContain('size');
    else expect(fit.contained).not.toContain('size');
    expect(fit.content).toBeLessThanOrEqual(fit.box);
  };
  const open = async (view: 'grid' | 'sequence', size: number) => {
    await page.goto(`/#/${view}?db=${encodeURIComponent(dbId)}&project=1&size=${size}`);
    await expect(page.locator('.image-card').first()).toBeVisible({ timeout: 15_000 });
  };
  const choose = async (label: string) => {
    const view = page.getByRole('button', { name: /^View/ });
    if (await view.getAttribute('aria-expanded') !== 'true') await view.click();
    await page.getByLabel('Simplify', { exact: true }).selectOption({ label });
  };

  // By default only a small card is simplified.
  await open('grid', 300);
  expect(await card.evaluate((node) => node.getBoundingClientRect().width)).toBeGreaterThan(240);
  await simplified(false);
  await open('grid', 150);
  expect(await card.evaluate((node) => node.getBoundingClientRect().width)).toBeLessThanOrEqual(240);
  await simplified(true);
  // The dot shows the card's grade.
  await expect(card.locator('.grade-dot')).toHaveAttribute('aria-label', /^(Accepted|Rejected|Pending)$/);

  // Off keeps everything on a small card in Images, and Sequence keeps its
  // own choice.
  await choose('Off');
  await simplified(false);
  await open('sequence', 150);
  await simplified(true);
  await open('grid', 150);
  await simplified(false);

  // All cards simplifies a card at any size.
  await choose('All cards');
  await simplified(true);
  await open('grid', 600);
  await simplified(true);

  // Small and medium cards reaches a card narrower than 400px.
  await open('grid', 300);
  await choose('Small and medium cards');
  expect(await card.evaluate((node) => node.getBoundingClientRect().width)).toBeLessThanOrEqual(400);
  await simplified(true);
  await open('grid', 600);
  await simplified(false);
});

test('Advanced keeps a query applied while hiding its editor and suggestions', async ({ page }) => {
  await page.goto(`/#/grid?db=${dbId}&project=1&target=1&filter=B`);
  const view = page.locator('.view-toolbar').getByRole('button', { name: /^View\b/ });
  const toggle = page.getByRole('button', { name: 'Advanced query' });
  const openEditor = async () => {
    await view.click();
    await expect(toggle).toHaveAttribute('aria-expanded', 'false');
    await toggle.click();
    await expect(view).toHaveAttribute('aria-expanded', 'false');
  };
  const editor = page.getByRole('region', { name: 'Frame query' });
  const cards = page.locator('.image-card');
  await expect(cards).toHaveCount(3);
  await expect(editor).toHaveCount(0);
  await expect(page.getByText('3 matches')).toHaveCount(0);
  await expect(toggle).toBeHidden();
  const toolbar = page.getByRole('region', { name: 'Image tools' });
  const closedHeight = (await toolbar.boundingBox())!.height;
  await openEditor();
  const scope = editor.getByLabel('Scope', { exact: true });
  const match = editor.getByLabel('Match', { exact: true });
  await expect(scope).toHaveValue("filter in ('B')");
  await expect(editor).toContainText('3 matches');
  const suggestions = editor.getByRole('listbox');
  await match.fill('sta');
  await expect(suggestions.getByRole('option', { name: /^stars/ })).toBeVisible();
  const start = (await suggestions.boundingBox())!.x;
  await match.fill('pending and sta');
  await expect.poll(async () => (await suggestions.boundingBox())?.x ?? 0).toBeGreaterThan(start + 40);
  await match.press('Escape');
  await expect(suggestions).toHaveCount(0);
  await expect(match).toHaveValue('pending and sta');
  await match.fill('hf');
  await match.press('ArrowDown');
  await match.press('Enter');
  await expect(match).toHaveValue('hfr');
  await expect(page).not.toHaveURL(/where=/);
  await match.fill('hfr <= median(hfr)');
  await match.press('Enter');
  await expect(cards).toHaveCount(2);
  await expect(editor).toContainText('2 matches');
  await editor.getByRole('button', { name: 'Close query editor' }).click();
  await expect(editor).toHaveCount(0);
  await expect(toggle).toBeHidden();
  await expect(view).toHaveAccessibleName(/query applied/);
  expect((await toolbar.boundingBox())!.height).toBe(closedHeight);
  await expect(page.getByText('2 matches')).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Reset query' })).toHaveCount(0);
  await expect(cards).toHaveCount(2);
  await page.reload();
  await expect(cards).toHaveCount(2);
  await expect(editor).toHaveCount(0);
  await openEditor();
  await expect(match).toHaveValue('hfr <= median(hfr)');
  await page.setViewportSize({width: 390, height: 844});
  await scope.fill("filter == 'sta");
  await expect(suggestions).toHaveCount(0);
  await scope.fill('pending and sta');
  await expect(suggestions).toBeVisible();
  const box = (await suggestions.boundingBox())!;
  expect(box.x).toBeGreaterThanOrEqual(0);
  expect(box.x + box.width).toBeLessThanOrEqual(390);
  await suggestions.getByRole('option', { name: /^stars/ }).click();
  await expect(scope).toHaveValue('pending and stars');
  await expect(match).toHaveValue('hfr <= median(hfr)');
});
