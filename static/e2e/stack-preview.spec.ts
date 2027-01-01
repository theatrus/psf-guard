import { expect, test, type APIRequestContext, type Locator, type Page } from '@playwright/test';
import * as fs from 'fs';
import * as path from 'path';
import { fileURLToPath } from 'url';
import type { StackCalibrationMasters, StackColorJob } from '../src/api/types';
import { registerFixtureDb, resetDatabases, waitForCacheReady, openSettings, selectSettingsSection } from './helpers';
import { jobRow, stubJobs } from './jobRows';

// A stack FITS runs to hundreds of megabytes (244 MB for the three-frame
// build), so its download gets longer than the 5 s action timeout that an
// ordinary API request has; that limit failed one on CI (2026-10-23).
const FITS_DOWNLOAD = { timeout: 60_000 };

let dbId: string;

/**
 * Rebuild the panel's one channel and wait until that run has finished.
 * Until the new run's status reaches the page, the results still read the
 * last run's `completed`, so waiting on the page alone can return before
 * the rebuild has begun. The run is followed through the API instead.
 */
async function rebuildChannel(page: Page, panel: Locator): Promise<void> {
  const started = page.waitForResponse((response) =>
    response.request().method() === 'POST'
    && /\/projects\/\d+\/stack-previews(\/channels)?$/.test(new URL(response.url()).pathname));
  await panel.getByRole('button', { name: 'Rebuild channel', exact: true }).click();
  const body = await (await started).json();
  const [job] = Array.isArray(body.data) ? body.data : [body.data];
  expect(job?.job_id, JSON.stringify(body)).toBeTruthy();
  // The click queues the build as being prepared; once prepared it names
  // the build it became, which is the one to follow.
  const jobUrl = (jobId: string) =>
    `/api/db/${encodeURIComponent(dbId)}/projects/${job.project_id}/stack-previews/${encodeURIComponent(jobId)}`;
  expect(job.state).toBe('preparing');
  let built = '';
  await expect
    .poll(async () => {
      const prepared = (await (await page.request.get(jobUrl(job.job_id))).json()).data;
      built = prepared?.replaced_by?.[0] ?? '';
      return prepared?.state;
    }, { timeout: 60_000, intervals: [100, 250, 500] })
    .toBe('replaced');
  expect(built).toBeTruthy();
  await expect
    .poll(async () => (await (await page.request.get(jobUrl(built))).json()).data?.state, {
      timeout: 210_000,
      intervals: [250, 500, 1_000, 2_000],
    })
    .toBe('completed');
  await expect(panel.locator('.stack-preview-results')).toHaveAttribute('data-job-state', 'completed', {
    timeout: 30_000,
  });
}

async function openProcessingSteps(processing: Locator): Promise<void> {
  if (!(await processing.evaluate((element) => (element as HTMLDetailsElement).open))) return;
  for (const step of await processing.locator('.stack-processing-step').all()) {
    if (!(await step.evaluate((element) => (element as HTMLDetailsElement).open))) await step.locator(':scope > summary').click();
  }
  const tools = processing.locator('.stack-processing-advanced').filter({ has: processing.page().getByText('Per-channel tools', { exact: true }) });
  if (await tools.count() && !(await tools.evaluate((element) => (element as HTMLDetailsElement).open))) await tools.locator(':scope > summary').click();
}

function fitsIntegerCard(keyword: string, value: number): string {
  return `${keyword.padEnd(8)}= ${value.toString().padStart(20)}`.padEnd(80);
}

function fitsFloatCard(keyword: string, value: number): string {
  return `${keyword.padEnd(8)}= ${value.toExponential(12).padStart(20)}`.padEnd(80);
}

function fitsStringCard(keyword: string, value: string): string {
  return `${keyword.padEnd(8)}= '${value}'`.padEnd(80);
}

function fitsNumericValue(header: string, keyword: string): number {
  const card = Array.from({ length: header.length / 80 }, (_, index) =>
    header.slice(index * 80, (index + 1) * 80)
  ).find((candidate) => candidate.slice(0, 8).trim() === keyword);
  expect(card, `missing FITS card ${keyword}`).toBeDefined();
  return Number(card!.slice(10).split('/')[0].trim().replace('D', 'E'));
}

function writeSyntheticMonoStack(destination: string, variant: number, calibrationMaster = false): void {
  const width = 512;
  const height = 384;
  const values = new Float32Array(width * height);
  const angle = variant * 0.78;
  const centerX = width * (0.5 + 0.17 * Math.cos(angle));
  const centerY = height * (0.5 + 0.2 * Math.sin(angle));
  for (let y = 0; y < height; y += 1) {
    for (let x = 0; x < width; x += 1) {
      const dx = (x - centerX) / (75 + variant * 3);
      const dy = (y - centerY) / (55 + (variant % 3) * 7);
      const broadDx = (x - width * 0.52) / 165;
      const broadDy = (y - height * 0.5) / 120;
      values[y * width + x] = 80 + variant * 4
        + 520 * Math.exp(-(dx * dx + dy * dy) / 2)
        + (120 + variant * 18) * Math.exp(-(broadDx * broadDx + broadDy * broadDy) / 2);
    }
  }
  for (let star = 0; star < 120; star += 1) {
    const cx = 14 + ((star * 83 + 29) % (width - 28));
    const cy = 14 + ((star * 47 + 17) % (height - 28));
    const amplitude = 900 + ((star * (variant + 3) * 137) % 4_000);
    const sigma = 1.15 + (star % 4) * 0.16;
    for (let dy = -5; dy <= 5; dy += 1) {
      for (let dx = -5; dx <= 5; dx += 1) {
        const radius = dx * dx + dy * dy;
        values[(cy + dy) * width + cx + dx] += amplitude * Math.exp(-radius / (2 * sigma * sigma));
      }
    }
  }
  const cards = [
    'SIMPLE  =                    T'.padEnd(80),
    fitsIntegerCard('BITPIX', -32),
    fitsIntegerCard('NAXIS', 2),
    fitsIntegerCard('NAXIS1', width),
    fitsIntegerCard('NAXIS2', height),
    'EXTEND  =                    T'.padEnd(80),
    fitsStringCard('CTYPE1', 'RA---TAN'),
    fitsStringCard('CTYPE2', 'DEC--TAN'),
    fitsStringCard('CUNIT1', 'deg'),
    fitsStringCard('CUNIT2', 'deg'),
    fitsStringCard('RADESYS', 'ICRS'),
    fitsFloatCard('CRVAL1', 130.1),
    fitsFloatCard('CRVAL2', 19.66),
    fitsFloatCard('CRPIX1', width / 2 + 0.5),
    fitsFloatCard('CRPIX2', height / 2 + 0.5),
    fitsFloatCard('CD1_1', -0.0004160277777778),
    fitsFloatCard('CD1_2', 0),
    fitsFloatCard('CD2_1', 0),
    fitsFloatCard('CD2_2', -0.0004160277777778),
    ...(calibrationMaster ? [fitsStringCard('BAYERPAT', 'RGGB')] : []),
    'END'.padEnd(80),
  ];
  const headerText = cards.join('');
  const header = Buffer.alloc(Math.ceil(headerText.length / 2880) * 2880, 0x20);
  header.write(headerText, 0, 'ascii');
  const pixels = Buffer.alloc(values.length * 4);
  for (let index = 0; index < values.length; index += 1) {
    pixels.writeFloatBE(calibrationMaster ? values[index] / 10_000 : values[index], index * 4);
  }
  const padding = Buffer.alloc((2880 - (pixels.length % 2880)) % 2880);
  fs.mkdirSync(path.dirname(destination), { recursive: true });
  fs.writeFileSync(destination, Buffer.concat([header, pixels, padding]));
}

function seedSyntheticColorStacks(databaseId: string, projectId: number, withCalibration = false): void {
  const cacheRoot = path.join(
    process.env.PSF_GUARD_E2E_TMP!, 'cache', databaseId, 'stack-previews'
  );
  const filters = ['L', 'R', 'G', 'B', 'Ha', 'OIII', 'SII'];
  const groups = filters.map((filterName, index) => {
    const jobId = (index + 1).toString(16).padStart(64, '0');
    writeSyntheticMonoStack(path.join(cacheRoot, jobId, 'group-0.fits'), index);
    const masterRoot = path.join(process.env.PSF_GUARD_E2E_TMP!, 'cache', databaseId, 'calibration-masters');
    const bias = `bias-${'1'.repeat(64)}.fits`;
    const dark = `dark-${'2'.repeat(64)}.fits`;
    const darkFlat = `dark_flat-${'3'.repeat(64)}.fits`;
    const flat = `flat-${(40 + index).toString(16).padStart(64, '0')}.fits`;
    const missingFlat = `flat-${(50 + index).toString(16).padStart(64, '0')}.fits`;
    const signature = `bias=${bias};dark=${dark};dark_flat=${darkFlat};flat=${flat}`;
    const missingSignature = `bias=${bias};dark=${dark};dark_flat=${darkFlat};flat=${missingFlat}`;
    const calibration = {
      mode: 'auto', state: 'applied', bias_frames: 8, dark_frames: 8, dark_flat_frames: 8, flat_frames: 8,
      bias_master: null, dark_master: null, dark_flat_master: null, flat_master: null,
      warning: null, fingerprint: `fixture-${index}`, masters_signature: `${signature}||${missingSignature}`,
      estimated_pedestal_adu: null, sessions: 2,
      session_details: [
        { fingerprint: `session-one-${index}`, masters_signature: signature, estimated_pedestal_adu: null, lights: 2 },
        { fingerprint: `session-two-${index}`, masters_signature: missingSignature, estimated_pedestal_adu: null, lights: 1 },
      ],
    };
    if (withCalibration) {
      for (const [masterIndex, name] of [bias, dark, darkFlat, flat].entries()) {
        writeSyntheticMonoStack(path.join(masterRoot, name), masterIndex, true);
      }
    }
    const remembered = {
      job_id: jobId,
      artifact_revision: `synthetic-${index}`,
      accepted_only: false,
      created_unix_seconds: 1_760_000_000 + index,
      // Must track STACK_PREVIEW_CACHE_VERSION in src/server/stack_preview.rs.
      // The server hides remembered stacks from an older build, so a stale
      // number here leaves the color panel with no channels to combine.
      cache_version: 15,
      group: {
        index: 0,
        target_id: 2,
        target_name: 'Beta Field',
        filter_name: filterName,
        state: 'ready',
        phase: 'ready',
        total_candidates: 3,
        eligible_frames: 3,
        quality_excluded: 0,
        missing_files: 0,
        processed_frames: 3,
        accepted_frames: 3,
        rejected_frames: 0,
        output_channels: 1,
        sky_orientation: {
          convention: 'source_frame',
          version: 1,
          source: 'sky_anchor',
          output_width: 512,
          output_height: 384,
          source_to_output: {
            matrix: [[1, 0], [0, 1]],
            translation_x: 0,
            translation_y: 0,
          },
        },
        reference_image_id: 4,
        total_exposure_seconds: 180,
        preview_url: null,
        fits_url: null,
        error: null,
        input_images: [],
        frames: [],
        ...(withCalibration ? { calibration } : {}),
      },
    };
    if (withCalibration) {
      fs.writeFileSync(path.join(cacheRoot, jobId, 'manifest.json'), JSON.stringify({
        schema_version: 1, database_id: databaseId, project_id: projectId,
        job_id: jobId, artifact_revision: remembered.artifact_revision,
        state: 'completed', accepted_only: false,
        created_unix_seconds: remembered.created_unix_seconds,
        cache_version: remembered.cache_version, stacking_version: '0.14.0',
        groups: [remembered.group], error: null,
      }));
    }
    return remembered;
  });
  fs.mkdirSync(cacheRoot, { recursive: true });
  fs.writeFileSync(
    path.join(cacheRoot, `latest-project-${projectId}.json`),
    JSON.stringify({
      schema_version: 1,
      database_id: databaseId,
      project_id: projectId,
      updated_unix_seconds: 1_760_000_100,
      groups,
    }, null, 2)
  );
}

/** A one-shot-color stack: three planes of a small star field, as a debayered
 *  build leaves it, with its manifest and the project's latest index. */
function seedSyntheticOscStack(databaseId: string, projectId: number): void {
  const cacheRoot = path.join(process.env.PSF_GUARD_E2E_TMP!, 'cache', databaseId, 'stack-previews');
  const jobId = 'c'.repeat(64);
  const width = 96;
  const height = 64;
  const values = new Float32Array(width * height * 3);
  for (let plane = 0; plane < 3; plane += 1) {
    for (let y = 0; y < height; y += 1) {
      for (let x = 0; x < width; x += 1) {
        const dx = x - 40;
        const dy = y - 30;
        values[plane * width * height + y * width + x] =
          [120, 100, 90][plane] + 900 * Math.exp(-(dx * dx + dy * dy) / 8);
      }
    }
  }
  const cards = [
    'SIMPLE  =                    T'.padEnd(80),
    fitsIntegerCard('BITPIX', -32),
    fitsIntegerCard('NAXIS', 3),
    fitsIntegerCard('NAXIS1', width),
    fitsIntegerCard('NAXIS2', height),
    fitsIntegerCard('NAXIS3', 3),
    'END'.padEnd(80),
  ];
  const headerText = cards.join('');
  const header = Buffer.alloc(Math.ceil(headerText.length / 2880) * 2880, 0x20);
  header.write(headerText, 0, 'ascii');
  const pixels = Buffer.alloc(values.length * 4);
  values.forEach((value, index) => pixels.writeFloatBE(value, index * 4));
  const padding = Buffer.alloc((2880 - (pixels.length % 2880)) % 2880);
  fs.mkdirSync(path.join(cacheRoot, jobId), { recursive: true });
  fs.writeFileSync(path.join(cacheRoot, jobId, 'group-0.fits'), Buffer.concat([header, pixels, padding]));
  const group = {
    index: 0, target_id: 2, target_name: 'Beta Field', filter_name: 'B', state: 'ready',
    phase: 'ready', total_candidates: 3, eligible_frames: 3, quality_excluded: 0,
    missing_files: 0, processed_frames: 3, accepted_frames: 3, rejected_frames: 0,
    output_channels: 3,
    sky_orientation: {
      convention: 'source_frame', version: 1, source: 'sky_anchor',
      output_width: width, output_height: height,
      source_to_output: { matrix: [[1, 0], [0, 1]], translation_x: 0, translation_y: 0 },
    },
    reference_image_id: 4, total_exposure_seconds: 180, preview_url: null, fits_url: null,
    error: null, input_images: [], frames: [],
    // Built when a Gaia catalog was installed that the test server lacks,
    // so the calibrated preview is out of date.
    color_calibration: { status: 'skipped', reason: 'too_few_stars', detail: 'only 3 stars' },
    color_calibration_basis: {
      reference_image_id: 4, solution_fingerprint: null,
      catalog: {
        name: 'gaia_photometry', path: '/gone/stars-gaia-photometry.bin', format: 'SEIZAPH1',
        size_bytes: 1, modified_unix_seconds: 1,
      },
    },
  };
  const remembered = {
    job_id: jobId, artifact_revision: 'synthetic-osc', accepted_only: false,
    created_unix_seconds: 1_760_000_200, cache_version: 15, group,
  };
  fs.writeFileSync(path.join(cacheRoot, jobId, 'manifest.json'), JSON.stringify({
    schema_version: 1, database_id: databaseId, project_id: projectId, job_id: jobId,
    artifact_revision: remembered.artifact_revision, state: 'completed', accepted_only: false,
    created_unix_seconds: remembered.created_unix_seconds, cache_version: 15,
    stacking_version: '0.14.0', groups: [group], error: null,
  }));
  fs.writeFileSync(path.join(cacheRoot, `latest-project-${projectId}.json`), JSON.stringify({
    schema_version: 1, database_id: databaseId, project_id: projectId,
    updated_unix_seconds: 1_760_000_300, groups: [remembered],
  }, null, 2));
}

test('builds automatic narrowband on its regular card and shows the resolved processing', async ({ page, request }, testInfo) => {
  test.setTimeout(120_000);
  seedSyntheticColorStacks(dbId, 2);
  await page.setViewportSize({ width: 1440, height: 1000 });
  await page.goto(`/#/stacks?db=${encodeURIComponent(dbId)}&project=2`);
  const card = page.locator('article.stack-color-card[data-color-kind="narrowband"]:not([data-color-combination])');
  await expect(card).toHaveCount(1);
  await expect(card.getByRole('combobox', { name: /narrowband palette/ })).toHaveValue('automatic');
  await expect(card.getByRole('combobox', { name: /SHO stars/ })).toHaveValue('automatic');
  const processing = card.locator('.stack-color-processing');
  await expect(processing).not.toHaveAttribute('open');
  await processing.locator(':scope > summary').click();
  await openProcessingSteps(processing);
  await expect(processing.getByRole('combobox', { name: 'Narrowband channel stretch' })).toHaveValue('shared');
  await expect(processing.getByRole('checkbox', { name: 'Narrowband balance', exact: true })).toBeChecked();
  await expect(processing.getByRole('spinbutton', { name: 'OIII boost' })).toHaveValue('1');
  await processing.locator(':scope > summary').click();
  await openProcessingSteps(processing);
  const started = page.waitForResponse((response) => response.request().method() === 'POST'
    && /stack-previews\/color$/.test(new URL(response.url()).pathname));
  await card.getByRole('button', { name: 'Build SHO color preview', exact: true }).click();
  const response = await started;
  expect(response.request().postDataJSON()).toMatchObject({ automatic_palette: true, stars: 'automatic' });
  await expect(card.locator('.stack-preview-progress')).toHaveAttribute('data-stack-color-state', 'completed', { timeout: 90_000 });
  const catalog = (await (await request.get(`/api/db/${dbId}/projects/2/stack-previews/color`)).json()).data;
  const built = catalog.jobs.find((job: { automatic_palette?: boolean }) => job.automatic_palette);
  expect(built.palette).toBe('sho');
  expect(['rgb', 'narrowband']).toContain(built.narrowband_resolution.stars);
  expect(built.narrowband_resolution.detail).toBeTruthy();
  expect(built.narrowband_balance.channels).toHaveLength(3);
  const download = await request.get(built.fits_url, FITS_DOWNLOAD);
  expect(download.ok()).toBe(true);
  expect((await download.body()).subarray(0, 2880).toString('ascii')).toContain("DISPLAY");
  await processing.locator(':scope > summary').click();
  await openProcessingSteps(processing);
  await expect(processing).toContainText(/applied|identity|skipped/);
  const maskRadius = processing.getByRole('spinbutton', { name: 'Balance star mask radius' });
  if (!(await maskRadius.isVisible())) await processing.getByText('Stretch and narrowband balance', { exact: true }).click();
  await maskRadius.fill('8');
  await processing.getByRole('spinbutton', { name: 'Reduce green excess' }).fill('0.2');
  await processing.getByRole('spinbutton', { name: 'RGB star reduction' }).fill('0.4');
  const updated = page.waitForResponse((response) => response.request().method() === 'POST' && /stack-previews\/color$/.test(new URL(response.url()).pathname));
  await processing.getByRole('button', { name: 'Apply processing stack' }).click();
  expect((await updated).request().postDataJSON()).toMatchObject({ processing: { narrowband: { green_reduction: 0.2, star_reduction: 0.4, balance: { star_mask_radius: 8 } } } });
  await expect(card.locator('.stack-preview-progress')).toHaveAttribute('data-stack-color-state', 'completed', { timeout: 90_000 });
  await processing.locator(':scope > summary').click();
  await openProcessingSteps(processing);
  await card.locator(':scope > header').scrollIntoViewIfNeeded();
  await page.screenshot({ path: testInfo.outputPath('automatic-narrowband.png') });
});

