import { expect, test } from '@playwright/test';
import { openSettings, registerFixtureDb, resetDatabases, waitForCacheReady, selectSettingsSection } from './helpers';

// Settings › Stacking › Stacking method: Method details is collapsed under a
// summary while a preset holds. The orientation group margin saves
// when the field loses focus, refuses a value past the limit, and is off
// while the best-graded frame is the reference. A drizzle saves its scale
// and drop size, and Draft turns it off. Settings › Performance › GPU:
// turning the GPU off saves and disables its passes, and Restore defaults
// turns every pass back on.

const METHOD_URL = '/api/settings/stacking/method';
const GPU_URL = '/api/settings/stacking/gpu';

test.beforeEach(async ({ request }) => {
  // With no catalog the app opens Settings on its own.
  await resetDatabases(request);
  const entry = await registerFixtureDb(request, { name: 'Imaging Rig e2e', slug: 'imaging-rig-e2e' });
  await waitForCacheReady(request, entry.id);
});

test.afterEach(async ({ request }) => {
  // Other specs stack with the recommended method.
  const current = await (await request.get(METHOD_URL)).json();
  await request.put(METHOD_URL, { data: current.data.recommended });
  const gpu = await (await request.get(GPU_URL)).json();
  await request.put(GPU_URL, { data: gpu.data.recommended });
});

test('the orientation group margin saves on blur and follows the reference choice', async ({ page, request }, testInfo) => {
  await page.goto('/');
  await openSettings(page);
  await selectSettingsSection(page, 'stacking');
  // The single choices are collapsed while a preset holds, under a summary.
  const details = page.locator('details.stack-method-section');
  const margin = page.getByRole('spinbutton', { name: /Degrees, 0 to 5/ });
  await expect(details).toContainText('Margin: 1°');
  await expect(margin).toBeHidden();
  await details.scrollIntoViewIfNeeded();
  await page.screenshot({ path: testInfo.outputPath('stacking-method.png') });
  await details.getByText('Method details').click();
  await expect(margin).toHaveValue('1');
  await margin.scrollIntoViewIfNeeded();

  await margin.fill('2.5');
  await margin.blur();
  await expect(page.getByText('Now: Custom')).toBeVisible();
  const saved = await (await request.get(METHOD_URL)).json();
  expect(saved.data.method.reference_rotation_margin_degrees).toBe(2.5);

  // Past the limit: nothing is saved and the field shows the saved margin.
  await margin.fill('7');
  await margin.press('Enter');
  await expect(margin).toHaveValue('2.5');

  // The radio shows the saved method, so it turns on once the save returns.
  const bestGraded = page.getByRole('radio', { name: /^Best graded/ });
  await bestGraded.click();
  await expect(bestGraded).toBeChecked();
  await expect(margin).toBeDisabled();
  await page.screenshot({ path: testInfo.outputPath('stacking-method-best-graded.png') });
});

test('a drizzle saves its scale and drop size, and Draft turns it off', async ({ page, request }, testInfo) => {
  await page.goto('/');
  await openSettings(page);
  await selectSettingsSection(page, 'stacking');
  const double = page.getByRole('radio', { name: /^2×/ });
  const dropSize = page.getByRole('radio', { name: /^0\.7/ });
  await double.scrollIntoViewIfNeeded();
  await expect(dropSize).toBeDisabled();

  await double.click();
  await expect(double).toBeChecked();
  await expect(dropSize).toBeEnabled();
  await dropSize.click();
  await expect(dropSize).toBeChecked();
  const saved = await (await request.get(METHOD_URL)).json();
  expect(saved.data.method.drizzle).toEqual({ scale: 2, drop_shrink: 0.7 });
  await expect(page.getByText('Now: Recommended')).toBeVisible();
  await double.evaluate((radio) => radio.closest('fieldset')?.scrollIntoView({ block: 'start' }));
  await page.screenshot({ path: testInfo.outputPath('stacking-method-drizzle.png') });

  // Draft has no final pass, which a drizzle follows.
  await page.getByRole('button', { name: 'Draft' }).click();
  await expect(page.getByText('Now: Draft')).toBeVisible();
  await expect(dropSize).toBeDisabled();
  const draft = await (await request.get(METHOD_URL)).json();
  expect(draft.data.method.drizzle ?? null).toBeNull();
});

