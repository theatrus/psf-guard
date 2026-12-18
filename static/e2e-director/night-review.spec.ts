import { expect, test } from '@playwright/test';
import Database from 'better-sqlite3';
import { randomUUID } from 'node:crypto';
import { addRig, rigDatabase, shot } from './nightsFixtures';
import { pageErrors } from './pageErrors';

test("a night that has passed lists what the rig captured and the time between exposures", async ({ page, request }, testInfo) => {
  test.setTimeout(120_000);
  const errors = pageErrors(page);
  const slug = `night-review-${randomUUID().slice(0, 6)}`;
  try {
    const file = rigDatabase([
      { name: 'Sample', priority: 1, target: 'Sample target', ra_hours: 2.5467, dec: 61.45, filters: [['Ha', 120], ['OIII', 120]] },
    ]);
    // Three nights ago, as the evening's date; its frames fall at 22:00 at
    // the site, 05:00 UTC the next day.
    const past = new Date(Date.now() - 3 * 86_400_000);
    const date = past.toISOString().slice(0, 10);
    const next = new Date(past.getTime() + 86_400_000).toISOString().slice(0, 10);
    const db = new Database(file);
    const insert = db.prepare(`INSERT INTO acquiredimage (projectId, targetId, acquireddate, filtername, gradingStatus, metadata, exposureId, profileId)
      VALUES (1, 1, ?, ?, ?, ?, ?, 'profile-a')`);
    const frame = (start: string, filter: string, grade: number, plan: number) => {
      const startMs = Date.parse(`${next}T${start}Z`);
      insert.run(Math.round(startMs / 1000) + 305, filter, grade, JSON.stringify({ ExposureStartTime: `${next}T${start}Z`, ExposureDuration: 300 }), plan);
    };
    frame('05:00:00', 'Ha', 1, 1);
    frame('05:05:25', 'Ha', 1, 1);
    frame('05:10:50', 'Ha', 2, 1);
    frame('05:16:30', 'OIII', 0, 2);
    // A break of 40 minutes, then one more.
    frame('06:01:30', 'OIII', 1, 2);
    db.close();
    await addRig(request, 'Review rig', slug, file, { latitude_degrees: 34.2, longitude_degrees: -118.3 });

    await page.setViewportSize({ width: 1440, height: 1100 });
    await page.goto(`/#/rigs?rigsTab=nights&nightsFrom=${date}`);
    const grid = page.getByTestId('nights-grid');
    await expect(grid).toBeVisible({ timeout: 30_000 });
    await grid.getByRole('row').filter({ hasText: 'Review rig' }).getByRole('button').first().click();
    const detail = page.getByRole('region', { name: 'Night details' });
    const review = detail.getByRole('region', { name: 'Planned and captured' });
    await expect(review).toBeVisible({ timeout: 30_000 });
    // Nobody planned the night before it began.
    await expect(review.getByText(/^No forecast was saved before this night began/)).toBeVisible();
    const table = review.getByRole('table', { name: 'Planned and captured by target and filter' });
    await expect(table.getByRole('row').filter({ hasText: 'Ha' })).toContainText('3 · 15 min');
    await expect(table.getByRole('row').filter({ hasText: 'OIII' })).toContainText('2 · 10 min');
    await expect(table.getByRole('row').filter({ hasText: 'All' })).toContainText('5 · 25 min');
    await expect(review.getByText('3 gaps between exposures, 1 min 30 s in all; median 25 s, longest 40 s.')).toBeVisible();
    await expect(review.getByText(/^Breaks of 15 minutes or more, with no recorded cause:/)).toBeVisible();
    await expect(review.getByText('Only Director rigs report how long each step takes, so this time is not broken down.')).toBeVisible();
    await review.scrollIntoViewIfNeeded();
    await shot(review, 'night-review', name => testInfo.outputPath(name), false);

    await page.setViewportSize({ width: 390, height: 900 });
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
    expect(errors).toEqual([]);
  } finally {
    await request.delete(`/api/databases/${slug}`);
  }
});