for (const kind of ['rgb', 'lrgb'] as const) {
test(`builds an explicit combined card (${kind.toUpperCase()}) and reports missing continuum evidence`, async ({ page, request }, testInfo) => {
  test.setTimeout(120_000);
  seedSyntheticColorStacks(dbId, 2);
  await page.goto(`/#/stacks?db=${encodeURIComponent(dbId)}&project=2`);
  const custom = page.locator(`details.stack-color-custom[data-color-kind="${kind}"]`).filter({ has: page.locator('article[data-color-combination="emission"]') });
  await custom.locator(':scope > summary').click();
  const card = custom.locator('article[data-color-combination="emission"]');
  const processing = card.locator('.stack-color-processing');
  await processing.locator(':scope > summary').click();
  await openProcessingSteps(processing);
  await expect(processing.getByRole('combobox', { name: 'Continuum mode' })).toHaveValue('automatic');
  await processing.getByText('Advanced fit and saturation limits', { exact: true }).click();
  const matching = processing.getByRole('checkbox', { name: 'Match continuum PSFs' });
  await matching.check();
  await expect(processing.getByRole('spinbutton', { name: 'Continuum target FWHM' })).toBeVisible();
  await processing.getByRole('combobox', { name: 'Continuum mode' }).selectOption('manual');
  await expect(matching).toBeEnabled();
  await matching.uncheck();
  const ratio = processing.getByRole('spinbutton', { name: 'OIII stellar B/G flux ratio' });
  await ratio.fill('1.5'); await ratio.clear();
  await expect(ratio).toBeEmpty();
  await processing.getByRole('combobox', { name: 'Continuum mode' }).selectOption('automatic');
  await processing.screenshot({ path: testInfo.outputPath('combined-processing-controls.png') });
  await processing.locator(':scope > summary').click();
  await openProcessingSteps(processing);
  await card.getByRole('button', { name: `Build ${kind.toUpperCase()} + emission custom color preview`, exact: true }).click();
  await expect(card.locator('.stack-preview-progress')).toHaveAttribute('data-stack-color-state', 'completed', { timeout: 90_000 });
  await expect(card.getByRole('region', { name: 'Continuum results' })).toContainText('Skipped');
  await expect(card).toContainText('ready with warnings');
  const catalog = (await (await request.get(`/api/db/${dbId}/projects/2/stack-previews/color`)).json()).data;
  const built = catalog.jobs.find((job: { kind: string; combination?: string }) => job.kind === kind && job.combination === 'emission');
  expect(built.continuum).toHaveLength(3);
  expect(built.continuum.every((line: { status: string }) => line.status === 'skipped')).toBe(true);
  const report = await request.get(built.continuum[0].report_url);
  expect(report.ok()).toBe(true);
  expect((await report.json()).reason).toBe('unknown_saturation');
  await processing.locator(':scope > summary').click();
  await openProcessingSteps(processing);
  const method = processing.getByRole('combobox', { name: 'Continuum method' });
  await expect(method).toHaveValue('one_scale');
  await method.selectOption('galaxy');
  await processing.getByRole('spinbutton', { name: 'Color cutoff' }).fill('12');
  await method.selectOption('stars');
  await expect(processing.getByRole('spinbutton', { name: 'Color cutoff' })).toHaveCount(0);
  await processing.getByRole('spinbutton', { name: 'Strength %', exact: true }).fill('90');
  await method.scrollIntoViewIfNeeded();
  await page.screenshot({ path: testInfo.outputPath('continuum-by-color.png') });
  const byColor = page.waitForResponse((response) => response.request().method() === 'POST' && /stack-previews\/color$/.test(new URL(response.url()).pathname));
  await processing.getByRole('button', { name: 'Apply processing stack' }).click();
  expect((await byColor).request().postDataJSON()).toMatchObject({ processing: { emission: { mode: 'automatic', color: { colors: 'stars', strength: 0.9, edge: 12 } } } });
  await expect(card.locator('.stack-preview-progress')).toHaveAttribute('data-stack-color-state', 'completed', { timeout: 90_000 });
  await expect(card.getByRole('region', { name: 'Continuum results' })).toContainText('Producer clipping maps');
  await processing.locator(':scope > summary').click();
  await openProcessingSteps(processing);
  await processing.getByRole('combobox', { name: 'Continuum mode' }).selectOption('off');
  const started = page.waitForResponse((response) => response.request().method() === 'POST' && /stack-previews\/color$/.test(new URL(response.url()).pathname));
  await processing.getByRole('button', { name: 'Apply processing stack' }).click();
  expect((await started).request().postDataJSON()).toMatchObject({ combination: 'emission', processing: { emission: { mode: 'off' } } });
  await expect(card.locator('.stack-preview-progress')).toHaveAttribute('data-stack-color-state', 'completed', { timeout: 90_000 });
  await page.screenshot({ path: testInfo.outputPath('combined-emission.png') });
});

}

test('refuses RC-Astro values past the tool range beside Apply, where the server refusals show too', async ({ page }, testInfo) => {
  test.setTimeout(120_000);
  seedSyntheticColorStacks(dbId, 2);
  await page.route('**/api/tools/rc-astro', (route) => route.fulfill({ json: {
    success: true,
    data: {
      available: true,
      executable: 'e2e-capabilities-fixture',
      tools: [{
        schema_version: 6, cli_version: '2.6.6', key: 'bxt',
        name: 'RC-Astro BlurXTerminator', ml_version: 5, licensed: true, license_message: null,
        parameters: [
          { name: 'ss', flag: '--ss', label: 'Sharpen Stars', description: 'Amount of stellar sharpening',
            kind: { type: 'float', default: 0.5, min: 0, max: 0.7 } },
          { name: 'sn', flag: '--sn', label: 'Sharpen Nonstellar', description: 'Amount of nonstellar sharpening',
            kind: { type: 'float', default: 0.5, min: 0, max: 1 } },
        ],
      }],
    }, error: null,
  } }));
  await page.setViewportSize({ width: 1440, height: 1100 });
  await page.goto(`/#/stacks?db=${encodeURIComponent(dbId)}&project=2`);
  const card = page.locator('.stack-color-card[data-color-kind="rgb"]:not([data-color-combination])');
  await card.getByRole('button', { name: 'Build RGB color preview' }).click();
  await expect(card.locator('.stack-preview-progress')).toHaveAttribute(
    'data-stack-color-state', 'completed', { timeout: 90_000 }
  );
  let starts = 0;
  await page.route(/\/stack-previews\/color$/, (route) => {
    if (route.request().method() !== 'POST') return route.continue();
    starts += 1;
    return route.fulfill({ status: 400, json: {
      success: false, data: null, error: 'RC-Astro BlurXTerminator is not licensed on this server',
    } });
  });
  const processing = card.locator('.stack-color-processing');
  await processing.locator(':scope > summary').click();
  await openProcessingSteps(processing);
  await processing.getByRole('radio', { name: 'Set in this build' }).click();
  const red = processing.getByRole('region', { name: 'R input linear processing' });
  await red.getByRole('checkbox', { name: 'RC-Astro BlurXTerminator' }).check();
  await red.getByRole('spinbutton', { name: 'Sharpen Stars' }).fill('0.9');
  await red.getByRole('spinbutton', { name: 'Sharpen Nonstellar' }).fill('0.9');
  await expect(red.getByRole('spinbutton', { name: 'Sharpen Stars' })).toHaveAttribute('aria-invalid', 'true');
  await processing.getByRole('button', { name: 'Apply processing stack' }).click();
  const refusal = processing.getByRole('alert');
  await expect(refusal).toHaveText('R: RC-Astro BlurXTerminator: Sharpen Stars must be between 0 and 0.7');
  await expect(refusal).toBeInViewport();
  expect(starts).toBe(0);
  await processing.screenshot({ path: testInfo.outputPath('rc-astro-range-refusal.png') });

  // Within range, the request goes out; the server's refusal lands beside the button.
  await red.getByRole('spinbutton', { name: 'Sharpen Stars' }).fill('0.6');
  await processing.getByRole('button', { name: 'Apply processing stack' }).click();
  await expect(refusal).toHaveText('RC-Astro BlurXTerminator is not licensed on this server');
  await expect(refusal).toBeInViewport();
  expect(starts).toBe(1);
  await processing.screenshot({ path: testInfo.outputPath('rc-astro-server-refusal.png') });
});

test("follows the channel cards, and starts its own settings from a card's deconvolution", async ({ page }, testInfo) => {
  test.setTimeout(180_000);
  seedSyntheticColorStacks(dbId, 2);
  await page.setViewportSize({ width: 1440, height: 1100 });
  await page.goto(`/#/stacks?db=${encodeURIComponent(dbId)}&project=2`);

  // The R card shows a deconvolution. The synthetic stacks have no stars to
  // measure a PSF from, so its saved processing comes from a route.
  const redJob = (2).toString(16).padStart(64, '0');
  const deconvolution = {
    psf_fwhm_pixels: 3.1, iterations: 1, amount: 0.35, noise_fraction: 0.001, max_correction: 2,
  };
  await page.route(new RegExp(`/stack-previews/${redJob}/0/stretch\\?`), (route) => {
    if (route.request().method() !== 'GET') return route.continue();
    const model = { type: 'auto-mtf', target_median: 0.2, shadows_clip: -2.8 };
    const stretchId = 'f'.repeat(64);
    return route.fulfill({ json: { success: true, error: null, data: {
      schema_version: 2, stretch_id: stretchId, stretch_version: '0.1.0',
      deconvolution_version: null, deconvolution_id: null,
      config: { model, color_strategy: 'linked', max_analysis_samples: 1 },
      request: { model, color_strategy: 'linked', deconvolution, rc_astro: null },
      resolved_plan: {}, source_transfer: 'linear', input_range: null,
      linked_statistics: { min: 0, max: 1, median: 0.2, mad: 0.1, count: 4 },
      channel_statistics: [], luminance_statistics: null, deconvolution: null,
      preview_url: `/api/db/${dbId}/stack-previews/stretch/${stretchId}/preview`,
      original_preview_url: `/api/db/${dbId}/stack-previews/stretch/${stretchId}/preview?size=original`,
      fits_url: null,
    } } });
  });

  const card = page.locator('.stack-color-card[data-color-kind="rgb"]:not([data-color-combination])');
  await card.getByRole('button', { name: 'Build RGB color preview' }).click();
  await expect(card.locator('.stack-preview-progress')).toHaveAttribute(
    'data-stack-color-state', 'completed', { timeout: 90_000 }
  );
  const processing = card.locator('.stack-color-processing');
  await processing.locator(':scope > summary').click();
  await openProcessingSteps(processing);
  // A new build follows the cards. The route above stands in for R's card
  // in the browser only, so the server's build found nothing to run.
  const channels = processing.getByRole('group', { name: 'Channel processing' });
  await expect(channels.getByRole('radio', { name: 'From each channel card' }))
    .toHaveAttribute('aria-checked', 'true');
  await expect(channels).toContainText(
    'Each input runs the steps its channel card applied (R: deconvolution).'
  );
  // The lane shows what the build ran, and what the card shows since.
  const redLane = processing.getByRole('region', { name: 'R input linear processing' });
  await expect(redLane).toContainText(
    'Its channel card applied no deconvolution or RC-Astro steps. ' +
    'The card now applies: deconvolution.'
  );
  await processing.screenshot({ path: testInfo.outputPath('color-follows-channel-cards.png') });
  // Setting the tools here starts from what the cards show.
  await channels.getByRole('radio', { name: 'Set in this build' }).click();
  const redDeconvolution = redLane.getByRole('region', { name: 'R input deconvolution' });
  await expect(redDeconvolution.getByRole('checkbox', { name: 'Deconvolution' })).toBeChecked();
  await expect(redDeconvolution.getByRole('spinbutton', { name: 'Deconvolution Iterations' }))
    .toHaveValue('1');
  // G's and B's cards show no tools, so their inputs get none.
  await expect(processing.getByRole('region', { name: 'G input deconvolution' })
    .getByRole('checkbox', { name: 'Deconvolution' })).not.toBeChecked();
  await processing.screenshot({ path: testInfo.outputPath('color-channel-processing.png') });
  await processing.getByRole('button', { name: 'Apply processing stack' }).click();
  // The new composition deconvolves R, which the first one skipped.
  const phaseDetails = card.locator('.stack-color-phase-details');
  await phaseDetails.locator('summary').click();
  await expect(phaseDetails.locator('li[data-phase="deconvolving_inputs"]'))
    .toHaveAttribute('data-phase-state', 'completed', { timeout: 90_000 });
  await expect(card.locator('.stack-preview-progress')).toHaveAttribute(
    'data-stack-color-state', 'completed', { timeout: 90_000 }
  );
});

test('retains RC-Astro color steps in saved setups on desktop and mobile', async ({ page }, testInfo) => {
  test.setTimeout(120_000);
  seedSyntheticColorStacks(dbId, 2);
  await page.route('**/api/tools/rc-astro', (route) => route.fulfill({ json: {
    success: true,
    data: {
      available: true,
      executable: 'e2e-capabilities-fixture',
      tools: [{
        schema_version: 6, cli_version: '2.6.6', key: 'bxt',
        name: 'RC-Astro BlurXTerminator', ml_version: 4, licensed: true,
        license_message: 'Test capability fixture',
        parameters: [{ name: 'ss', flag: '--ss', label: 'Sharpen Stars',
          description: 'Amount of stellar sharpening',
          kind: { type: 'float', default: 0.5, min: 0, max: 0.7 } }],
      }],
    }, error: null,
  } }));
  await page.setViewportSize({ width: 1440, height: 1100 });
  await page.goto(`/#/stacks?db=${encodeURIComponent(dbId)}&project=2`);
  const card = page.locator('.stack-color-card[data-color-kind="rgb"]:not([data-color-combination])');
  await card.getByRole('button', { name: 'Build RGB color preview' }).click();
  await expect(card.locator('.stack-preview-progress')).toHaveAttribute(
    'data-stack-color-state', 'completed', { timeout: 90_000 }
  );
  const processing = card.locator('.stack-color-processing');
  await processing.locator(':scope > summary').click();
  await openProcessingSteps(processing);
  await processing.getByRole('radio', { name: 'Set in this build' }).click();
  const red = processing.getByRole('region', { name: 'R input linear processing' });
  await red.getByRole('checkbox', { name: 'RC-Astro BlurXTerminator' }).check();
  await red.getByRole('spinbutton', { name: 'Sharpen Stars' }).fill('0.2');
  const setups = processing.locator('.processing-setups-bar');
  await setups.getByRole('button', { name: /Save as/ }).click();
  await setups.getByRole('textbox', { name: 'New setup name' }).fill('RC color test');
  await setups.getByRole('button', { name: 'Save current settings', exact: true }).click();
  await expect(setups.getByRole('combobox', { name: 'Saved color processing setups' })
    .locator('option', { hasText: 'RC color test' })).toHaveCount(1);
  const setupsDocument = (await (await page.request.get('/api/processing-setups')).json()).data;
  const saved = setupsDocument.setups.find((entry: { name: string }) => entry.name === 'RC color test');
  // A step is saved with its category and provider; `tool` stays for a
  // release from before providers.
  expect(saved.settings.input_rc_astro.red.steps).toEqual([{ category: 'sharpen', provider: 'bxt', tool: 'bxt', parameters: { ss: 0.2 } }]);
  await page.reload();
  await processing.locator(':scope > summary').click();
  await openProcessingSteps(processing);
  await setups.getByRole('combobox', { name: 'Saved color processing setups' })
    .selectOption({ label: 'RC color test' });
  await setups.getByRole('button', { name: 'Apply setup' }).click();
  await expect(red.getByRole('checkbox', { name: 'RC-Astro BlurXTerminator' })).toBeChecked();
  await expect(red.getByRole('spinbutton', { name: 'Sharpen Stars' })).toHaveValue('0.2');
  const preview = card.locator('.stack-color-image img');
  await expect.poll(() => preview.evaluate((element) => {
    const image = element as HTMLImageElement;
    return image.complete && image.naturalWidth > 0 && image.naturalHeight > 0;
  })).toBe(true);
  await red.evaluate((element) => element.scrollIntoView({ block: 'center' }));
  await red.screenshot({ path: testInfo.outputPath('rc-astro-color-desktop.png') });
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(red.getByRole('spinbutton', { name: 'Sharpen Stars' })).toBeVisible();
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
  const mobileTools = red.locator('.stack-rc-astro-controls');
  await mobileTools.evaluate((element) => element.scrollIntoView({ block: 'center' }));
  expect(await mobileTools.evaluate((element) => element.scrollWidth <= element.clientWidth + 1))
    .toBe(true);
  await mobileTools.screenshot({ path: testInfo.outputPath('rc-astro-color-mobile.png') });
});