test('turning the GPU off saves, disables its passes, and the defaults come back', async ({ page, request }, testInfo) => {
  await page.goto('/');
  await openSettings(page);
  await selectSettingsSection(page, 'gpu');
  const useGpu = page.getByRole('checkbox', { name: /^Use the GPU/ });
  await expect(useGpu).toBeChecked();
  const resampling = page.getByRole('checkbox', { name: /^Resampling/ });
  await expect(resampling).toBeEnabled();
  await useGpu.scrollIntoViewIfNeeded();
  await page.screenshot({ path: testInfo.outputPath('stacking-gpu.png') });

  await useGpu.click();
  await expect(useGpu).not.toBeChecked();
  await expect(resampling).toBeDisabled();
  const saved = await (await request.get(GPU_URL)).json();
  expect(saved.data.gpu.enabled).toBe(false);
  await page.screenshot({ path: testInfo.outputPath('stacking-gpu-off.png') });

  await page.getByRole('button', { name: 'Restore defaults' }).click();
  await expect(useGpu).toBeChecked();
  await expect(resampling).toBeEnabled();
  const restored = await (await request.get(GPU_URL)).json();
  expect(restored.data.gpu).toEqual(restored.data.recommended);
});


test('processing memory budget persists, keeps CPU shares, and can restore defaults', async ({ page, request }, testInfo) => {
  const endpoint='/api/settings/workers';
  await request.put(endpoint,{data:{interactive_ratio:0.65,background_ratio:0.2,memory_budget_fraction:null}});
  try {
    await page.goto('/');await openSettings(page);await selectSettingsSection(page, 'performance');
    const memory=page.getByRole('slider',{name:'Processing memory budget'});
    await expect(memory).toHaveValue('50');
    await memory.focus();await memory.press('Home');
    for(let i=0;i<14;i++) await memory.press('ArrowRight');
    await expect(memory).toHaveValue('75');
    await memory.press('Enter');
    await expect(memory).toHaveValue('75');
    await expect.poll(async()=> (await (await request.get(endpoint)).json()).data.memory_budget_fraction).toBe(0.75);
    const saved=(await (await request.get(endpoint)).json()).data;
    expect(saved.interactive_ratio).toBe(0.65);expect(saved.background_ratio).toBe(0.2);
    // Older API clients may update CPU shares without knowing the memory field.
    await request.put(endpoint,{data:{interactive_ratio:0.7,background_ratio:0.2}});
    expect((await (await request.get(endpoint)).json()).data.memory_budget_fraction).toBe(0.75);
    await page.reload();await openSettings(page);await selectSettingsSection(page, 'performance');
    await expect(memory).toHaveValue('75');
    await page.getByRole('group',{name:'Processing memory'}).screenshot({path:testInfo.outputPath('processing-memory-desktop.png')});
    await page.setViewportSize({width:390,height:900});
    const group=page.getByRole('group',{name:'Processing memory'});
    expect(await group.evaluate(e=>e.scrollWidth<=e.clientWidth+1)).toBe(true);
    await group.screenshot({path:testInfo.outputPath('processing-memory-phone.png')});
    await page.getByRole('button',{name:'Use the default memory budget'}).click();
    await expect(memory).toHaveValue('50');
    // The slider shows the default before the server has saved it.
    await expect.poll(async()=> (await (await request.get(endpoint)).json()).data.memory_budget_fraction).toBe(0.5);
    const invalid=await request.put(endpoint,{data:{memory_budget_fraction:1.1}});expect(invalid.status()).toBe(400);
    expect((await (await request.get(endpoint)).json()).data.memory_budget_fraction).toBe(0.5);
  } finally {
    await request.put(endpoint,{data:{interactive_ratio:null,background_ratio:null,memory_budget_fraction:null}});
  }
});
