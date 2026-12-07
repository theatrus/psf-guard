import { expect, test } from '@playwright/test';
import { openSettings, registerFixtureDb, resetDatabases, selectSettingsSection, waitForCacheReady } from './helpers';

// Every address here stays on this machine: port 9 discards what it gets,
// and the test message is answered by the page's own route.
const DESTINATION = 'http://127.0.0.1:9/psf-guard-alerts';

test.beforeEach(async ({ request }) => {
  await resetDatabases(request);
  const db = await registerFixtureDb(request, { name: 'Alerts fixture', slug: 'alerts-settings' });
  await waitForCacheReady(request, db.id);
});

test.afterEach(async ({ request }) => {
  // Alerts are server-wide: leave them off for the next spec.
  await request.put('/api/settings/alerts', {
    data: { destinations: [], frames_turning_bad: { on: false, frames: 3 }, goal_reached: { on: false }, stacks_refreshed: { on: false, send: 'each_target' }, tonights_plan: { on: false, minutes_before_dusk: 60 } },
  });
});

test('an editor turns on alerts, tests a destination and saves', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  let tested: { destination: { url: string; kind: string } } | null = null;
  await page.route('**/api/settings/alerts/test', async (route) => {
    tested = route.request().postDataJSON();
    await route.fulfill({
      json: { success: true, error: null, data: { destination: 'Rig phone', sent: true, status: 200 } },
    });
  });
  await page.goto('/');
  await openSettings(page);
  await selectSettingsSection(page, 'alerts');
  await expect(page.getByRole('tab', { name: 'Alerts', exact: true })).toHaveAccessibleDescription('Exports & integrations');
  await expect(page.getByRole('heading', { name: 'Alerts', exact: true })).toBeVisible();
  await expect(page.getByText('Turn on an alert and add a destination to receive messages.')).toBeVisible();

  await page.getByRole('checkbox', { name: /^Goal reached/ }).check();
  await page.getByRole('button', { name: 'Add destination' }).click();
  // A destination without a name is called by its service.
  await page
    .getByRole('region', { name: 'ntfy destination' })
    .getByRole('combobox', { name: 'Service' })
    .selectOption('webhook');
  await page
    .getByRole('region', { name: 'Webhook destination' })
    .getByRole('textbox', { name: 'Name' })
    .fill('Rig phone');
  const named = page.getByRole('region', { name: 'Rig phone destination' });
  await named.getByRole('textbox', { name: /^Address/ }).fill(DESTINATION);
  await named.getByRole('button', { name: 'Send test' }).click();
  await expect(named.getByRole('status')).toHaveText('Test message sent (HTTP 200).');
  expect(tested!.destination).toMatchObject({ url: DESTINATION, kind: 'webhook' });

  await page.getByRole('button', { name: 'Save', exact: true }).click();
  await expect(page.getByRole('button', { name: 'Save', exact: true })).toBeDisabled();

  // The saved settings come back after a reload.
  await page.reload();
  await openSettings(page);
  await selectSettingsSection(page, 'alerts');
  await expect(page.getByRole('checkbox', { name: /^Goal reached/ })).toBeChecked();
  await expect(page.getByRole('checkbox', { name: /^Frames turning bad/ })).not.toBeChecked();
  await expect(
    page.getByRole('region', { name: 'Rig phone destination' }).getByRole('textbox', { name: /^Address/ })
  ).toHaveValue(DESTINATION);
});

test('a Chatstronomy destination is saved, then paired with a code from the Hub', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  // The page's own route stands in for the Hub, so nothing leaves this machine.
  let paired: { destination_id: string; code: string } | null = null;
  await page.route('**/api/settings/alerts/pair', async (route) => {
    paired = route.request().postDataJSON();
    const current = await (await page.request.get('/api/settings/alerts')).json();
    await route.fulfill({
      json: { ...current, data: { ...current.data, paired: [paired!.destination_id] } },
    });
  });
  await page.goto('/');
  await openSettings(page);
  await selectSettingsSection(page, 'alerts');
  await page.getByRole('button', { name: 'Add destination' }).click();
  await page
    .getByRole('region', { name: 'ntfy destination' })
    .getByRole('combobox', { name: 'Service' })
    .selectOption('chatstronomy');
  const hub = page.getByRole('region', { name: 'Chatstronomy destination' });
  await expect(hub.getByRole('textbox', { name: /^Address/ })).toHaveValue('https://hub.chatstronomy.com');
  await expect(hub.getByText('Not paired.')).toBeVisible();
  // A pairing belongs to a saved destination.
  await expect(hub.getByRole('textbox', { name: /^Pairing code/ })).toBeDisabled();
  await expect(hub.getByRole('button', { name: 'Send test' })).toBeDisabled();

  await page.getByRole('button', { name: 'Save', exact: true }).click();
  await expect(page.getByRole('button', { name: 'Save', exact: true })).toBeDisabled();
  await hub.getByRole('textbox', { name: /^Pairing code/ }).fill('csdp_e2e');
  await hub.getByRole('button', { name: 'Pair', exact: true }).click();
  await expect(hub.getByText('Paired with the Hub.')).toBeVisible();
  await expect(hub.getByText('Paired. Send test to check where alerts appear.')).toBeVisible();
  await expect(hub.getByRole('button', { name: 'Pair again' })).toBeVisible();
  await expect(hub.getByRole('button', { name: 'Send test' })).toBeEnabled();
  expect(paired!.code).toBe('csdp_e2e');
});

test('a refused address explains which destination and why', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto('/');
  await openSettings(page);
  await selectSettingsSection(page, 'alerts');
  await page.getByRole('button', { name: 'Add destination' }).click();
  const destination = page.getByRole('region', { name: 'ntfy destination' });
  await destination.getByRole('combobox', { name: 'Service' }).selectOption('discord');
  await page
    .getByRole('region', { name: 'Discord destination' })
    .getByRole('textbox', { name: /^Address/ })
    .fill('http://discord.example/webhook');
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  await expect(page.getByText('Discord: a Discord webhook address starts with https://')).toBeVisible();
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(390);
});