test('processing FITS downloads are explicit and fit desktop and phone panels', async ({ page }, testInfo) => {
  test.setTimeout(120_000);
  seedSyntheticColorStacks(dbId, 2);
  // Render real cached stacks, with deterministic processing-result metadata:
  // this layout check needs no licensed RC-Astro tool on the test server.
  await page.route('**/projects/2/stack-previews/color**', async (route) => {
    if (route.request().method() !== 'GET') return route.continue();
    const response = await route.fetch();
    const body = await response.json();
    const addResults = (job: StackColorJob) => {
      if (job.state !== 'completed') return;
      const fits = `/api/db/${dbId}/stack-previews/color/${job.job_id}/fits?v=${job.artifact_revision}`;
      job.resolved_color_rc_astro = { cli_version: '2.6.6', steps: [], has_stars: false, fits_url: fits };
      job.resolved_input_rc_astro = { red: {
        cli_version: '2.6.6', steps: [], has_stars: true, fits_url: fits, stars_fits_url: fits,
      } };
    };
    if (Array.isArray(body.data?.jobs)) body.data.jobs.forEach(addResults);
    else if (body.data?.job_id) addResults(body.data);
    await route.fulfill({ response, json: body });
  });
  await page.setViewportSize({ width: 1440, height: 1100 });
  await page.goto(`/#/stacks?db=${encodeURIComponent(dbId)}&project=2`);
  const card = page.locator('.stack-color-card[data-color-kind="rgb"]:not([data-color-combination])');
  await card.getByRole('button', { name: 'Build RGB color preview' }).click();
  await expect(card.locator('.stack-preview-progress')).toHaveAttribute('data-stack-color-state', 'completed', { timeout: 90_000 });
  const processing = card.locator('.stack-color-processing');
  await processing.locator(':scope > summary').click();
  await openProcessingSteps(processing);
  const red = processing.getByRole('region', { name: 'R input linear processing' });
  const together = processing.getByRole('region', { name: 'Processing on the color channels together' });
  const download = together.getByRole('link', { name: 'Download processed color channels FITS' });
  await expect(download).toBeVisible();
  await expect(red.getByRole('link', { name: 'Download R input starless FITS' })).toBeVisible();
  await expect(red.getByRole('link', { name: 'Download R input stars FITS' })).toBeVisible();
  for (const [width, size] of [[1440, 'desktop'], [390, 'phone'], [320, 'narrow-phone']] as const) {
    await page.setViewportSize({ width, height: 1100 });
    for (const section of [red, together]) {
      const links = section.locator('.stack-fits-download');
      for (const link of await links.all()) {
        await expect(link).toHaveAttribute('download', '');
        expect(await link.evaluate((element) => {
          const link = element.getBoundingClientRect();
          const parent = element.parentElement!.getBoundingClientRect();
          return element.scrollWidth <= element.clientWidth + 1 && link.left >= parent.left && link.right <= parent.right + 1;
        })).toBe(true);
        expect(await link.evaluate((element) => parseFloat(getComputedStyle(element).fontSize))).toBeLessThan(12);
      }
      expect(await section.evaluate((element) => element.scrollWidth <= element.clientWidth + 1)).toBe(true);
    }
    if (width === 320) {
      expect(await download.locator('span').evaluate((element) =>
        element.getBoundingClientRect().height > parseFloat(getComputedStyle(element).lineHeight) + 1
      )).toBe(true);
    }
    await red.screenshot({ path: testInfo.outputPath(`fits-downloads-${size}.png`) });
    await processing.getByRole('group', { name: 'Process linear color', exact: true })
      .screenshot({ path: testInfo.outputPath(`color-fits-download-${size}.png`) });
  }
  await download.focus();
  await page.keyboard.press('Tab');
  await page.keyboard.press('Shift+Tab');
  await expect(download).toBeFocused();
  expect(await download.evaluate((element) => getComputedStyle(element).outlineStyle)).toBe('solid');
  const saved = page.waitForEvent('download');
  await page.keyboard.press('Enter');
  expect((await saved).suggestedFilename()).toMatch(/\.fits$/i);
});

test('runs RC-Astro on the color channels together', async ({ page }, testInfo) => {
  test.setTimeout(120_000);
  seedSyntheticColorStacks(dbId, 2);
  const float = (name: string, label: string, max: number) => ({
    name, flag: `--${name}`, label, description: label,
    kind: { type: 'float', default: 0.5, min: name === 'ash' ? -0.5 : 0, max },
  });
  const flag = (name: string, label: string, fallback: boolean) => ({
    name, flag: `--${name}`, label, description: label, kind: { type: 'bool', default: fallback },
  });
  const tool = (key: string, name: string, parameters: unknown[]) => ({
    schema_version: 6, cli_version: '2.6.6', key, name, ml_version: 4, licensed: true,
    license_message: 'Test capability fixture', parameters,
  });
  await page.route('**/api/tools/rc-astro', (route) => route.fulfill({ json: {
    success: true,
    data: {
      available: true,
      executable: 'e2e-capabilities-fixture',
      tools: [
        tool('bxt', 'RC-Astro BlurXTerminator', [
          float('ss', 'Sharpen Stars', 0.7), float('ash', 'Adjust Star Halos', 0.5),
          float('nsd', 'Nonstellar PSF Diameter', 8), flag('ansp', 'Auto Nonstellar PSF', true),
          float('sn', 'Sharpen Nonstellar', 1), flag('lp', 'Lunar/Planetary', false),
        ]),
        tool('nxt', 'RC-Astro NoiseXTerminator', [float('dn', 'Denoise', 1)]),
        tool('sxt', 'RC-Astro StarXTerminator', [flag('stars', 'Generate Star Image', false)]),
      ],
    }, error: null,
  } }));
  await page.setViewportSize({ width: 1440, height: 1100 });
  await page.goto(`/#/stacks?db=${encodeURIComponent(dbId)}&project=2`);
  const card = page.locator('.stack-color-card[data-color-kind="rgb"]:not([data-color-combination])');
  await card.getByRole('button', { name: 'Build RGB color preview' }).click();
  await expect(card.locator('.stack-preview-progress')).toHaveAttribute(
    'data-stack-color-state', 'completed', { timeout: 90_000 }
  );
  // The build ran no RC-Astro on the channels together.
  const phaseDetails = card.locator('.stack-color-phase-details');
  await phaseDetails.locator('summary').click();
  await expect(phaseDetails.locator('li[data-phase="rc_astro_color"]'))
    .toHaveAttribute('data-phase-state', 'skipped');

  const processing = card.locator('.stack-color-processing');
  await processing.locator(':scope > summary').click();
  await openProcessingSteps(processing);
  const together = processing.getByRole('region', { name: 'Processing on the color channels together' });
  await expect(together.getByRole('checkbox', { name: 'RC-Astro StarXTerminator' })).toHaveCount(0);
  await together.getByRole('checkbox', { name: 'RC-Astro BlurXTerminator' }).check();
  await expect(together.getByRole('checkbox', { name: 'Correct only' })).toBeChecked();
  await expect(together.getByRole('spinbutton', { name: 'Sharpen Stars' })).toBeDisabled();
  await together.getByRole('checkbox', { name: 'RC-Astro NoiseXTerminator' }).check();
  await expect(processing.getByRole('group', { name: 'Process linear color', exact: true }).locator(':scope > summary')).toContainText('BXT + NXT');
  await together.evaluate((element) => element.scrollIntoView({ block: 'center' }));
  await together.screenshot({ path: testInfo.outputPath('color-channels-together-desktop.png') });

  // This server has no rc-astro and no worker is connected: preparing the
  // build fails before anything runs, and the refusal shows beside Apply,
  // saying which step.
  await processing.getByRole('button', { name: 'Apply processing stack' }).click();
  await expect(processing.getByRole('alert')).toHaveText(
    'RC-Astro on the color channels cannot run: rc-astro is not installed on this server or on a connected worker',
    { timeout: 30_000 }
  );
  await expect(card.locator('.stack-color-image img')).toBeVisible();
  const refusal = processing.getByRole('alert');
  await refusal.evaluate((element) => element.scrollIntoView({ block: 'center' }));
  await expect(refusal).toBeInViewport();
  const refusalBox = (await refusal.boundingBox())!;
  const actionsBox = (await processing.getByRole('button', { name: 'Apply processing stack' })
    .boundingBox())!;
  await page.screenshot({
    path: testInfo.outputPath('color-channels-refusal.png'),
    clip: {
      x: refusalBox.x - 8, y: refusalBox.y - 8, width: refusalBox.width + 16,
      height: actionsBox.y + actionsBox.height - refusalBox.y + 16,
    },
  });

  await page.setViewportSize({ width: 390, height: 844 });
  await expect(together.getByRole('checkbox', { name: 'Correct only' })).toBeVisible();
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
  await together.evaluate((element) => element.scrollIntoView({ block: 'center' }));
  expect(await together.evaluate((element) => element.scrollWidth <= element.clientWidth + 1))
    .toBe(true);
  await together.screenshot({ path: testInfo.outputPath('color-channels-together-mobile.png') });
});

// The built-in color pipeline the server seeds the "Default" setup with.
const BUILT_IN_COLOR_PIPELINE = JSON.parse(fs.readFileSync(
  fileURLToPath(new URL('../../crates/shared/psf-studio-core/src/default_color.json', import.meta.url)), 'utf8'
));

interface ListedSetup { name: string; kind: string; updated_unix_seconds: number }

/** Setups are global and survive a database reset. Leave only the seeded
 *  "Default" Color setup, marked as the default and holding the built-in
 *  pipeline, so a test that edits or re-marks it cannot reach the next.
 *  A Default saved again here has timestamps, so it is no longer the
 *  unedited seed ("Not edited" in Settings): once an earlier test has
 *  edited it, later tests cannot rely on the unedited state. */
async function resetProcessingSetups(request: APIRequestContext) {
  const listed = async () => (await (await request.get('/api/processing-setups')).json()).data as {
    setups: ListedSetup[]; default_color: string | null;
  };
  const seed = (await listed()).setups.find((setup) => setup.name === 'Default');
  // An untouched seed has no time; anything else is saved over.
  if (seed?.kind !== 'color' || seed.updated_unix_seconds !== 0) {
    const saved = await request.post('/api/processing-setups', {
      data: { name: 'Default', kind: 'color', settings: BUILT_IN_COLOR_PIPELINE },
    });
    expect(saved.ok()).toBe(true);
  }
  const marked = await request.put('/api/processing-setups/Default/default');
  expect(marked.ok()).toBe(true);
  for (const setup of (await listed()).setups) {
    if (setup.name === 'Default') continue;
    const response = await request.delete(`/api/processing-setups/${encodeURIComponent(setup.name)}`);
    expect(response.ok()).toBe(true);
  }
  const reset = await listed();
  expect(reset.default_color).toBe('Default');
  expect(reset.setups.map((setup) => setup.name)).toEqual(['Default']);
}

test.beforeEach(async ({ request }, testInfo) => {
  await resetDatabases(request);
  await resetProcessingSetups(request);
  const entry = await registerFixtureDb(request, {
    name: 'Stack Preview e2e',
    // Removing a registry entry preserves its cache; each test needs its own slug.
    slug: `stack-preview-e2e-${testInfo.line}-${testInfo.repeatEachIndex}-${testInfo.retry}`,
  });
  dbId = entry.id;
  await waitForCacheReady(request, dbId);
  // The fixture mixes exposure lengths within a filter. These tests cover
  // one stack per channel, so both projects choose to stack exposures together.
  for (const projectId of [1, 2]) {
    const mixed = await request.put(
      `/api/db/${encodeURIComponent(dbId)}/projects/${projectId}/processing-settings`,
      { data: { split_exposure_groups: false } },
    );
    expect(mixed.ok()).toBe(true);
  }
});

test('inspects exact calibration masters across mono sessions and color channels', async ({ page, request }, testInfo) => {
  test.setTimeout(180_000);
  seedSyntheticColorStacks(dbId, 2, true);
  await page.setViewportSize({ width: 1440, height: 1000 });
  await page.route('**/images/*/preview?*', (route) => route.abort());
  await page.goto(`/#/stacks?db=${encodeURIComponent(dbId)}&project=2`);
  const catalogResponse = page.waitForResponse((response) => response.url().includes('/calibration-masters?'));
  await page.getByRole('button', { name: 'Inspect calibration masters for R', exact: true }).click();
  const catalog: StackCalibrationMasters = (await (await catalogResponse).json()).data;
  expect(catalog.masters).toHaveLength(5);
  expect(catalog.masters.filter((master) => master.available)).toHaveLength(4);
  expect(catalog.masters.find((master) => master.kind === 'bias')?.usages).toHaveLength(2);
  const dialog = page.getByRole('dialog', { name: /Beta Field/ });
  const selector = dialog.getByRole('combobox', { name: 'Master' });
  const image = dialog.getByTestId('stack-inspector-image');

  for (const master of catalog.masters.filter((entry) => entry.available)) {
    await selector.selectOption(master.id);
    await expect(image).toHaveAttribute('src', new RegExp(master.id));
    await expect(image).toBeVisible({ timeout: 30_000 });
    await expect.poll(() => image.evaluate((element: HTMLImageElement) => element.complete && element.naturalWidth)).toBe(512);
    const pixels = await image.evaluate((element: HTMLImageElement) => {
      const canvas = document.createElement('canvas');
      canvas.width = element.naturalWidth;
      canvas.height = element.naturalHeight;
      const context = canvas.getContext('2d')!;
      context.drawImage(element, 0, 0);
      const values = context.getImageData(0, 0, canvas.width, canvas.height).data;
      const levels = new Set<number>();
      let mono = true;
      for (let index = 0; index < values.length; index += 4) {
        levels.add(values[index]);
        mono &&= values[index] === values[index + 1] && values[index] === values[index + 2];
      }
      return { levels: levels.size, mono };
    });
    expect(pixels.levels).toBeGreaterThan(32);
    expect(pixels.mono).toBe(true);
    const download = await request.get(master.fits_url!, FITS_DOWNLOAD);
    expect(download.ok()).toBe(true);
    const original = fs.readFileSync(path.join(process.env.PSF_GUARD_E2E_TMP!, 'cache', dbId, 'calibration-masters', master.label));
    expect(Buffer.compare(await download.body(), original)).toBe(0);
  }

  const availableFlat = catalog.masters.find((master) => master.kind === 'flat' && master.available)!;
  await selector.selectOption(availableFlat.id);
  await expect(image).toHaveAttribute('src', new RegExp(availableFlat.id));
  await expect(image).toBeVisible();
  await dialog.getByRole('button', { name: '100%', exact: true }).click();
  const transform = await image.evaluate((element) => element.style.transform);
  const midtone = dialog.getByRole('slider', { name: 'Master midtone' });
  await midtone.focus();
  for (let step = 0; step < 15; step += 1) await midtone.press('ArrowRight');
  await expect(image).toHaveAttribute('src', /midtone=0.35/);
  await expect(image).toBeVisible({ timeout: 30_000 });
  expect(await image.evaluate((element) => element.style.transform)).toBe(transform);
  await dialog.screenshot({ path: testInfo.outputPath('calibration-masters-desktop.png') });

  await page.setViewportSize({ width: 390, height: 844 });
  await dialog.getByRole('button', { name: 'Fit', exact: true }).click();
  await expect(dialog).toBeInViewport();
  await expect(dialog.getByRole('link', { name: 'Download master FITS' })).toBeVisible();
  expect(await dialog.evaluate((element) => element.scrollWidth <= element.clientWidth + 1)).toBe(true);
  expect(await dialog.locator('.calibration-master-controls').evaluate((element) => element.scrollWidth <= element.clientWidth + 1)).toBe(true);
  expect(await image.evaluate((element) => element.getBoundingClientRect().height)).toBeGreaterThan(100);
  await dialog.screenshot({ path: testInfo.outputPath('calibration-masters-mobile.png') });
  await selector.selectOption(catalog.masters.find((master) => !master.available)!.id);
  await expect(dialog.getByRole('status').filter({ hasText: /master|file|available/i })).toBeVisible();
  await expect(image).toHaveCount(0);
  await expect(dialog.getByRole('link', { name: 'Download master FITS' })).toHaveCount(0);
  await dialog.getByRole('button', { name: 'Close calibration master inspector' }).click();

  await page.setViewportSize({ width: 1440, height: 1000 });
  const rgb = page.locator('.stack-color-card[data-color-kind="rgb"]:not([data-color-combination])').first();
  await rgb.getByRole('button', { name: 'Build RGB color preview', exact: true }).click();
  await expect(rgb.locator('[data-stack-color-state]')).toHaveAttribute('data-stack-color-state', 'completed', { timeout: 90_000 });
  const colorResponse = page.waitForResponse((response) => response.url().includes('/color/') && response.url().includes('/calibration-masters?'));
  await rgb.getByRole('button', { name: 'Inspect calibration masters for RGB', exact: true }).click();
  const colorCatalog: StackCalibrationMasters = (await (await colorResponse).json()).data;
  const sharedBias = colorCatalog.masters.filter((master) => master.kind === 'bias');
  expect(sharedBias).toHaveLength(1);
  expect(sharedBias[0].usages).toHaveLength(6);
  await dialog.getByRole('combobox', { name: 'Master' }).selectOption(sharedBias[0].id);
  await expect(dialog.getByTestId('stack-inspector-image')).toBeVisible({ timeout: 30_000 });
  await expect(dialog.locator('.calibration-master-provenance')).toContainText(/Session 2/);
  await dialog.getByRole('button', { name: 'Close calibration master inspector' }).click();
});

test('builds a real three-frame Seiza stack and exposes its frame decisions', async ({
  page,
}, testInfo) => {
  // Two real builds (each bounded at 210 s below), three artifact searches
  // and several reloads: 240 s left a slow runner timing out in the last
  // steps although every one of them passed.
  test.setTimeout(480_000);
  await page.setViewportSize({ width: 1440, height: 1600 });

  // This spec is about the stack queue. Keep the ordinary image-preview queue
  // out of the way so the large FITS fixture is not decoded twice in parallel.
  await page.route('**/images/*/preview?*', (route) => route.abort());
  await page.goto(`/#/stacks?db=${encodeURIComponent(dbId)}&project=1`);

  const panel = page.locator('.stack-preview-panel');
  await expect(panel).toBeVisible({ timeout: 15_000 });
  await expect(panel).toContainText('integrate the 3 images');
  // With no size chosen, a card fills a 1440px window's row.
  const gridColumns = await panel.locator('.stack-preview-grid').evaluate(
    (grid) => getComputedStyle(grid).gridTemplateColumns.split(' ').filter(Boolean).length
  );
  expect(gridColumns).toBe(1);
  await panel.getByRole('button', { name: 'Build channel', exact: true }).click();

  const progress = panel.locator('.stack-preview-progress');
  await expect(progress).toBeVisible();
  await expect(progress).toHaveAttribute('data-stack-state', /queued|running/);
  await expect(progress).toContainText(/\d+\/3 frames/);
  await expect(panel.locator('.stack-preview-metrics')).toBeVisible();

  const liveImage = panel.getByRole('img', { name: /live stack preview/i });
  await expect(liveImage).toBeVisible({ timeout: 90_000 });
  const liveUrl = await liveImage.getAttribute('src');
  expect(liveUrl).toContain('live=true');
  const liveResponse = await page.request.get(liveUrl!);
  expect(liveResponse.status()).toBe(200);
  expect(liveResponse.headers()['cache-control']).toBe('private, no-store');

  const results = panel.locator('.stack-preview-results');
  await expect(results).toHaveAttribute('data-job-state', 'completed', {
    timeout: 210_000,
  });
  await expect(panel.locator('.stack-group-state.ready')).toHaveText('ready');
  await expect(progress).toHaveAttribute('data-stack-state', 'ready');
  await expect(progress).toContainText('3/3 frames');
  await expect(panel).toContainText('Alpha M44');
  await expect(panel.locator('.stack-preview-channel')).toHaveText('B');
  await expect(panel.getByRole('heading', { name: /Stacks/ })).toBeVisible();
  // Builds keep the reference frame's rotation, so no sky-orientation marker.
  await expect(panel.locator('.stack-preview-orientation')).toHaveCount(0);

  const preview = panel.getByRole('img', { name: /stack preview/i });
  await expect(preview).toBeVisible();
  await page.waitForFunction(
    (element) =>
      element instanceof HTMLImageElement && element.complete && element.naturalWidth > 0,
    await preview.elementHandle(),
    { timeout: 30_000 }
  );

  const integrated = Number(
    await panel.locator('.stack-preview-metrics > div').first().locator('strong').textContent()
  );
  expect(integrated).toBeGreaterThanOrEqual(2);

  // The build measured its signal-to-noise against depth on the way past, so
  // the card carries the curve, the ideal it is read against, and a verdict.
  const curve = panel.locator('.stack-snr');
  await expect(curve).toBeVisible();
  await expect(curve.locator('.stack-snr-order')).toHaveText('Reference-first capture');
  await expect(curve.locator('.stack-snr-chart .stack-snr-measured')).toBeVisible();
  await expect(curve.locator('.stack-snr-chart .stack-snr-ideal')).toBeVisible();
  await expect(curve.locator('.stack-snr-verdict')).toHaveCount(1);
  await expect(curve).toContainText('noise exponent');

  const fitsLink = panel.getByRole('link', { name: 'Download linear FITS' });
  const fitsHref = await fitsLink.getAttribute('href');
  expect(fitsHref).toMatch(/\/stack-previews\/[a-f0-9]{64}\/0\/fits\?v=[a-f0-9-]+$/);
  const jobId = fitsHref!.match(/\/stack-previews\/([a-f0-9]{64})\/0\/fits/)![1];
  const fitsHead = await page.request.head(fitsHref!);
  expect(fitsHead.status()).toBe(200);
  expect(fitsHead.headers()['content-type']).toContain('application/fits');
  expect(fitsHead.headers()['content-disposition']).toMatch(/attachment; filename=.*\.fits/);
  expect(Number(fitsHead.headers()['content-length'])).toBeGreaterThan(10_000_000);
  const fitsResponse = await page.request.get(fitsHref!, FITS_DOWNLOAD);
  const fitsHeaderText = (await fitsResponse.body()).subarray(0, 2880).toString('ascii');
  expect(fitsHeaderText).toContain('STACKCNT');
  expect(fitsHeaderText).toContain('STACKREJ');
  // The curve's summary travels with the pixels.
  expect(fitsHeaderText).toContain('SNRORDER');
  expect(fitsHeaderText).toContain('SNRSLOPE');
  expect(fitsHeaderText).toContain('SNRVERDT');
  // The build keeps the reference frame's rotation, so it neither reprojects
  // the pixels nor stamps the canonical sky-up WCS over them.
  expect(fitsHeaderText).not.toContain('SKYORIEN');
  expect(fitsHeaderText).not.toContain('N-UP E-LEFT');

  // The published mapping is what artifact search and background protection
  // read back, so the build must record which way it laid the pixels out.
  const jobResponse = await page.request.get(
    `/api/db/${encodeURIComponent(dbId)}/projects/1/stack-previews/${jobId}`
  );
  expect(jobResponse.status()).toBe(200);
  const builtGroup = (await jobResponse.json()).data.groups[0];
  const orientation = builtGroup.sky_orientation;
  // The curve is published beside the FITS, so it outlives the job list.
  expect(builtGroup.snr.order).toBe('capture');
  expect(builtGroup.snr.points.length).toBeGreaterThanOrEqual(3);
  const snrHref = builtGroup.snr_url as string;
  const snrResponse = await page.request.get(snrHref);
  expect(snrResponse.status()).toBe(200);
  const sidecar = await snrResponse.json();
  expect(sidecar.points.map((point: { frames: number }) => point.frames)).toEqual(
    builtGroup.snr.points.map((point: { frames: number }) => point.frames)
  );
  // Noise has to fall as frames are added, and the reading has to follow it.
  const noise = sidecar.points.map((point: { noise: number }) => point.noise);
  expect(noise[noise.length - 1]).toBeLessThan(noise[0]);
  expect(sidecar.analysis.noise_exponent).toBeLessThan(0);
  expect(['improving', 'diminishing', 'plateau', 'degrading']).toContain(
    sidecar.analysis.verdict
  );
  expect(orientation.convention).toBe('source_frame');
  expect(['sky_anchor', 'pier_side', 'exposure_majority']).toContain(orientation.source);
  expect(orientation.output_width).toBeGreaterThan(0);
  expect(orientation.output_height).toBeGreaterThan(0);

  const defaultPreviewSrc = await preview.getAttribute('src');
  const stretchControls = panel.locator('.stack-preview-card .stack-stretch-controls');
  await stretchControls.locator('summary').click();
  await expect(
    stretchControls.locator('.processing-setups-bar').getByRole('combobox', {
      name: 'Saved view processing setups',
    })
  ).toBeVisible();
  await expect(stretchControls.getByRole('checkbox', { name: 'Deconvolution' }))
    .not.toBeChecked();
  await expect(stretchControls).toContainText('this is off unless enabled');
  await stretchControls.getByRole('checkbox', { name: 'Deconvolution' }).check();
  await stretchControls.getByRole('spinbutton', { name: 'Deconvolution Iterations' }).fill('1');
  // A view with no processing applied opens with the stretch a new stretch
  // starts as. This test applies Auto MTF.
  const stretchModel = stretchControls.getByRole('combobox', {
    name: 'Alpha M44 B stretch model',
  });
  await expect(stretchModel).toHaveValue('layered-hdr');
  await stretchModel.selectOption('auto-mtf');
  await stretchControls.getByRole('spinbutton', { name: 'Alpha M44 B Target median' }).fill('0.25');
  await stretchControls.getByRole('button', { name: 'Apply processing' }).click();
  await expect(stretchControls).toContainText(
    '3.1px deconv · Auto MTF applied',
    { timeout: 30_000 }
  );
  await expect(preview).toHaveAttribute(
    'src',
    /\/stack-previews\/stretch\/[a-f0-9]{64}\/preview$/
  );
  if (process.env.PSF_GUARD_CAPTURE_DOCS === '1') {
    const docs = path.resolve(process.cwd(), '..', 'docs');
    fs.mkdirSync(docs, { recursive: true });
    await panel.locator('.stack-preview-card').screenshot({
      path: path.join(docs, 'stack-preview-stretch.png'),
    });
  }

  // RA/Dec in the inspector comes from an integrated frame's plate solution,
  // so solve the frame that has only acquisition coordinates.
  const solve = await page.request.post(
    `/api/db/${encodeURIComponent(dbId)}/images/2/astrometry`,
    { timeout: 60_000 }
  );
  expect(solve.ok()).toBeTruthy();

  await panel.getByRole('button', { name: 'Inspect full size' }).click();
  const inspector = page.getByRole('dialog', { name: /Alpha M44/i });
  await expect(inspector).toBeVisible();
  // The inspector fills the window, as the reviewer's detail view does.
  expect(await inspector.boundingBox()).toEqual({ x: 0, y: 0, width: 1440, height: 1600 });

  const fullSizeImage = inspector.getByTestId('stack-inspector-image');
  await page.waitForFunction(
    (element) =>
      element instanceof HTMLImageElement && element.complete && element.naturalWidth > 2400,
    await fullSizeImage.elementHandle(),
    { timeout: 60_000 }
  );
  const fullSizeDimensions = await fullSizeImage.evaluate((image) => ({
    width: image.naturalWidth,
    height: image.naturalHeight,
  }));
  expect(fullSizeDimensions.width).toBeGreaterThan(2400);
  expect(fullSizeDimensions.height).toBeGreaterThan(1600);
  await expect(inspector).toContainText(
    `${fullSizeDimensions.width} × ${fullSizeDimensions.height}`
  );

  const fullSizeSrc = await fullSizeImage.getAttribute('src');
  expect(fullSizeSrc).toContain('/stack-previews/stretch/');
  expect(fullSizeSrc).toContain('size=original');
  const fullSizeHead = await page.request.head(fullSizeSrc!);
  expect(fullSizeHead.status()).toBe(200);
  expect(fullSizeHead.headers()['content-type']).toContain('image/png');

  const deconvolvedFits = inspector.getByRole('link', {
    name: 'Download deconvolved linear FITS',
  });
  const deconvolvedFitsHref = await deconvolvedFits.getAttribute('href');
  expect(deconvolvedFitsHref).toMatch(
    /\/stack-previews\/stretch\/[a-f0-9]{64}\/fits$/
  );
  const deconvolvedResponse = await page.request.get(deconvolvedFitsHref!, FITS_DOWNLOAD);
  expect(deconvolvedResponse.status()).toBe(200);
  const deconvolvedHeader = (await deconvolvedResponse.body())
    .subarray(0, 2880)
    .toString('ascii');
  expect(deconvolvedHeader).toContain('SEIZADC');
  expect(deconvolvedHeader).toContain('RL-GAUSS');
  expect(deconvolvedHeader).toContain('DCFWHM');
  expect(deconvolvedHeader).toContain('DCITER');

  await inspector.getByRole('button', { name: '100%' }).click();
  await expect(inspector.locator('.zoom-percentage-compact')).toHaveText('100%');
  const transformBeforePan = await fullSizeImage.evaluate((image) => image.style.transform);
  const canvas = inspector.locator('.stack-inspector-canvas');
  const canvasBox = await canvas.boundingBox();
  expect(canvasBox).not.toBeNull();
  const panFromCentre = async () => {
    await page.mouse.move(canvasBox!.x + canvasBox!.width / 2, canvasBox!.y + canvasBox!.height / 2);
    await page.mouse.down();
    await page.mouse.move(
      canvasBox!.x + canvasBox!.width / 2 + 120,
      canvasBox!.y + canvasBox!.height / 2 + 80,
      { steps: 4 }
    );
    await page.mouse.up();
  };
  await panFromCentre();
  await expect
    .poll(() => fullSizeImage.evaluate((image) => image.style.transform))
    .not.toBe(transformBeforePan);
  const transformAfterPan = await fullSizeImage.evaluate((image) => image.style.transform);

  // M and R read the stack's linear value and sky position into a box that
  // follows the pointer.
  const readout = inspector.getByTestId('pointer-readout');
  await page.keyboard.press('m');
  await page.keyboard.press('r');
  await page.mouse.move(canvasBox!.x + canvasBox!.width * 0.4, canvasBox!.y + canvasBox!.height * 0.45);
  await expect(readout.getByTestId('pointer-readout-value')).toHaveText(/^-?\d/, { timeout: 15_000 });
  await expect(readout.getByTestId('pointer-readout-sky')).toHaveText(/^RA 08h\d\dm.* Dec \+\d\d°/);
  const readoutBox = (await readout.boundingBox())!;
  expect(readoutBox.x).toBeCloseTo(canvasBox!.x + canvasBox!.width * 0.4 + 14, 0);
  expect(readoutBox.y).toBeCloseTo(canvasBox!.y + canvasBox!.height * 0.45 + 14, 0);

  // The stack's Sky context solves the stack's own pixels, pointed by the
  // solved frame carried onto its grid, and draws its sky as a frame's.
  const skyContext = inspector.getByTestId('astrometry-panel');
  await skyContext.getByRole('button', { name: /Solve field/ }).click();
  await expect(skyContext).toContainText('Hinted solve', { timeout: 90_000 });
  await expect(skyContext.getByText('M 44')).toBeVisible();
  await skyContext.getByRole('button', { name: /Show sky overlay/ }).click();
  const stackSky = inspector.getByTestId('stack-inspector-astrometry-overlay');
  await expect(stackSky).toBeVisible();
  await expect(stackSky.getByText('M 44')).toBeVisible();
  await skyContext.getByRole('button', { name: /Sky overlay on/ }).click();
  await expect(stackSky).toHaveCount(0);

  // S marks the stack's stars and P shows its PSF view, as on a frame.
  await page.keyboard.press('s');
  await expect(fullSizeImage).toHaveAttribute('src', /\/fits\/annotated\?/);
  await page.waitForFunction(
    (element) => element instanceof HTMLImageElement && element.complete && element.naturalWidth > 0
      && element.src.includes('/fits/annotated'),
    await fullSizeImage.elementHandle(),
    { timeout: 90_000 }
  );
  await page.keyboard.press('p');
  const psfView = inspector.getByTestId('stack-inspector-psf');
  await page.waitForFunction(
    (element) => element instanceof HTMLImageElement && element.complete && element.naturalWidth > 0,
    await psfView.elementHandle(),
    { timeout: 90_000 }
  );
  // P took the stars' place, so turning it off shows the stack again.
  await page.keyboard.press('p');
  await expect(psfView).toHaveCount(0);
  await expect(fullSizeImage).not.toHaveAttribute('src', /\/fits\/annotated/);
  // Back to the view the artifact search below starts from.
  await inspector.getByRole('button', { name: 'Fit', exact: true }).click();
  await inspector.getByRole('button', { name: '100%' }).click();
  await panFromCentre();
  await expect
    .poll(() => fullSizeImage.evaluate((image) => image.style.transform))
    .toBe(transformAfterPan);
  await page.mouse.move(canvasBox!.x + canvasBox!.width * 0.4, canvasBox!.y + canvasBox!.height * 0.45);
  await expect(readout.getByTestId('pointer-readout-sky')).toHaveText(/^RA 08h\d\dm.* Dec \+\d\d°/);

  if (process.env.PSF_GUARD_CAPTURE_DOCS === '1') {
    const docs = path.resolve(process.cwd(), '..', 'docs');
    fs.mkdirSync(path.join(docs, 'images'), { recursive: true });
    for (const [viewport, file] of [
      [{ width: 1440, height: 900 }, 'stack-preview-inspection.png'],
      [{ width: 390, height: 844 }, 'images/stack-inspector-readout-phone.png'],
    ] as const) {
      await page.setViewportSize(viewport);
      await inspector.getByRole('button', { name: 'Fit', exact: true }).click();
      const box = (await canvas.boundingBox())!;
      await page.mouse.move(box.x + box.width * 0.4, box.y + box.height * 0.45);
      await expect(readout.getByTestId('pointer-readout-value')).toHaveText(/^-?\d/, { timeout: 15_000 });
      await inspector.locator('.detail-info').evaluate((sidebar) => sidebar.scrollTo(0, 0));
      await inspector.screenshot({ path: path.join(docs, file), animations: 'disabled' });
    }
    // Back to the view the artifact search below starts from.
    await page.setViewportSize({ width: 1440, height: 1600 });
    await inspector.getByRole('button', { name: 'Fit', exact: true }).click();
    await inspector.getByRole('button', { name: '100%' }).click();
    await panFromCentre();
    await expect
      .poll(() => fullSizeImage.evaluate((image) => image.style.transform))
      .toBe(transformAfterPan);
  }

  // Turn the readout off again for the artifact search below.
  await page.keyboard.press('m');
  await page.keyboard.press('r');
  await expect(readout).toHaveCount(0);

  await inspector.getByRole('button', { name: 'Find source artifact' }).click();

  // Dragging past the largest searchable region clamps the box. It used to
  // vanish mid-drag, which read as the selection cancelling itself. The
  // inspector is at 100%, so one screen pixel is one image pixel here.
  const marquee = inspector.getByTestId('stack-artifact-region');
  const longDragX = Math.min(canvasBox!.width - 20, 760);
  const longDragY = Math.min(canvasBox!.height - 20, 660);
  expect(longDragX, 'canvas too narrow to drag past the limit').toBeGreaterThan(560);
  expect(longDragY, 'canvas too short to drag past the limit').toBeGreaterThan(560);
  await page.mouse.move(canvasBox!.x + 10, canvasBox!.y + 10);
  await page.mouse.down();
  await page.mouse.move(canvasBox!.x + longDragX, canvasBox!.y + longDragY, { steps: 6 });
  await expect(marquee).toBeVisible();
  const midDrag = await marquee.boundingBox();
  expect(Math.round(midDrag!.width)).toBe(512);
  expect(Math.round(midDrag!.height)).toBe(512);
  await expect(inspector.locator('.stack-inspector-hint')).toContainText('512px is as wide');
  await page.mouse.up();
  await expect(marquee).toBeVisible();
  await expect(inspector.getByRole('button', { name: 'Search this region' })).toBeVisible();

  await inspector.getByRole('button', { name: 'Find source artifact' }).click();
  await page.mouse.move(canvasBox!.x + 160, canvasBox!.y + 140);
  await page.mouse.down();
  await page.mouse.move(canvasBox!.x + 280, canvasBox!.y + 230, { steps: 4 });
  await page.mouse.up();
  await expect(inspector.getByTestId('stack-artifact-region')).toBeVisible();
  await inspector.getByRole('button', { name: 'Search this region' }).click();
  const suspects = inspector.getByRole('complementary', { name: 'Source-frame search results' });
  await expect(suspects).toContainText('Source-frame ranking');
  await expect(suspects.locator('.stack-artifact-result')).toHaveCount(3, { timeout: 90_000 });
  await expect(suspects.locator('.stack-artifact-result').first()).toContainText('σ peak');
  await expect(suspects.getByRole('button', { name: 'Inspect source image' })).toHaveCount(3);
  for (const crop of await suspects.locator('.stack-artifact-result > img').all()) {
    await expect.poll(() => crop.evaluate((image) => (
      image instanceof HTMLImageElement && image.complete && image.naturalWidth > 0
    ))).toBe(true);
  }

  if (process.env.PSF_GUARD_CAPTURE_DOCS === '1') {
    const docs = path.resolve(process.cwd(), '..', 'docs');
    fs.mkdirSync(docs, { recursive: true });
    await page.setViewportSize({ width: 1440, height: 900 });
    await inspector.screenshot({ path: path.join(docs, 'stack-artifact-finder.png'), animations: 'disabled' });
    await page.setViewportSize({ width: 1440, height: 1600 });
  }

  await page.keyboard.press('Escape');
  await expect(inspector).toHaveCount(0);
  const firstProcessedSrc = await preview.getAttribute('src');
  await stretchControls.getByRole('spinbutton', { name: 'Alpha M44 B Target median' }).fill('0.3');
  await stretchControls.getByRole('button', { name: 'Apply processing' }).click();
  await expect.poll(() => preview.getAttribute('src')).not.toBe(firstProcessedSrc);
  const deconvolutionRoot = path.join(
    process.env.PSF_GUARD_E2E_TMP!, 'cache', dbId, 'stack-previews', 'deconvolution'
  );
  expect(fs.readdirSync(deconvolutionRoot)).toHaveLength(1);
  const persistedProcessingSrc = await preview.getAttribute('src');
  await page.reload();
  await expect(preview).toHaveAttribute('src', persistedProcessingSrc!);
  await stretchControls.locator('summary').click();
  await expect(stretchControls.getByRole('checkbox', { name: 'Deconvolution' })).toBeChecked();
  await expect(stretchControls.getByRole('spinbutton', { name: 'Alpha M44 B Target median' }))
    .toHaveValue('0.3');
  const selectionUrl = `/api/db/${encodeURIComponent(dbId)}/stack-previews/${jobId}/0/stretch`;
  const staleRevert = await page.request.delete(`${selectionUrl}?v=old-revision`);
  expect(staleRevert.status()).toBe(409);
  expect((await (await page.request.get(selectionUrl)).json()).data.request.deconvolution)
    .not.toBeNull();
  await stretchControls.getByRole('button', { name: 'Revert processing' }).click();
  await expect(preview).toHaveAttribute('src', defaultPreviewSrc!);
  await expect(stretchControls).toContainText('Deconvolution off');
  await page.reload();
  await expect(preview).toHaveAttribute('src', defaultPreviewSrc!);
  expect((await (await page.request.get(selectionUrl)).json()).data).toBeNull();

  const fitsPath = path.join(
    process.env.PSF_GUARD_E2E_TMP!,
    'cache',
    dbId,
    'stack-previews',
    jobId,
    'group-0.fits'
  );
  const fitsHeader = Buffer.alloc(9);
  const fitsFile = fs.openSync(fitsPath, 'r');
  fs.readSync(fitsFile, fitsHeader, 0, fitsHeader.length, 0);
  fs.closeSync(fitsFile);
  expect(fitsHeader.toString('ascii')).toBe('SIMPLE  =');

  const latestResponse = await page.request.get(
    `/api/db/${encodeURIComponent(dbId)}/projects/1/stack-previews/latest`
  );
  expect(latestResponse.status()).toBe(200);
  const latestPayload = await latestResponse.json();
  expect(latestPayload.data.groups).toHaveLength(1);
  expect(latestPayload.data.groups[0].job_id).toBe(jobId);

  if (process.env.PSF_GUARD_CAPTURE_DOCS === '1') {
    const docs = path.resolve(process.cwd(), '..', 'docs');
    fs.mkdirSync(docs, { recursive: true });
    await panel.screenshot({ path: path.join(docs, 'stack-preview.png') });
  }

  const details = panel.locator('.stack-preview-details');
  await details.locator('summary').click();
  await expect(details.locator('tbody tr')).toHaveCount(3);
  await expect(details).toContainText('reference');
  await expect(details).toContainText('accepted');

  if (process.env.PSF_GUARD_CAPTURE_DOCS === '1') {
    const docs = path.resolve(process.cwd(), '..', 'docs');
    await details.screenshot({ path: path.join(docs, 'stack-preview-decisions.png') });
  }

  // Changing policy marks the remembered result out of date without hiding it.
  const acceptedOnly = panel.getByRole('checkbox', { name: 'Accepted only' });
  await acceptedOnly.check();
  await expect(panel.locator('.stack-preview-card')).toHaveAttribute('data-outdated', 'true');
  await expect(panel.locator('.stack-preview-outdated')).toContainText('Accepted only changed');
  await expect(panel.getByRole('img', { name: /stack preview/i })).toBeVisible();
  await acceptedOnly.uncheck();
  await expect(panel.locator('.stack-preview-card')).toHaveAttribute('data-outdated', 'false');

  // A selection sent from Images is another input: the result built from
  // all three frames is out of date for it, and still shown.
  await page.goto(`/#/grid?db=${encodeURIComponent(dbId)}&project=1`);
  const gridCards = page.locator('.image-card');
  await expect(gridCards).toHaveCount(3, { timeout: 15_000 });
  await gridCards.nth(0).click();
  await gridCards.nth(1).click({ modifiers: [process.platform === 'darwin' ? 'Meta' : 'Control'] });
  await page.getByRole('button', { name: 'Stack selected' }).click();
  await expect(page.locator('.stacks-selection')).toContainText('2 images selected in Images');
  await expect(page.locator('.stack-preview-outdated')).toContainText('input images changed');
  await expect(page.getByRole('img', { name: /stack preview/i })).toBeVisible();
  await page.goto(`/#/stacks?db=${encodeURIComponent(dbId)}&project=1`);
  await expect(page.locator('.stack-preview-card')).toHaveAttribute('data-outdated', 'false');

  // The last successful per-channel result survives navigation and restart-like
  // page reloads without starting another stack job.
  const rememberedSrc = await panel
    .getByRole('img', { name: /stack preview/i })
    .getAttribute('src');
  await page.reload();
  const reloadedPanel = page.locator('.stack-preview-panel');
  await expect(reloadedPanel.locator('.stack-preview-results')).toHaveAttribute(
    'data-job-state', 'remembered'
  );
  await expect(reloadedPanel.getByRole('img', { name: /stack preview/i })).toBeVisible();
  expect(
    await reloadedPanel.getByRole('img', { name: /stack preview/i }).getAttribute('src')
  ).toBe(rememberedSrc);

  // Scheduler grade changes are independently detected even when the set of
  // image IDs is unchanged.
  const input = latestPayload.data.groups[0].group.input_images[0];
  const statusNames = ['pending', 'accepted', 'rejected'] as const;
  const changedStatus = input.grading_status === 2 ? 'accepted' : 'rejected';
  const gradeResponse = await page.request.put(
    `/api/db/${encodeURIComponent(dbId)}/images/${input.image_id}/grade`,
    { data: { status: changedStatus } }
  );
  expect(gradeResponse.ok()).toBe(true);
  await page.reload();
  await expect(page.locator('.stack-preview-outdated')).toContainText('image grades changed');

  const restoreResponse = await page.request.put(
    `/api/db/${encodeURIComponent(dbId)}/images/${input.image_id}/grade`,
    { data: { status: statusNames[input.grading_status] } }
  );
  expect(restoreResponse.ok()).toBe(true);
  await page.reload();
  await expect(page.locator('.stack-preview-card')).toHaveAttribute('data-outdated', 'false');

  // Rebuild just this channel. Its content-addressed job stays the same, but
  // the forced run receives a fresh artifact revision.
  const cachedSrc = await page.locator('.stack-preview-panel')
    .getByRole('img', { name: /stack preview/i })
    .getAttribute('src');
  await rebuildChannel(page, page.locator('.stack-preview-panel'));
  const rebuiltSrc = await page.locator('.stack-preview-panel')
    .getByRole('img', { name: /stack preview/i })
    .getAttribute('src');
  expect(rebuiltSrc).not.toBe(cachedSrc);

  // The chart folds away from its own heading, and the choice is remembered:
  // someone who folds it should not fold it again every session, or per card.
  const curveSection = page.locator('.stack-preview-panel .stack-snr');
  const curveHeading = curveSection.getByText('Signal-to-noise vs depth');
  await expect(curveSection).toHaveAttribute('open', '');
  await expect(curveSection.locator('.stack-snr-chart')).toBeVisible();

  await curveHeading.click();
  await expect(curveSection).not.toHaveAttribute('open', '');
  await expect(curveSection.locator('.stack-snr-chart')).toBeHidden();
  // Folded is not hidden: the heading and the verdict stay on the card, so
  // the answer is still one line rather than gone.
  await expect(curveHeading).toBeVisible();
  await expect(curveSection.locator('.stack-snr-verdict')).toBeVisible();

  // The native details toggle dispatches after its open attribute changes.
  // Let the preference handler finish before navigating away.
  await expect.poll(() => page.evaluate(() =>
    localStorage.getItem('psf-guard.stack-snr-curve')
  )).toBe('off');
  await page.reload();
  await expect(page.locator('.stack-preview-card')).toHaveCount(1);
  await expect(page.locator('.stack-preview-panel .stack-snr')).not.toHaveAttribute('open', '');

  // Folding changes nothing that was measured or published.
  const stillPublished = await page.request.get(snrHref!);
  expect(stillPublished.status()).toBe(200);

  await page.locator('.stack-preview-panel .stack-snr')
    .getByText('Signal-to-noise vs depth')
    .click();
  await expect(page.locator('.stack-preview-panel .stack-snr')).toHaveAttribute('open', '');

  // The stack's coverage and rejection maps are read when their section
  // is opened.
  const mapsSection = page.locator('.stack-preview-panel .stack-maps');
  await expect(mapsSection.getByRole('img')).toHaveCount(0);
  await mapsSection.getByText('Coverage and rejection maps').click();
  await expect(mapsSection.getByRole('img', { name: /coverage map/ })).toBeVisible();
  await expect(mapsSection.getByRole('img', { name: /rejected samples map/ })).toBeVisible();
  await expect(mapsSection).toContainText(/3 frames reached (each|every) part/);
  await mapsSection.screenshot({ path: testInfo.outputPath('stack-maps.png') });
});

test('keeps a running stack visible in the header and re-attaches the panel', async ({
  page,
}) => {
  // A real fixture stack finishes in seconds, so the in-flight report is
  // served from a stub. The server side of the same view is covered by the
  // `StackPreviewManager::active` unit tests.
  const jobId = 'a'.repeat(64);
  const group = {
    index: 0,
    target_id: 1,
    target_name: 'Alpha M44',
    filter_name: 'B',
    state: 'running',
    phase: 'stacking',
    total_candidates: 3,
    eligible_frames: 3,
    quality_excluded: 0,
    missing_files: 0,
    processed_frames: 1,
    accepted_frames: 1,
    rejected_frames: 0,
    output_channels: 1,
    reference_image_id: 1,
    total_exposure_seconds: 180,
    preview_url: null,
    fits_url: null,
    error: null,
    input_images: [],
    frames: [],
  };
  await page.route('**/api/stack-activity', (route) => route.fulfill({
    json: {
      success: true,
      data: {
        schema_version: 1,
        active: [{
          kind: 'mono',
          job_id: jobId,
          database_id: dbId,
          project_id: 1,
          state: 'running',
          label: 'Alpha M44 · B',
          detail: 'Registering frames',
          processed_units: 1,
          total_units: 3,
          created_unix_seconds: 1_760_000_000,
        }],
      },
      error: null,
      status: 'ready',
    },
  }));
  await page.route(`**/stack-previews/${jobId}`, (route) => route.fulfill({
    json: {
      success: true,
      data: {
        schema_version: 2,
        job_id: jobId,
        database_id: dbId,
        project_id: 1,
        state: 'running',
        accepted_only: false,
        created_unix_seconds: 1_760_000_000,
        artifact_revision: 'stub',
        cache_version: 7,
        stacking_version: '0.2.0',
        groups: [group],
        error: null,
      },
      error: null,
      status: 'ready',
    },
  }));

  // The job list, as the server builds it from that build.
  await stubJobs(page, () => [jobRow({
    key: `stack:${jobId}`, kind: 'stack', title: 'Stacking', scope: 'Alpha M44 · B', detail: '1/3 frames',
    percent: 100 / 3, queue: 'stack', stoppable: true, control: { kind: 'stack', job_id: jobId },
    hint: 'Registering frames', link: { view: 'stacks', db: dbId, project: 1 },
  })]);

  await page.goto(`/#/stacks?db=${encodeURIComponent(dbId)}&project=1`);

  // The panel re-attaches to a build it did not start.
  const progress = page.locator('.stack-preview-progress');
  await expect(progress).toHaveAttribute('data-stack-state', 'running', { timeout: 15_000 });
  await expect(progress).toContainText('1/3 frames');

  // The header keeps reporting it from every view.
  const activity = page.getByRole('button', { name: /Background jobs/ });
  const queue = page.getByRole('region', { name: 'Background jobs' });
  await activity.click();
  await expect(queue).toContainText('Stacking');
  await expect(queue).toContainText('Alpha M44 · B');
  await expect(queue).toContainText('1/3 frames');
  await page.keyboard.press('Escape');
  await page.getByRole('button', { name: 'Sequence' }).click();
  await expect(activity).toBeVisible();
  await page.getByRole('button', { name: 'Library' }).click();
  await activity.hover();
  await expect(queue).toContainText('Stacking');
});

test('re-applies processing to a rebuilt stack, showing the previous result meanwhile', async ({
  page,
}, testInfo) => {
  // Two real builds of the three-frame fixture and two real processing runs.
  test.setTimeout(480_000);
  await page.setViewportSize({ width: 1440, height: 1600 });
  await page.route('**/images/*/preview?*', (route) => route.abort());
  await page.goto(`/#/stacks?db=${encodeURIComponent(dbId)}&project=1`);
  const panel = page.locator('.stack-preview-panel');
  await panel.getByRole('button', { name: 'Build channel', exact: true }).click();
  const results = panel.locator('.stack-preview-results');
  await expect(results).toHaveAttribute('data-job-state', 'completed', { timeout: 210_000 });

  // A person processes the stack.
  const controls = panel.locator('.stack-preview-card .stack-stretch-controls');
  await controls.locator('summary').click();
  await controls.getByRole('checkbox', { name: 'Deconvolution' }).check();
  await controls.getByRole('combobox', { name: 'Alpha M44 B stretch model' })
    .selectOption('auto-mtf');
  await controls.getByRole('spinbutton', { name: 'Alpha M44 B Target median' }).fill('0.3');
  // The re-apply after the rebuild must outlast the panel's 1 s job poll.
  // At 4 iterations it took 0.9 s, so the card's first look could already
  // find the new result and never show the carried one. 30 take about 4.5 s.
  await controls.getByRole('spinbutton', { name: 'Deconvolution Iterations' }).fill('30');
  await controls.getByRole('button', { name: 'Apply processing' }).click();
  await expect(controls.locator('summary')).toContainText('3.1px deconv · Auto MTF applied', {
    timeout: 60_000,
  });
  const preview = panel.getByRole('img', { name: /stack preview/i });
  const processedSrc = await preview.getAttribute('src');
  expect(processedSrc).toMatch(/\/stack-previews\/stretch\/[a-f0-9]{64}\/preview$/);

  // Once the card has shown the carried result, hold its next looks until
  // this test has seen it: a fast re-apply could otherwise land first.
  let release!: () => void;
  const released = new Promise<void>((resolve) => { release = resolve; });
  let carriedSeen = false;
  await page.route(/\/stack-previews\/[0-9a-f]{64}\/0\/stretch\?/, async (route) => {
    if (route.request().method() !== 'GET') return route.continue();
    const response = await route.fetch();
    const body = await response.json();
    if (body.data?.reprocessing) {
      carriedSeen = true;
    } else if (carriedSeen) {
      await released;
    }
    return route.fulfill({ response, json: body });
  });

  // The stack is rebuilt: a new revision, with no processing of its own yet.
  await rebuildChannel(page, panel);
  const carried = panel.locator('.stack-preview-carried');
  await expect(carried).toContainText('From the previous stack · reprocessing', { timeout: 30_000 });
  await expect(preview).toHaveAttribute('src', processedSrc!);
  await expect(controls.locator('summary')).toContainText('applied to the previous stack');
  await panel.locator('.stack-preview-card').screenshot({
    path: testInfo.outputPath('reapply-carried.png'),
  });

  // The server re-applies it on its own and the card swaps in the result.
  release();
  await expect(carried).toHaveCount(0, { timeout: 60_000 });
  await expect(preview).toHaveAttribute('src', /\/stack-previews\/stretch\/[a-f0-9]{64}\/preview$/);
  expect(await preview.getAttribute('src')).not.toBe(processedSrc);
  await expect(controls.locator('summary')).toContainText('3.1px deconv · Auto MTF applied');
  await expect(controls.locator('summary')).not.toContainText('previous stack');

  // A reload restores the new stack's own processing.
  await page.reload();
  await expect(page.locator('.stack-preview-card .stack-stretch-controls summary'))
    .toContainText('3.1px deconv · Auto MTF applied');
  await expect(page.locator('.stack-preview-carried')).toHaveCount(0);
});

test('says what a processing run waits for, then its progress, and lists it in the header', async ({
  page,
}, testInfo) => {
  // No rc-astro is installed here, so the run's waiting and running answers
  // are served from stubs; the last poll goes to the server, which renders
  // the stretch for real. The server side of the queue is covered by the
  // `StackPreviewManager` processing-run unit tests.
  test.setTimeout(90_000);
  seedSyntheticColorStacks(dbId, 2, true);
  const redJob = (2).toString(16).padStart(64, '0');
  const runId = 'c'.repeat(64);
  let phase: 'idle' | 'queued' | 'running' | 'done' = 'idle';
  const build = {
    kind: 'mono', job_id: 'a'.repeat(64), database_id: dbId, project_id: 1, target_id: 1,
    state: 'running', label: 'Alpha M44 · B', detail: 'Registering frames',
    processed_units: 2, total_units: 3, created_unix_seconds: 1_760_000_000,
    progress_label: '2/3 frames',
  };
  const run = (running: boolean) => ({
    kind: 'processing', job_id: runId, database_id: dbId, project_id: 2, target_id: 2,
    state: running ? 'running' : 'queued', label: 'Beta Field · R',
    detail: running ? 'BlurXTerminator' : 'Waiting for the stack build of Alpha M44 · B to finish',
    processed_units: running ? 420 : 0, total_units: running ? 1000 : 0,
    created_unix_seconds: 1_760_000_100, queue_position: running ? null : 0,
    progress_label: running ? 'BlurXTerminator · 42%' : undefined,
    processing: {
      operation: 'BlurXTerminator', channel: 'R', stoppable: true,
      ...(running
        ? { stage: 'BlurXTerminator', fraction: 0.42, started_unix_seconds: 1_760_000_200 }
        : { waiting_for: 'the stack build of Alpha M44 · B' }),
    },
  });
  await page.route('**/api/stack-activity', (route) => route.fulfill({
    json: {
      success: true,
      data: {
        schema_version: 1,
        active: phase === 'queued' ? [build, run(false)] : phase === 'running' ? [run(true)] : [],
      },
      error: null,
    },
  }));
  // The job list, as the server builds it from the build and the run.
  const buildRow = jobRow({
    key: `stack:${build.job_id}`, kind: 'stack', title: 'Stacking', scope: 'Alpha M44 · B',
    detail: '2/3 frames', percent: 200 / 3, queue: 'stack', stoppable: true,
    control: { kind: 'stack', job_id: build.job_id }, hint: 'Registering frames',
    link: { view: 'stacks', db: dbId, project: 1, target: 1 },
  });
  const runRow = (running: boolean) => jobRow({
    key: `stack:${runId}`, kind: 'processing', title: 'BlurXTerminator', scope: 'Beta Field · R',
    detail: running ? '' : 'Waiting for the stack build of Alpha M44 · B',
    status: running ? 'running' : 'queued', percent: running ? 42 : null, queue: 'stack',
    position: running ? undefined : 0, stoppable: true, control: { kind: 'stack', job_id: runId },
    started_at: running ? 1_760_000_200 : undefined,
    link: { view: 'stacks', db: dbId, project: 2, target: 2 },
  });
  await stubJobs(page, () => (phase === 'queued' ? [buildRow, runRow(false)] : phase === 'running' ? [runRow(true)] : []));
  const posts: Array<string | null> = [];
  await page.route(`**/stack-previews/${redJob}/0/stretch*`, async (route) => {
    if (route.request().method() !== 'POST') return route.continue();
    const url = new URL(route.request().url());
    posts.push(url.searchParams.get('poll'));
    if (phase === 'queued') {
      return route.fulfill({ status: 202, json: { success: true, error: null, data: {
        pending: true, queued: true, queue_position: 0,
        stage: 'Waiting for the stack build of Alpha M44 · B to finish',
        waiting_for: 'the stack build of Alpha M44 · B',
      } } });
    }
    if (phase === 'running') {
      return route.fulfill({ status: 202, json: { success: true, error: null, data: {
        pending: true, queued: false, stage: 'RC-Astro BlurXTerminator', fraction: 0.42,
      } } });
    }
    // The run is done: the server renders and answers with the result.
    url.searchParams.delete('poll');
    return route.continue({ url: url.toString() });
  });

  await page.setViewportSize({ width: 1440, height: 1100 });
  await page.goto(`/#/stacks?db=${encodeURIComponent(dbId)}&project=2&target=2`);
  const card = page.locator('.stack-preview-card').filter({
    has: page.locator('.stack-preview-channel', { hasText: /^R$/ }),
  });
  await expect(card).toBeVisible({ timeout: 15_000 });
  const controls = card.locator('.stack-stretch-controls');
  await controls.locator('summary').click();
  const apply = controls.locator('.stack-stretch-actions button').first();
  await expect(apply).toHaveText('Apply processing');
  await expect(apply).toBeEnabled();

  phase = 'queued';
  await apply.click();
  await expect(apply).toHaveText('Waiting for the stack build of Alpha M44 · B to finish');
  await expect(apply).toBeDisabled();
  await expect(apply).toHaveAttribute('aria-busy', 'true');
  await controls.locator('.stack-stretch-actions').scrollIntoViewIfNeeded();
  await card.screenshot({ path: testInfo.outputPath('processing-queued.png') });

  // The header lists the run behind the build it waits for.
  const activity = page.getByRole('button', { name: /Background jobs/ });
  const queue = page.getByRole('region', { name: 'Background jobs' });
  // The chip counts the running build and the queued run (#869).
  await expect(activity).toHaveAccessibleName(/1 running, 1 queued/);
  await activity.click();
  const rows = queue.getByRole('listitem');
  await expect(rows).toHaveCount(2);
  await expect(rows.nth(0)).toContainText('Stacking');
  await expect(rows.nth(0)).toContainText('Alpha M44 · B');
  await expect(rows.nth(1)).toContainText('BlurXTerminator');
  await expect(rows.nth(1)).toContainText('Beta Field · R');
  await expect(rows.nth(1)).toContainText('queued · 1');
  await expect(rows.nth(1)).toContainText('Waiting for the stack build of Alpha M44 · B');
  await expect(queue.getByRole('link', { name: 'Go to BlurXTerminator: Beta Field · R' }))
    .toHaveAttribute('href', `#/stacks?db=${encodeURIComponent(dbId)}&project=2&target=2`);
  await queue.screenshot({ path: testInfo.outputPath('processing-header-queue.png') });
  await page.keyboard.press('Escape');

  phase = 'running';
  await expect(apply).toHaveText('Applying… 42% · BlurXTerminator', { timeout: 15_000 });
  await expect(activity).toContainText('42%');
  await card.screenshot({ path: testInfo.outputPath('processing-running.png') });

  phase = 'done';
  await expect(apply).toHaveText('Apply processing', { timeout: 15_000 });
  await expect(apply).toBeEnabled();
  await expect(controls.locator('summary')).toContainText('applied');
  await expect(card.locator('.stack-preview-image img')).toHaveAttribute(
    'src', /\/stack-previews\/stretch\/[a-f0-9]{64}\/preview$/
  );
  expect(posts[0]).toBeNull();
  expect(posts.slice(1).every((poll) => poll === 'true')).toBe(true);
});

test('shows a processing run asked for before the page opened, then its result', async ({
  page,
}, testInfo) => {
  // A person applied BlurXTerminator, left Stacks, and came back: this page
  // never sent the request, so the card learns of the run from the
  // background jobs alone. No rc-astro is installed here, so the activity
  // and job list are stubbed; the card's own stack is real.
  test.setTimeout(90_000);
  seedSyntheticColorStacks(dbId, 2, true);
  const redJob = (2).toString(16).padStart(64, '0');
  const runId = 'd'.repeat(64);
  let running = true;
  const run = {
    kind: 'processing', job_id: runId, database_id: dbId, project_id: 2, target_id: 2,
    state: 'running', label: 'Beta Field · R', detail: 'BlurXTerminator',
    processed_units: 420, total_units: 1000, created_unix_seconds: 1_760_000_100,
    queue_position: null, progress_label: 'BlurXTerminator · 42%', automatic: false,
    processing: {
      operation: 'BlurXTerminator', channel: 'R', stoppable: true,
      stack_job_id: redJob, group_index: 0,
      stage: 'BlurXTerminator', fraction: 0.42, started_unix_seconds: 1_760_000_200,
    },
  };
  await page.route('**/api/stack-activity', (route) => route.fulfill({
    json: { success: true, data: { schema_version: 1, active: running ? [run] : [] }, error: null },
  }));
  await stubJobs(page, () => (running ? [jobRow({
    key: `stack:${runId}`, kind: 'processing', title: 'BlurXTerminator', scope: 'Beta Field · R',
    detail: '', status: 'running', percent: 42, queue: 'stack', stoppable: true,
    control: { kind: 'stack', job_id: runId }, started_at: 1_760_000_200,
    link: { view: 'stacks', db: dbId, project: 2, target: 2 },
  })] : []));
  let savedReads = 0;
  await page.route(`**/stack-previews/${redJob}/0/stretch*`, (route) => {
    if (route.request().method() === 'GET') savedReads += 1;
    return route.continue();
  });

  await page.setViewportSize({ width: 1440, height: 1100 });
  await page.goto(`/#/stacks?db=${encodeURIComponent(dbId)}&project=2&target=2`);
  const card = page.locator('.stack-preview-card').filter({
    has: page.locator('.stack-preview-channel', { hasText: /^R$/ }),
  });
  await expect(card).toBeVisible({ timeout: 15_000 });
  const controls = card.locator('.stack-stretch-controls');
  await controls.locator('summary').click();
  const apply = controls.locator('.stack-stretch-actions button').first();
  await expect(apply).toHaveText('Applying… 42% · BlurXTerminator', { timeout: 15_000 });
  await expect(apply).toBeDisabled();
  await expect(apply).toHaveAttribute('aria-busy', 'true');
  await expect(controls).toHaveAttribute('open', '');
  // The viewport, not the card: the card is taller than the window, and
  // the header's job chip shows the same run.
  await page.screenshot({ path: testInfo.outputPath('processing-run-after-return.png') });
  const readsWhileRunning = savedReads;

  // The run ends: the card reads the channel's saved processing again.
  running = false;
  await expect(apply).toHaveText('Apply processing', { timeout: 15_000 });
  await expect(apply).toBeEnabled();
  await expect.poll(() => savedReads, { timeout: 15_000 }).toBeGreaterThan(readsWhileRunning);
});

test("processes a channel's first stack with the default View setup, chosen in Settings", async ({
  page, request,
}, testInfo) => {
  test.setTimeout(300_000);
  const saved = await request.post('/api/processing-setups', {
    data: {
      name: 'Usual',
      kind: 'view',
      settings: {
        model: { type: 'auto-mtf', target_median: 0.3, shadows_clip: -2.8 },
        color_strategy: 'linked', deconvolution: null, rc_astro: null,
      },
    },
  });
  expect(saved.ok(), await saved.text()).toBe(true);
  try {
    await page.setViewportSize({ width: 1440, height: 1200 });
    await page.route('**/images/*/preview?*', (route) => route.abort());
    await page.goto(`/#/stacks?db=${encodeURIComponent(dbId)}&project=1`);
    await openSettings(page);
    const settingsModal = page.locator('.tauri-settings .modal-content');
    await selectSettingsSection(settingsModal, 'setups');
    const manager = settingsModal.locator('.processing-setups-manager');
    const usualRow = manager.locator('tbody tr', { hasText: 'Usual' });
    await usualRow.getByRole('button', {
      name: 'Make “Usual” the default for new stacks',
    }).click();
    await expect(usualRow).toContainText('Default for new stacks');
    await manager.screenshot({ path: testInfo.outputPath('default-view-setup.png') });
    await settingsModal.getByRole('button', { name: 'Close settings' }).click();

    const panel = page.locator('.stack-preview-panel');
    await panel.getByRole('button', { name: 'Build channel', exact: true }).click();
    await expect(panel.locator('.stack-preview-results')).toHaveAttribute(
      'data-job-state', 'completed', { timeout: 210_000 }
    );
    // Nobody pressed Apply: the server runs the setup on the new stack.
    await expect(panel.locator('.stack-stretch-controls summary').first())
      .toContainText('Auto MTF applied', { timeout: 60_000 });
    await expect(panel.getByRole('img', { name: /stack preview/i }))
      .toHaveAttribute('src', /\/stack-previews\/stretch\/[a-f0-9]{64}\/preview$/);
    await expect(panel.locator('.stack-preview-carried')).toHaveCount(0);

    // A setup that is no longer the default stays in the list.
    const cleared = await request.delete('/api/processing-setups/Usual/default');
    expect((await cleared.json()).data.default_view).toBeNull();
  } finally {
    // The other tests build first stacks too.
    await request.delete('/api/processing-setups/Usual');
  }
});

test('starts a first color preview from the default Color setup, chosen in Settings', async ({
  page, request,
}, testInfo) => {
  test.setTimeout(180_000);
  seedSyntheticColorStacks(dbId, 2);
  // A Color setup with no background extraction and a brighter stretch.
  const faint = {
    ...BUILT_IN_COLOR_PIPELINE,
    background_extraction: null,
    output_stretches: [{
      model: { type: 'auto-mtf', target_median: 0.3, shadows_clip: -2.8 },
      color_strategy: 'linked',
    }],
  };
  const saved = await request.post('/api/processing-setups', {
    data: { name: 'Faint nebula', kind: 'color', settings: faint },
  });
  expect(saved.ok()).toBe(true);

  await page.setViewportSize({ width: 1440, height: 1000 });
  await page.goto(`/#/stacks?db=${encodeURIComponent(dbId)}&project=2`);
  await openSettings(page);
  const settingsModal = page.locator('.tauri-settings .modal-content');
  await selectSettingsSection(settingsModal, 'setups');
  const manager = settingsModal.locator('.processing-setups-manager');
  const seededRow = manager.locator('tbody tr', { hasText: /^Default/ });
  const faintRow = manager.locator('tbody tr', { hasText: 'Faint nebula' });
  await expect(seededRow).toContainText('Default for new color previews');
  await expect(seededRow.getByRole('button', { name: 'Delete' })).toBeDisabled();
  await expect(seededRow.getByRole('button', { name: /the default for new color previews/ }))
    .toHaveCount(0);
  await expect(faintRow.getByRole('button', { name: 'Delete' })).toBeEnabled();
  await manager.screenshot({ path: testInfo.outputPath('default-color-setup-before.png') });

  await faintRow.getByRole('button', {
    name: 'Make “Faint nebula” the default for new color previews',
  }).click();
  await expect(manager).toContainText('New color previews now start from “Faint nebula”');
  await expect(faintRow).toContainText('Default for new color previews');
  await expect(faintRow.getByRole('button', { name: 'Delete' })).toBeDisabled();
  await expect(seededRow.getByRole('button', { name: 'Delete' })).toBeEnabled();
  await manager.screenshot({ path: testInfo.outputPath('default-color-setup-marked.png') });
  await settingsModal.getByRole('button', { name: 'Close settings' }).click();

  // The first RGB build of this target asks for the marked setup's pipeline.
  const section = page.locator('.stack-color-section');
  await expect(section).toBeVisible();
  const colorRequest = page.waitForRequest((sent) =>
    sent.method() === 'POST' && /\/projects\/2\/stack-previews\/color$/.test(new URL(sent.url()).pathname)
  );
  await section.getByRole('button', { name: 'Build RGB color preview' }).click();
  const processing = (await colorRequest).postDataJSON().processing;
  expect(processing.background_extraction).toBeNull();
  expect(processing.output_stretches[0].model.target_median).toBe(0.3);
  expect(Object.keys(processing.input_stretches).sort()).toEqual(['blue', 'green', 'red']);
  expect(processing.color_calibration).toEqual(BUILT_IN_COLOR_PIPELINE.color_calibration);

  // The card's processing editor shows the same pipeline.
  const rgbCard = section.locator('.stack-color-card[data-color-kind="rgb"]:not([data-color-combination])');
  await expect(rgbCard.locator('.stack-preview-progress')).toHaveAttribute(
    'data-stack-color-state', 'completed', { timeout: 90_000 }
  );
  const rgbProcessing = rgbCard.locator('.stack-color-processing');
  await rgbProcessing.locator(':scope > summary').click();
  await openProcessingSteps(rgbProcessing);
  await expect(rgbProcessing.getByRole('region', { name: 'Background extraction' })
    .getByRole('checkbox', { name: 'Background extraction' })).not.toBeChecked();
  await expect(rgbProcessing.getByRole('spinbutton', { name: 'RGB output stage 1 Target median' }))
    .toHaveValue('0.3');
});

test('composes cached channel stacks into RGB, LRGB, and selectable narrowband previews', async ({
  page,
}) => {
  test.setTimeout(180_000);
  seedSyntheticColorStacks(dbId, 2);
  await page.setViewportSize({ width: 1440, height: 1800 });
  await page.goto(`/#/stacks?db=${encodeURIComponent(dbId)}&project=2`);

  const section = page.locator('.stack-color-section');
  await expect(section).toBeVisible();
  await expect(section).toContainText('Combine channel stacks');
  const rgbButton = section.getByRole('button', { name: 'Build RGB color preview' });
  const rgbCard = section.locator('.stack-color-card[data-color-kind="rgb"]:not([data-color-combination])');
  const lrgbButton = section.getByRole('button', { name: 'Build LRGB color preview' });
  const lrgbCard = section.locator('.stack-color-card[data-color-kind="lrgb"]:not([data-color-combination])');
  const palette = section.getByRole('combobox', { name: 'Beta Field narrowband palette' });
  await expect(palette.locator('option')).toHaveCount(10);
  await expect(palette).toHaveValue('automatic');

  await rgbButton.click();
  await expect(rgbCard.locator('.stack-preview-progress')).toHaveAttribute(
    'data-stack-color-state', 'completed', { timeout: 90_000 }
  );
  await expect(rgbCard.locator('.stack-preview-progress')).toContainText('26/26 steps');
  await expect(rgbCard.getByRole('img', { name: /RGB color stack preview/i })).toBeVisible();
  // The synthetic stacks have neither a solved reference frame nor Gaia
  // colors to calibrate against; the card says so and keeps the preview.
  await expect(rgbCard.locator('.stack-color-calibration')).toContainText('Not color calibrated');
  const rgbFits = rgbCard.getByRole('link', { name: 'Download RGB FITS' });
  const rgbResponse = await page.request.get((await rgbFits.getAttribute('href'))!, FITS_DOWNLOAD);
  expect(rgbResponse.status()).toBe(200);
  const rgbHeader = (await rgbResponse.body()).subarray(0, 2880).toString('ascii');
  expect(rgbHeader).toContain('COLORSPC');
  expect(rgbHeader).toContain('RGB');
  expect(rgbHeader).toContain('DISPLAY');
  expect(rgbHeader).not.toContain('SKYORIEN');
  // The composite still inherits the reference channel's WCS.
  expect(fitsNumericValue(rgbHeader, 'CD1_1')).toBeLessThan(0);
  expect(fitsNumericValue(rgbHeader, 'CD2_2')).toBeLessThan(0);

  const rgbImage = rgbCard.getByRole('img', { name: /RGB color stack preview/i });
  const defaultRgbSrc = await rgbImage.getAttribute('src');
  const rgbProcessing = rgbCard.locator('.stack-color-processing');
  await rgbProcessing.locator(':scope > summary').click();
  await openProcessingSteps(rgbProcessing);
  const backgroundControls = rgbProcessing.getByRole('region', { name: 'Background extraction' });
  await expect(backgroundControls.getByRole('checkbox', { name: 'Background extraction' }))
    .toBeChecked();
  await expect(backgroundControls.getByLabel('Background fit diagnostics')).toContainText('samples');
  await expect(rgbProcessing.getByRole('switch', { name: 'Color calibration' })).toBeChecked();
  await expect(backgroundControls.getByRole('combobox', { name: 'Background surface model' }))
    .toHaveValue('automatic');
  await expect(backgroundControls.getByRole('checkbox', {
    name: 'Allow radial-basis background model',
  })).not.toBeChecked();
  await backgroundControls.getByRole('spinbutton', { name: 'Background Maximum degree' })
    .fill('1');
  await backgroundControls.getByRole('spinbutton', { name: 'Background Strength' }).fill('0.8');
  await expect(rgbProcessing.getByRole('region', { name: 'R input stretch stack' }))
    .toContainText('1 stage');
  await expect(rgbProcessing.getByRole('region', { name: 'G input stretch stack' }))
    .toContainText('1 stage');
  await expect(rgbProcessing.getByRole('region', { name: 'B input stretch stack' }))
    .toContainText('1 stage');
  // A new build follows the channel cards; set G's deconvolution here.
  await rgbProcessing.getByRole('radio', { name: 'Set in this build' }).click();
  const greenLane = rgbProcessing.getByRole('region', { name: 'G input linear processing' });
  const greenDeconvolution = greenLane.getByRole('region', { name: 'G input deconvolution' });
  await expect(greenDeconvolution.getByRole('checkbox', { name: 'Deconvolution' }))
    .not.toBeChecked();
  await greenDeconvolution.getByRole('checkbox', { name: 'Deconvolution' }).check();
  await greenDeconvolution.getByRole('spinbutton', { name: 'Deconvolution Iterations' }).fill('2');
  const outputLane = rgbProcessing.getByRole('region', { name: 'RGB output stretch stack' });
  await outputLane.getByRole('button', { name: 'Add stage' }).click();
  await outputLane.getByRole('combobox', { name: 'RGB output stage 1 stretch color strategy' })
    .selectOption('luminance-preserving');
  await outputLane.getByRole('spinbutton', { name: 'RGB output stage 1 Target median' })
    .fill('0.25');
  await rgbProcessing.getByRole('button', { name: 'Apply processing stack' }).click();
  await expect(rgbCard.locator('.stack-preview-progress')).toHaveAttribute(
    'data-stack-color-state', 'completed', { timeout: 90_000 }
  );
  await expect.poll(() => rgbImage.getAttribute('src')).not.toBe(defaultRgbSrc);
  await expect(rgbCard.locator('.stack-preview-progress')).toContainText('28/28 steps');
  const phaseDetails = rgbCard.locator('.stack-color-phase-details');
  await phaseDetails.locator('summary').click();
  await expect(phaseDetails.locator('li')).toHaveCount(21);
  // Only a comet picture joins comet and star stacks.
  await expect(phaseDetails.locator('li[data-phase="joining_comet"]'))
    .toHaveAttribute('data-phase-state', 'skipped');
  await expect(phaseDetails.locator('li[data-phase="calibrating_color"]'))
    .toHaveAttribute('data-phase-state', 'skipped');
  await expect(phaseDetails.locator('li[data-phase="rc_astro_inputs"]'))
    .toHaveAttribute('data-phase-state', 'skipped');
  await expect(phaseDetails.locator('li[data-phase="background_preparation"]'))
    .toHaveAttribute('data-phase-state', 'completed');
  await expect(phaseDetails.locator('li[data-phase="background_preparation"]'))
    .toContainText('Correcting B background');
  await expect(phaseDetails.locator('li[data-phase="stretching_output"]'))
    .toHaveAttribute('data-phase-state', 'completed');
  await expect(phaseDetails.locator('li[data-phase="stretching_output"]'))
    .toContainText('Applied output stretch 1/1');
  await expect(phaseDetails.locator('li[data-phase="deconvolving_inputs"]'))
    .toHaveAttribute('data-phase-state', 'completed');
  await expect(phaseDetails.locator('li[data-phase="deconvolving_inputs"]'))
    .toContainText('Deconvolving G');

  const colorInputRoot = path.join(
    process.env.PSF_GUARD_E2E_TMP!, 'cache', dbId, 'stack-previews', 'color-inputs'
  );
  const colorInputsBeforeStretchEdit = fs.readdirSync(colorInputRoot).sort();
  const currentProcessing = rgbCard.locator('.stack-color-processing');
  await currentProcessing.locator(':scope > summary').click();
  await openProcessingSteps(currentProcessing);
  const currentOutputLane = currentProcessing.getByRole('region', {
    name: 'RGB output stretch stack',
  });
  await currentOutputLane.getByRole('spinbutton', { name: 'RGB output stage 1 Target median' })
    .fill('0.3');
  await currentProcessing.getByRole('button', { name: 'Apply processing stack' }).click();
  await expect(rgbCard.locator('.stack-preview-progress')).toHaveAttribute(
    'data-stack-color-state', 'completed', { timeout: 90_000 }
  );
  for (const phase of [
    'loading_sources',
    'registering_sources',
    'deconvolving_inputs',
    'background_preparation',
    'aligning_sources',
    'normalizing_inputs',
  ]) {
    await expect(phaseDetails.locator(`li[data-phase="${phase}"]`))
      .toHaveAttribute('data-phase-state', 'reused');
  }
  expect(fs.readdirSync(colorInputRoot).sort()).toEqual(colorInputsBeforeStretchEdit);

  await lrgbButton.click();
  await expect(lrgbCard.locator('.stack-preview-progress')).toHaveAttribute(
    'data-stack-color-state', 'completed', { timeout: 90_000 }
  );
  await expect(lrgbCard.locator('.stack-preview-progress')).toContainText('33/33 steps');
  const lrgbImage = lrgbCard.getByRole('img', { name: /LRGB color stack preview/i });
  await expect(lrgbImage).toBeVisible();
  const lrgbFits = lrgbCard.getByRole('link', { name: 'Download LRGB RGB FITS' });
  const lrgbResponse = await page.request.get((await lrgbFits.getAttribute('href'))!, FITS_DOWNLOAD);
  expect(lrgbResponse.status()).toBe(200);
  const lrgbHeader = (await lrgbResponse.body()).subarray(0, 2880).toString('ascii');
  expect(lrgbHeader).toContain('COLORSPC');
  expect(lrgbHeader).toContain('LRGB');
  expect(lrgbHeader).toContain('DISPLAY');

  await lrgbCard.getByRole('button', { name: 'Inspect LRGB full size' }).click();
  const inspector = page.getByRole('dialog', { name: /Beta Field/i });
  await expect(inspector).toBeVisible();
  const inspectorImage = inspector.getByTestId('stack-inspector-image');
  await page.waitForFunction(
    (element) => element instanceof HTMLImageElement && element.naturalWidth === 512,
    await inspectorImage.elementHandle(),
    { timeout: 30_000 }
  );
  await expect(inspector).toContainText('512 × 384');
  await page.keyboard.press('Escape');

  await palette.selectOption('foraxx-hoo');
  const foraxxButton = section.getByRole('button', { name: 'Build Foraxx HOO color preview' });
  const narrowbandCard = section.locator('.stack-color-card[data-color-kind="narrowband"]:not([data-color-combination])');
  await expect(narrowbandCard.locator('.stack-preview-progress')).toContainText('0/2 steps');
  await foraxxButton.click();
  await expect(narrowbandCard.locator('.stack-preview-progress')).toHaveAttribute(
    'data-stack-color-state', 'completed', { timeout: 90_000 }
  );
  await expect(narrowbandCard.locator('.stack-preview-progress')).toContainText('20/20 steps');
  await expect(narrowbandCard.locator('.stack-color-calibration')).toHaveCount(0);
  await expect(
    narrowbandCard.getByRole('img', { name: /Foraxx HOO color stack preview/i })
  ).toBeVisible();
  const foraxxFits = narrowbandCard.getByRole('link', {
    name: 'Download Foraxx HOO RGB FITS',
  });
  const foraxxResponse = await page.request.get((await foraxxFits.getAttribute('href'))!, FITS_DOWNLOAD);
  expect(foraxxResponse.status()).toBe(200);
  const foraxxHeader = (await foraxxResponse.body()).subarray(0, 2880).toString('ascii');
  expect(foraxxHeader).toContain('FORAXX-HOO');
  expect(foraxxHeader).toContain('DISPLAY');

  // The narrowband header's worst case: a built card carries a status badge
  // and three buttons, and SHO is the widest palette label. The colour grid is
  // two fixed columns, so a laptop-width window is what users actually get.
  await palette.selectOption('sho');
  await section.getByRole('button', { name: 'Build SHO color preview' }).click();
  await expect(narrowbandCard.locator('.stack-preview-progress')).toHaveAttribute(
    'data-stack-color-state', 'completed', { timeout: 90_000 }
  );
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.waitForTimeout(300);
  const header = await narrowbandCard.evaluate((card) => {
    const row = card.querySelector('header')!;
    const left = row.querySelector(':scope > div:first-child')!.getBoundingClientRect();
    const actions = row.querySelector('.stack-preview-card-actions')!.getBoundingClientRect();
    const title = card.querySelector('h3')!.getBoundingClientRect();
    return {
      overlap: Math.round(left.right - actions.left),
      sameRow: Math.abs(left.top - actions.top) < 4,
      overflow: row.scrollWidth - row.clientWidth,
      titleWidth: Math.round(title.width),
      actionItems: row.querySelectorAll('.stack-preview-card-actions > *').length,
    };
  });
  expect(header.actionItems, 'expected a built card with its full actions').toBeGreaterThan(3);
  // Either the two groups share a row without touching, or the actions wrapped
  // onto their own. Neither may push the row wider than the card.
  if (header.sameRow) {
    expect(header.overlap, 'header groups overlap').toBeLessThanOrEqual(1);
  }
  expect(header.overflow, 'narrowband header overflows its card').toBeLessThanOrEqual(1);
  // The card has to say which target it belongs to. A longer target name than
  // this fixture's squeezes the title to nothing when the row cannot wrap.
  expect(header.titleWidth, 'target name squeezed out of the header').toBeGreaterThan(0);

  // Named processing setups: save the RGB pipeline, see it offered on the
  // narrowband card (setups are global, scoped only by kind), survive a
  // reload, round-trip through export/import, and delete cleanly.
  if (!(await currentProcessing.getAttribute('open'))) {
    await currentProcessing.locator(':scope > summary').click();
  await openProcessingSteps(currentProcessing);
  }
  const rgbSetupsBar = currentProcessing.locator('.processing-setups-bar');
  await rgbSetupsBar.getByRole('button', { name: 'Save as…' }).click();
  await rgbSetupsBar.getByRole('textbox', { name: 'New setup name' }).fill('E2E color pipeline');
  await rgbSetupsBar.getByRole('button', { name: 'Save current settings' }).click();
  await expect(rgbSetupsBar).toContainText('Saved “E2E color pipeline”');

  const setupsResponse = await page.request.get('/api/processing-setups');
  expect(setupsResponse.status()).toBe(200);
  const setupsDocument = (await setupsResponse.json()).data;
  const savedSetup = setupsDocument.setups.find(
    (setup: { name: string }) => setup.name === 'E2E color pipeline'
  );
  expect(savedSetup.kind).toBe('color');
  // The saved pipeline carries the edited output stretch, canonicalized.
  expect(JSON.stringify(savedSetup.settings)).toContain('"target_median":0.3');

  // The same setup is offered on the narrowband card and applies to its
  // different channel set.
  const narrowbandProcessing = narrowbandCard.locator('.stack-color-processing');
  if (!(await narrowbandProcessing.getAttribute('open'))) {
    await narrowbandProcessing.locator(':scope > summary').click();
  await openProcessingSteps(narrowbandProcessing);
  }
  const narrowbandBar = narrowbandProcessing.locator('.processing-setups-bar');
  const narrowbandSelect = narrowbandBar.getByRole('combobox', {
    name: 'Saved color processing setups',
  });
  await narrowbandSelect.selectOption({ label: 'E2E color pipeline' });
  await narrowbandBar.getByRole('button', { name: 'Apply setup' }).click();
  await expect(narrowbandBar).toContainText('Applied “E2E color pipeline”');
  await expect(
    narrowbandProcessing.getByRole('spinbutton', { name: 'RGB output stage 1 Target median' })
  ).toHaveValue('0.3');

  // The registry survives a reload: the file sits beside the e2e registry.
  await page.reload();
  await expect(section).toBeVisible({ timeout: 15_000 });
  const reloadedProcessing = rgbCard.locator('.stack-color-processing');
  await reloadedProcessing.locator(':scope > summary').click();
  await openProcessingSteps(reloadedProcessing);
  const reloadedBar = reloadedProcessing.locator('.processing-setups-bar');
  const reloadedSelect = reloadedBar.getByRole('combobox', {
    name: 'Saved color processing setups',
  });
  await expect(reloadedSelect.locator('option', { hasText: 'E2E color pipeline' }))
    .toHaveCount(1);

  // Management moved to Settings → Presets → Processing setups: export the collection, re-import
  // a renamed copy, and delete it from the table.
  await openSettings(page);
  const settingsModal = page.locator('.tauri-settings .modal-content');
  await selectSettingsSection(settingsModal, 'setups');
  const manager = settingsModal.locator('.processing-setups-manager');
  // The seeded Default and the saved pipeline.
  await expect(manager.locator('tbody tr')).toHaveCount(2);
  await expect(manager).toContainText('E2E color pipeline');
  await expect(manager).toContainText('Color pipeline');

  const downloadPromise = page.waitForEvent('download');
  await manager.getByRole('button', { name: 'Export all' }).click();
  const download = await downloadPromise;
  const exportPath = path.join(process.env.PSF_GUARD_E2E_TMP!, 'setups-export.json');
  await download.saveAs(exportPath);
  const exported = JSON.parse(fs.readFileSync(exportPath, 'utf8'));
  expect(exported.setups.map((setup: { name: string }) => setup.name))
    .toContain('E2E color pipeline');

  // A row exports on its own, in the same document shape.
  const singlePromise = page.waitForEvent('download');
  await manager
    .locator('tbody tr', { hasText: 'E2E color pipeline' })
    .getByRole('button', { name: 'Export' })
    .click();
  const single = await singlePromise;
  expect(single.suggestedFilename()).toBe('psf-guard-setup-e2e-color-pipeline.json');
  const singlePath = path.join(process.env.PSF_GUARD_E2E_TMP!, 'setup-single.json');
  await single.saveAs(singlePath);
  const singleDocument = JSON.parse(fs.readFileSync(singlePath, 'utf8'));
  expect(singleDocument.setups).toHaveLength(1);
  expect(singleDocument.setups[0].name).toBe('E2E color pipeline');

  const renamed = {
    ...exported,
    setups: exported.setups
      .filter((setup: { name: string }) => setup.name === 'E2E color pipeline')
      .map((setup: { name: string }) => ({ ...setup, name: 'Imported pipeline' })),
  };
  const importPath = path.join(process.env.PSF_GUARD_E2E_TMP!, 'setups-import.json');
  fs.writeFileSync(importPath, JSON.stringify(renamed));
  await manager.locator('input[type="file"]').setInputFiles(importPath);
  await expect(manager).toContainText('Imported 1 new, replaced 0');
  await expect(manager.locator('tbody tr')).toHaveCount(3);

  const importedRow = manager.locator('tbody tr', { hasText: 'Imported pipeline' });
  await importedRow.getByRole('button', { name: 'Delete' }).click();
  await expect(manager).toContainText('Deleted “Imported pipeline”');
  await expect(manager.locator('tbody tr')).toHaveCount(2);
  await settingsModal.getByRole('button', { name: 'Close settings' }).click();

  // The whole stack panel collapses like the detail sections do, and the
  // preference survives a reload.
  const stackPanel = page.locator('.stack-preview-panel');
  const collapseToggle = stackPanel.locator('.stack-preview-collapse');
  await collapseToggle.click();
  await expect(stackPanel).toHaveAttribute('data-collapsed', 'true');
  await expect(stackPanel.locator('.stack-color-card')).toHaveCount(0);
  await expect(stackPanel).toContainText('remembered channel');
  await page.reload();
  await expect(stackPanel).toBeVisible({ timeout: 15_000 });
  await expect(stackPanel).toHaveAttribute('data-collapsed', 'true');
  await collapseToggle.click();
  await expect(stackPanel).not.toHaveAttribute('data-collapsed', 'true');
  await expect(stackPanel.locator('.stack-color-card').first()).toBeVisible();

  // Size sets how wide the stack and color cards are; a size wider than the
  // page fills it and goes no further.
  const cardWidth = async (size: number) => {
    await page.goto(`/#/stacks?db=${encodeURIComponent(dbId)}&project=2&cardsize=${size}`);
    await expect(stackPanel).toBeVisible({ timeout: 15_000 });
    const card = stackPanel.locator('.stack-color-card').first();
    await expect(card).toBeVisible();
    const grid = stackPanel.locator('.stack-color-grid').first();
    return {
      card: (await card.boundingBox())!.width,
      grid: await grid.evaluate((element) => element.clientWidth),
    };
  };
  const narrow = await cardWidth(400);
  expect(Math.abs(narrow.card - 400)).toBeLessThan(2);
  const wide = await cardWidth(1600);
  expect(wide.card).toBeLessThanOrEqual(wide.grid + 1);
  expect(wide.card).toBeGreaterThan(narrow.card);

  if (process.env.PSF_GUARD_CAPTURE_DOCS === '1') {
    const docs = path.resolve(process.cwd(), '..', 'docs');
    fs.mkdirSync(docs, { recursive: true });
    await section.screenshot({ path: path.join(docs, 'stack-color-previews.png') });
    const currentRgbProcessing = rgbCard.locator('.stack-color-processing');
    if (!(await currentRgbProcessing.getAttribute('open'))) {
      await currentRgbProcessing.locator(':scope > summary').click();
  await openProcessingSteps(currentRgbProcessing);
    }
    await rgbCard.screenshot({ path: path.join(docs, 'stack-color-processing.png') });
  }
});

test('a phone folds the build options behind Options and gives the color cards the width', async ({ page }) => {
  seedSyntheticColorStacks(dbId, 2);
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto(`/#/stacks?db=${encodeURIComponent(dbId)}&project=2`);
  const panel = page.locator('.stack-preview-panel');
  const options = panel.getByRole('button', { name: /^Options/ });
  await expect(options).toHaveAttribute('aria-expanded', 'false');
  const calibration = panel.locator('.stack-preview-calibration-mode select');
  await expect(calibration).toBeHidden();
  await expect(panel.getByRole('checkbox', { name: 'Accepted only' })).toBeHidden();
  await options.click();
  await expect(calibration).toBeVisible();
  // Open, the options stay inside the panel.
  const optionsBox = await panel.locator('.stack-preview-options').boundingBox();
  const panelBox = await panel.boundingBox();
  expect(optionsBox!.x + optionsBox!.width).toBeLessThanOrEqual(panelBox!.x + panelBox!.width);
  await calibration.selectOption('off');
  // A choice off its default is named on the button, folded or not.
  await expect(options).toContainText('No calibration');
  await expect(options).toHaveClass(/is-set/);
  await options.click();
  await expect(calibration).toBeHidden();
  // The card size slider has nothing to do on a phone's one column.
  await expect(page.getByLabel('Card size')).toBeHidden();
  const card = await page.locator('.stack-color-card').first().boundingBox();
  expect(card!.width).toBeGreaterThan(340);
});

test('offers the Gaia DR4 sky cell of a stack measured on too few stars, with the size before the download', async ({ page }, testInfo) => {
  seedSyntheticOscStack(dbId, 2);
  // The build recorded the sky cell the picture lies in. Seiza's inventory
  // and the download are not the test's to reach, so the server's replies
  // about them are given here.
  await page.route(/\/projects\/2\/stack-previews\/latest/, async (route) => {
    const response = await route.fetch();
    const body = await response.json();
    for (const entry of body.data.groups) {
      if (entry.group.color_calibration) entry.group.color_calibration.gaia_dr4_cells = [211];
    }
    await route.fulfill({ response, json: body });
  });
  const ok = (data: unknown) => ({ json: { success: true, data, error: null, status: 'ready' } });
  const asked: unknown[] = [];
  await page.route('**/api/astrometry/catalogs/gaia-dr4/offer', (route) => {
    asked.push(route.request().postDataJSON());
    return route.fulfill(ok({
      state: 'download', cell: 211, bytes: 213 * 1024 * 1024,
      files: ['gaia-dr4-g20-science-pixel-00000211.bin', 'gaia-dr4-xp-pixel-00000211.bin'],
    }));
  });
  const progress = (changes: object) => ({
    running: true, phase: 'downloading', message: 'Downloading gaia-dr4-g20-science-pixel-00000211.bin…',
    preset: 'gaia_dr4', files_completed: 0, files_total: 2, ...changes,
  });
  let reads = 0;
  await page.route('**/api/astrometry/catalogs/install', (route) => {
    if (route.request().method() === 'POST') {
      asked.push(route.request().postDataJSON());
      return route.fulfill(ok({ started: true, progress: progress({}) }));
    }
    reads += 1;
    return route.fulfill(ok({
      started: false,
      progress: reads < 3
        ? progress({ bytes_completed: 50 * 1024 * 1024, bytes_total: 200 * 1024 * 1024 })
        : progress({ running: false, phase: 'complete', message: 'Catalogs are ready.' }),
    }));
  });

  await page.setViewportSize({ width: 1440, height: 1200 });
  await page.goto(`/#/stacks?db=${encodeURIComponent(dbId)}&project=2`);
  const card = page.locator('.stack-preview-card').filter({ hasText: 'Beta Field' }).first();
  const line = card.locator('.stack-color-calibration');
  await expect(line).toContainText('Not color calibrated: too few Gaia stars');
  // Nothing is asked about Gaia DR4 until a person clicks.
  expect(asked).toEqual([]);
  await line.getByRole('button', { name: 'Check Gaia DR4' }).click();
  const download = line.getByRole('button', { name: 'Download Gaia DR4 (213 MiB)' });
  await expect(download).toBeVisible();
  expect(asked).toEqual([{ cells: [211] }]);
  await line.scrollIntoViewIfNeeded();
  await card.screenshot({ path: testInfo.outputPath('gaia-dr4-offer.png') });

  await download.click();
  await expect(line).toContainText('50 MiB of 200 MiB');
  expect(asked[1]).toEqual({ preset: 'gaia_dr4', gaia_dr4_cells: [211] });
  await expect(line).toContainText(
    'Gaia DR4 is installed for this part of the sky. Build the preview again to calibrate against it.',
  );
  // The line stays inside the card.
  const lineBox = await line.boundingBox();
  const cardBox = await card.boundingBox();
  expect(lineBox!.x + lineBox!.width).toBeLessThanOrEqual(cardBox!.x + cardBox!.width + 1);
});

test('color calibrates a one-shot-color stack by default, says why it could not, and flags a stale calibration', async ({ page }) => {
  seedSyntheticOscStack(dbId, 2);
  await page.setViewportSize({ width: 1440, height: 1200 });
  await page.goto(`/#/stacks?db=${encodeURIComponent(dbId)}&project=2`);
  const card = page.locator('.stack-preview-card').filter({ hasText: 'Beta Field' }).first();
  // The build's calibration rested on a Gaia catalog that is gone. The
  // seeded stack records no input images, which the card reports first, so
  // read the server's verdict on the preview itself.
  const latest = await page.request.get(`/api/db/${encodeURIComponent(dbId)}/projects/2/stack-previews/latest`);
  const seeded = (await latest.json()).data.groups.find(
    (entry: { job_id: string }) => entry.job_id === 'c'.repeat(64)
  );
  expect(seeded.group.color_calibration_outdated).toBe(
    'Out of date — Gaia colors were removed; click Build current set to render the preview again'
  );
  const controls = card.locator('.stack-stretch-controls');
  await controls.locator('summary').click();
  const toggle = controls.getByRole('switch', { name: 'Color calibration' });
  await expect(toggle).toBeChecked();
  await controls.getByRole('button', { name: 'Apply processing' }).click();
  // The fixture's reference frame has no fresh solve and the test server no
  // Gaia catalog: the card says calibration did not run, and the view is
  // still processed.
  await expect(card.locator('.stack-color-calibration')).toContainText('Not color calibrated', {
    timeout: 60_000,
  });
  await expect(controls.locator('summary')).toContainText('applied');
  // Processing made now rests on what is installed now.
  const processing = await page.request.get(
    `/api/db/${encodeURIComponent(dbId)}/stack-previews/${'c'.repeat(64)}/0/stretch`
  );
  const applied = (await processing.json()).data;
  expect(applied.color_calibration?.status).toBe('skipped');
  expect(applied.color_calibration_outdated ?? null).toBeNull();
});


test('keeps narrowband and RGB star processing consistent on desktop and phone', async ({ page }, testInfo) => {
  seedSyntheticColorStacks(dbId, 2);
  await page.setViewportSize({ width: 1440, height: 1000 });
  await page.route('**/api/tools/rc-astro', (route) => route.fulfill({ json: {
    success: true, error: null, data: { available: true, tools: [{
      schema_version: 6, cli_version: '2.6.6', key: 'bxt', name: 'RC-Astro BlurXTerminator',
      ml_version: 5, licensed: true, license_message: null, parameters: [
        { name: 'ss', flag: '--ss', label: 'Sharpen Stars', description: 'Stellar sharpening',
          kind: { type: 'float', default: 0.5, min: 0, max: 1 } },
        { name: 'ash', flag: '--ash', label: 'Adjust Star Halos', description: 'Stellar halo adjustment',
          kind: { type: 'float', default: 0, min: -1, max: 1 } },
      ],
    }, {
      schema_version: 6, cli_version: '2.6.10', key: 'sxt', name: 'RC-Astro StarXTerminator',
      ml_version: 11, licensed: true, license_message: null, parameters: [
        { name: 'overlap', flag: '--overlap', label: 'Tile Overlap', description: 'Tile overlap', kind: { type: 'float', default: 0.2, min: 0, max: 0.5 } },
        { name: 'stars', flag: '--stars', label: 'Generate Star Image', description: '', kind: { type: 'bool', default: false } },
        { name: 'unscreen', flag: '--unscreen', label: 'Unscreen Stars', description: '', kind: { type: 'bool', default: false } },
      ],
    }] },
  } }));
  await page.goto(`/#/stacks?db=${encodeURIComponent(dbId)}&project=2`);
  const card = page.locator('article.stack-color-card[data-color-kind="narrowband"]:not([data-color-combination])');
  await expect(card.locator('.stack-color-star-policy > span')).toHaveText('✨ Stars');
  await expect(card.locator('.stack-color-star-policy > span')).toBeVisible();
  const processing = card.locator('.stack-color-processing');
  await processing.locator(':scope > summary').click();
  const setups = processing.locator('.processing-setups-bar');
  await setups.getByRole('combobox').selectOption('builtin:Automatic narrowband');
  await setups.getByRole('button', { name: 'Apply setup', exact: true }).click();
  await expect(processing.locator('.stack-processing-step[open]')).toHaveCount(0);
  const captureStyle = '.app-header, .view-toolbar, .toolbar-dock, header:not(.stack-color-card header), nav:not(.stack-color-card nav) { visibility: hidden; }';
  for (const [size, width] of [['desktop', 1440], ['phone', 390]] as const) {
    await page.setViewportSize({ width, height: 1000 });
    expect(await processing.evaluate((element) => element.scrollWidth <= element.clientWidth + 1)).toBe(true);
    const heading = card.locator(':scope > header');
    await expect(heading.locator('.stack-color-star-policy > span')).toBeVisible();
    expect(await heading.evaluate((element) => element.scrollWidth <= element.clientWidth + 1)).toBe(true);
    await heading.screenshot({ path: testInfo.outputPath(`card-header-${size}.png`), style: captureStyle });
    await processing.screenshot({ path: testInfo.outputPath(`flow-${size}.png`), style: captureStyle });
  }
  const linear = processing.getByRole('group', { name: 'Process linear color', exact: true });
  const balance = processing.getByRole('group', { name: 'Stretch and narrowband balance', exact: true });
  const combine = processing.getByRole('group', { name: 'Combine and restore stars', exact: true });
  for (const step of [linear, balance, combine]) await step.locator(':scope > summary').click();
  const stars = linear.getByRole('region', { name: 'RGB stars processing tools' });
  await stars.getByRole('checkbox', { name: 'RC-Astro BlurXTerminator' }).check();
  await stars.getByRole('spinbutton', { name: 'Sharpen Stars' }).fill('0.6');
  await stars.getByRole('spinbutton', { name: 'Adjust Star Halos' }).fill('-0.1');
  const tone = combine.getByRole('spinbutton', { name: 'RGB star stretch amount' });
  await expect(tone).toHaveValue('5');
  await tone.fill('3');
  const starCalibration = linear.getByRole('switch', { name: 'Color calibration' });
  await starCalibration.click();
  await expect(starCalibration).not.toBeChecked();
  const rgbSeparation = linear.getByRole('region', { name: 'RGB separation processing tools' });
  const nebulaSeparation = linear.getByRole('region', { name: 'Narrowband nebula separation processing tools' });
  const overlap = rgbSeparation.getByRole('spinbutton', { name: 'Tile Overlap' });
  await overlap.fill('0.3');
  await expect(nebulaSeparation.getByRole('spinbutton', { name: 'Tile Overlap' })).toHaveValue('0.2');
  await expect(rgbSeparation.getByRole('checkbox', { name: 'RC-Astro StarXTerminator' })).toBeDisabled();
  const reduction = combine.getByRole('spinbutton', { name: 'RGB star reduction' });
  await reduction.fill('0.4');
  await setups.getByRole('button', { name: 'Save as…' }).click();
  await setups.getByRole('textbox', { name: 'New setup name' }).fill('RGB stars flow');
  await setups.getByRole('button', { name: 'Save current settings', exact: true }).click();
  await expect(setups).toContainText('Saved “RGB stars flow”');
  await starCalibration.click();
  await overlap.fill('0.4');
  await reduction.fill('0.1');
  await tone.fill('6');
  await setups.getByRole('combobox').selectOption('saved:RGB stars flow');
  await setups.getByRole('button', { name: 'Apply setup', exact: true }).click();
  await expect(setups).toContainText('click Apply processing stack to render it');
  await expect(starCalibration).not.toBeChecked();
  await expect(overlap).toHaveValue('0.3');
  await expect(reduction).toHaveValue('0.4');
  await expect(tone).toHaveValue('3');
  await expect(stars.getByRole('spinbutton', { name: 'Sharpen Stars' })).toHaveValue('0.6');
  await expect(stars.getByRole('spinbutton', { name: 'Adjust Star Halos' })).toHaveValue('-0.1');
  const hint = linear.locator('.stack-color-channel-tools > .processing-setups-hint').first();
  expect(await hint.evaluate((element) => getComputedStyle(element).display)).toBe('block');
  const font = (element: Element) => getComputedStyle(element).fontFamily;
  expect(await setups.getByRole('combobox').evaluate(font)).toBe(await stars.getByRole('spinbutton', { name: 'Sharpen Stars' }).evaluate(font));
  const fontSize = (element: Element) => getComputedStyle(element).fontSize;
  expect(await balance.locator(':scope > summary strong').evaluate(fontSize)).toBe(await stars.locator(':scope > header strong').evaluate(fontSize));
  expect(await balance.getByRole('checkbox', { name: 'Narrowband balance', exact: true }).locator('..').evaluate(fontSize)).toBe(await stars.getByRole('checkbox', { name: 'RC-Astro BlurXTerminator' }).locator('..').evaluate(fontSize));
  await balance.locator(':scope > summary').focus();
  await page.keyboard.press('Enter');
  await expect(balance.locator(':scope > summary')).toHaveAttribute('aria-expanded', 'false');
  await page.keyboard.press('Enter');
  await expect(balance.locator(':scope > summary')).toHaveAttribute('aria-expanded', 'true');
  for (const [size, width] of [['desktop', 1440], ['phone', 390]] as const) {
    await page.setViewportSize({ width, height: 1000 });
    for (const [name, step] of [['linear', linear], ['balance', balance], ['stars', combine]] as const) {
      expect(await step.evaluate((element) => element.scrollWidth <= element.clientWidth + 1)).toBe(true);
      await step.screenshot({ path: testInfo.outputPath(`${name}-${size}.png`), style: captureStyle });
    }
  }
  const custom = page.locator('details.stack-color-custom[data-color-kind="rgb"]').filter({ has: page.locator('article[data-color-combination="emission"]') });
  await custom.locator(':scope > summary').click();
  const combined = custom.locator('.stack-color-processing');
  await combined.locator(':scope > summary').click();
  await expect(combined.locator('.processing-setups-bar option', { hasText: 'Automatic narrowband' })).toHaveCount(0);
  await combined.getByText('Subtract continuum', { exact: true }).click();
  await combined.getByText('Advanced fit and saturation limits', { exact: true }).click();
  await combined.getByText('Calibrated line-flux export', { exact: true }).click();
  for (const [size, width] of [['desktop', 1440], ['phone', 390]] as const) {
    await page.setViewportSize({ width, height: 1000 });
    const controls = combined.getByRole('region', { name: 'Continuum subtraction' });
    expect(await controls.evaluate((element) => element.scrollWidth <= element.clientWidth + 1)).toBe(true);
    await controls.screenshot({ path: testInfo.outputPath(`continuum-${size}.png`), style: captureStyle });
  }
});
