import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { mkdir, mkdtemp, readFile, readdir, rm, writeFile } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';
import {
  DEFAULT_SUMMARY,
  buildReleaseFeeds,
  readReleaseSummary,
  summaryFromNotes,
} from './release-feeds.mjs';
import { writeUpdaterConfig } from './write-updater-config.mjs';

const execFileAsync = promisify(execFile);

test('labels macOS artifacts as Apple Silicon', async () => {
  const releaseWorkflow = await readFile(
    new URL('../.github/workflows/release.yml', import.meta.url),
    'utf8',
  );
  const ciWorkflow = await readFile(
    new URL('../.github/workflows/ci.yml', import.meta.url),
    'utf8',
  );

  assert.match(releaseWorkflow, /asset_name: psf-guard-macos-arm64/);
  assert.doesNotMatch(releaseWorkflow, /asset_name: psf-guard-macos-x64/);
  assert.match(
    releaseWorkflow,
    /release-assets\/PSF\.Guard_\$\{APP_VERSION\}_aarch64\.dmg/,
  );
  assert.doesNotMatch(
    releaseWorkflow,
    /release-assets\/PSF\.Guard_\$\{APP_VERSION\}_x64\.dmg/,
  );
  assert.match(releaseWorkflow, /xcrun stapler validate "\$app"/);
  assert.match(releaseWorkflow, /xcrun notarytool submit "\$dmg"/);
  assert.match(releaseWorkflow, /xcrun stapler staple "\$dmg"/);
  assert.match(releaseWorkflow, /xcrun stapler validate "\$dmg"/);
  assert.match(releaseWorkflow, /spctl --assess .* "\$dmg"/);
  // CI publishes one macOS artifact, from the Tauri job. It carries the
  // bundle and target/release/psf-guard, so dropping the test job's separate
  // macOS upload cost no binary. What matters here is the label: these
  // runners are Apple Silicon, and calling the result x64 is the bug this
  // test exists to catch.
  assert.match(ciWorkflow, /name: psf-guard-tauri-macos-arm64/);
  assert.doesNotMatch(ciWorkflow, /name: psf-guard-.*macos-x64/);
});

test('normal and signed builds use website-first updater endpoints', async () => {
  const mainConfig = JSON.parse(await readFile(
    new URL('../tauri.conf.json', import.meta.url),
    'utf8',
  ));
  assert.deepEqual(mainConfig.plugins.updater.endpoints, [
    'https://updates.psf-guard.com/updater.json',
    'https://github.com/theatrus/psf-guard/releases/latest/download/updater.json',
  ]);
  assert.ok(mainConfig.plugins.updater.pubkey);

  const directory = await mkdtemp(path.join(os.tmpdir(), 'psf-guard-updater-'));
  const outputPath = path.join(directory, 'updater-config.json');
  await writeUpdaterConfig(outputPath);
  const buildConfig = JSON.parse(await readFile(outputPath, 'utf8'));
  assert.equal(buildConfig.bundle.createUpdaterArtifacts, true);
  assert.deepEqual(buildConfig.plugins.updater, mainConfig.plugins.updater);
});

test('updater config command writes its output', async (t) => {
  const directory = await mkdtemp(path.join(os.tmpdir(), 'psf-guard-updater-cli-'));
  t.after(() => rm(directory, { recursive: true, force: true }));
  const outputPath = path.join(directory, 'updater-config.json');
  const scriptPath = fileURLToPath(new URL('./write-updater-config.mjs', import.meta.url));

  await execFileAsync(process.execPath, [scriptPath, outputPath]);

  const config = JSON.parse(await readFile(outputPath, 'utf8'));
  assert.equal(config.bundle.createUpdaterArtifacts, true);
});

test('signed Windows updater builds carry Studio into both installers', async (t) => {
  const directory = await mkdtemp(path.join(os.tmpdir(), 'psf-guard-windows-updater-'));
  t.after(() => rm(directory, { recursive: true, force: true }));
  const outputPath = path.join(directory, 'updater-config.json');
  const windowsOverlay = fileURLToPath(new URL('../tauri.bundle-windows.json', import.meta.url));

  await writeUpdaterConfig(outputPath, windowsOverlay);

  const config = JSON.parse(await readFile(outputPath, 'utf8'));
  const stagedStudio = 'studio/target/windows-bundle/psf-studio.exe';
  assert.equal(config.bundle.createUpdaterArtifacts, true);
  assert.deepEqual(config.build.beforeBuildCommand, {
    script: 'node scripts/build-studio-windows.mjs',
    cwd: '.',
  });
  assert.equal(config.bundle.resources[stagedStudio], 'psf-studio.exe');
  assert.equal(
    config.bundle.resources['studio/target/windows-bundle/psf-studio-mcp.exe'],
    'psf-studio-mcp.exe',
  );
  assert.deepEqual(config.bundle.targets, ['msi']);
  const setup = await readFile(new URL('../packaging/windows/setup.iss', import.meta.url), 'utf8');
  assert.match(setup, /Create desktop shortcuts for both apps/);
  assert.match(setup, /Open PSF Studio/);
  assert.match(setup, /MsiEnumRelatedProductsW/);
  assert.match(setup, /\/UPDATE /);
  assert.deepEqual(config.bundle.windows.wix.componentRefs, [
    'StudioProtocol',
    'StudioStartMenuShortcut',
  ]);
});

test('builds signed updater and server notice feeds', async () => {
  const directory = await mkdtemp(path.join(os.tmpdir(), 'psf-guard-feeds-'));
  const version = '1.2.3';
  const files = [
    `PSF-Guard-${version}-windows-x64-setup.exe`,
    `PSF-Guard-${version}-linux-x86_64.AppImage`,
    `PSF-Guard-${version}-macos-aarch64.app.tar.gz`,
  ];
  for (const fileName of files) {
    await writeFile(path.join(directory, fileName), 'signed payload\n');
    await writeFile(path.join(directory, `${fileName}.sig`), `sig-${fileName}\n`);
  }

  const feeds = await buildReleaseFeeds({
    artifactDirectory: directory,
    version,
    tag: `v${version}`,
    publishedAt: '2026-07-26T18:00:00Z',
    summary: 'Catalog updates.',
  });

  assert.equal(feeds.updater.version, version);
  assert.equal(
    feeds.updater.platforms['linux-x86_64'].url,
    'https://github.com/theatrus/psf-guard/releases/download/v1.2.3/PSF-Guard-1.2.3-linux-x86_64.AppImage',
  );
  assert.equal(
    feeds.updater.platforms['linux-x86_64'].signature,
    'sig-PSF-Guard-1.2.3-linux-x86_64.AppImage',
  );
  assert.deepEqual(feeds.notice, {
    schema_version: 1,
    version,
    release_url: 'https://github.com/theatrus/psf-guard/releases/tag/v1.2.3',
    summary: 'Catalog updates.',
    urgency: 'normal',
    minimum_supported_version: '0.5.0',
    published_at: '2026-07-26T18:00:00Z',
  });
});

test('rejects a mismatched release tag', async () => {
  await assert.rejects(buildReleaseFeeds({
    artifactDirectory: os.tmpdir(),
    version: '1.2.3',
    tag: 'v1.2.4',
    publishedAt: '2026-07-26T18:00:00Z',
  }), /does not match/);
});

test('summarises release notes with their first sentence', () => {
  const summary = summaryFromNotes([
    '# PSF Guard 0.6.4',
    '',
    'This patch release reorganizes Settings. It had grown into one long page',
    'holding three separate jobs, so reaching any one of them meant scrolling',
    'past the other two. They are now tabs:',
    '',
    '- **Databases** — the catalog list.',
  ].join('\n'));

  // One line in the banner, so one sentence — not the whole paragraph, and
  // not the dangling "They are now tabs:" that introduces the list.
  assert.equal(summary, 'This patch release reorganizes Settings.');
});

test('strips markup and joins wrapped prose', () => {
  const summary = summaryFromNotes([
    '# PSF Guard 1.0.0',
    '',
    'Adds **stacking** for [OSC frames](https://example.com/osc) and',
    '`narrowband` palettes.',
  ].join('\n'));

  assert.equal(summary, 'Adds stacking for OSC frames and narrowband palettes.');
});

test('keeps dotted product names inside an update summary', () => {
  assert.equal(
    summaryFromNotes('PSF Guard 0.14 shows what your N.I.N.A. rigs are doing. More details follow.'),
    'PSF Guard 0.14 shows what your N.I.N.A. rigs are doing.',
  );
  assert.equal(
    summaryFromNotes('PSF Guard connects to N.I.N.A. More details follow.'),
    'PSF Guard connects to N.I.N.A.',
  );
});

test('stages one copy of each installer and keeps MSI and signed updater files', {
  skip: process.platform === 'win32' ? 'POSIX staging fixtures run on Linux and macOS' : false,
}, async (t) => {
  const workflow = await readFile(new URL('../.github/workflows/release.yml', import.meta.url), 'utf8');
  const match = /    - name: Prepare release assets\n[\s\S]*?      run: \|\n((?:        .*\n|\n)+)/.exec(workflow);
  assert.ok(match, 'release asset preparation step exists');
  const script = match[1].split('\n').map((line) => line.slice(8)).join('\n');
  const cases = [
    {
      os: 'ubuntu-22.04', cli: 'psf-guard-cli', asset: 'psf-guard-linux-x64',
      inputs: ['deb/PSF Guard_1.2.3_amd64.deb', 'appimage/PSF Guard_1.2.3_amd64.AppImage', 'appimage/PSF Guard_1.2.3_amd64.AppImage.sig'],
      // PSF Studio's archive and AppImage, beside the folder the archive
      // was made from.
      others: [
        'studio-linux/psf-studio-1.2.3-linux-x86_64.tar.gz',
        'studio-linux/PSF-Studio-1.2.3-linux-x86_64.AppImage',
        'studio-linux/psf-studio-1.2.3-linux-x86_64/bin/psf-studio',
        'studio-linux/PSF_Studio.AppDir/AppRun',
      ],
      outputs: [
        'PSF Guard_1.2.3_amd64.deb',
        'PSF-Guard-1.2.3-linux-x86_64.AppImage',
        'PSF-Guard-1.2.3-linux-x86_64.AppImage.sig',
        'psf-studio-1.2.3-linux-x86_64.tar.gz',
        'PSF-Studio-1.2.3-linux-x86_64.AppImage',
      ],
    },
    {
      os: 'windows-latest', cli: 'psf-guard-cli.exe', asset: 'psf-guard-windows-x64.exe',
      inputs: ['msi/PSF Guard_1.2.3_x64_en-US.msi', 'inno/PSF-Guard-1.2.3-windows-x64-setup.exe', 'inno/PSF-Guard-1.2.3-windows-x64-setup.exe.sig'],
      others: ['bundle/inno/innosetup-7.1.1-x64.exe', 'bundle/inno/payload/psf-guard.exe'],
      outputs: ['PSF Guard_1.2.3_x64_en-US.msi', 'PSF-Guard-1.2.3-windows-x64-setup.exe', 'PSF-Guard-1.2.3-windows-x64-setup.exe.sig'],
    },
    {
      os: 'macos-latest', cli: 'psf-guard-cli', asset: 'psf-guard-macos-arm64',
      inputs: ['dmg/PSF Guard_1.2.3_aarch64.dmg', 'macos/PSF Guard.app/Contents/MacOS/psf-guard', 'macos/PSF Guard.app.tar.gz', 'macos/PSF Guard.app.tar.gz.sig'],
      // PSF Studio's own disk image, outside Tauri's bundle folder.
      others: ['studio-dmg/PSF Studio_1.2.3_aarch64.dmg'],
      outputs: ['PSF.Guard_1.2.3_aarch64.dmg', 'PSF.Studio_1.2.3_aarch64.dmg', 'PSF-Guard-1.2.3-macos-aarch64.app.tar.gz', 'PSF-Guard-1.2.3-macos-aarch64.app.tar.gz.sig'],
    },
  ];
  for (const fixture of cases) {
    await t.test(fixture.os, async (t) => {
      const directory = await mkdtemp(path.join(os.tmpdir(), 'psf-release-assets-'));
      t.after(() => rm(directory, { recursive: true, force: true }));
      for (const name of [fixture.cli, ...fixture.inputs.map((name) => `bundle/${name}`), ...(fixture.others ?? [])]) {
        const file = path.join(directory, 'target/release', name);
        await mkdir(path.dirname(file), { recursive: true });
        await writeFile(file, `fixture ${name}\n`);
      }
      const expanded = script
        .replaceAll('${{ matrix.os }}', fixture.os)
        .replaceAll('${{ matrix.artifact_name }}', fixture.cli)
        .replaceAll('${{ matrix.asset_name }}', fixture.asset);
      await execFileAsync('bash', ['-e', '-c', expanded], { cwd: directory, env: { ...process.env, APP_VERSION: '1.2.3' } });
      assert.deepEqual((await readdir(path.join(directory, 'release-assets'))).sort(), [...fixture.outputs, fixture.asset].sort());
      const sourceSignature = fixture.inputs.find((name) => name.endsWith('.sig'));
      const stagedSignature = fixture.outputs.find((name) => name.endsWith('.sig'));
      for (const suffix of ['', '.sig']) {
        assert.deepEqual(
          await readFile(path.join(directory, 'release-assets', stagedSignature.slice(0, -4) + suffix)),
          await readFile(path.join(directory, 'target/release/bundle', sourceSignature.slice(0, -4) + suffix)),
        );
      }
    });
  }
});

test('keeps the default when the notes carry no prose', () => {
  assert.equal(summaryFromNotes('# PSF Guard 1.0.0\n\n- Only a list item.\n'), null);
  assert.equal(summaryFromNotes(''), null);
  assert.equal(summaryFromNotes('# Heading only\n'), null);
});

test('truncates a long opening sentence on a word boundary', () => {
  const long = `This release ${'improves things '.repeat(30)}everywhere.`;
  const summary = summaryFromNotes(`# PSF Guard 1.0.0\n\n${long}\n`);

  assert.ok(summary.length <= 201, `summary was ${summary.length} characters`);
  assert.ok(summary.endsWith('…'));
  assert.ok(!summary.includes('  '));
});

test('reads the summary shipped for a real tag', async () => {
  // Against the checked-in notes, so the extraction cannot drift from what
  // releases actually publish.
  assert.equal(
    await readReleaseSummary('v0.6.6'),
    'This patch release fixes the macOS installer so Gatekeeper can verify it.',
  );
  assert.equal(
    await readReleaseSummary('v0.6.5'),
    'This patch release fixes plate solving for binned NINA FITS files, adds star names to Seiza catalog packages, and shows full release summaries in update notices.',
  );
  assert.equal(
    await readReleaseSummary('v0.6.4'),
    'This patch release reorganizes Settings.',
  );
  assert.equal(
    await readReleaseSummary('v0.6.3'),
    'This patch release fixes the first-run catalog setup.',
  );
  assert.equal(
    await readReleaseSummary('v0.6.2'),
    'This patch release corrects the name of the stand-alone macOS CLI download.',
  );
});

test('falls back for a tag with no notes file', async () => {
  assert.equal(await readReleaseSummary('v99.99.99'), null);
  assert.equal(DEFAULT_SUMMARY, 'A new PSF Guard release is ready.');
});

test('the four-argument workflow invocation publishes a real summary', async (t) => {
  // This is the shape release.yml uses. It passes no summary, which is how
  // every notice up to 0.6.4 shipped the generic default line.
  const directory = await mkdtemp(path.join(os.tmpdir(), 'psf-guard-feeds-cli-'));
  t.after(() => rm(directory, { recursive: true, force: true }));

  const version = '0.6.4';
  for (const fileName of [
    `PSF-Guard-${version}-windows-x64-setup.exe`,
    `PSF-Guard-${version}-linux-x86_64.AppImage`,
    `PSF-Guard-${version}-macos-aarch64.app.tar.gz`,
  ]) {
    await writeFile(path.join(directory, fileName), 'payload\n');
    await writeFile(path.join(directory, `${fileName}.sig`), `sig-${fileName}\n`);
  }

  const scriptPath = fileURLToPath(new URL('./release-feeds.mjs', import.meta.url));
  await execFileAsync(process.execPath, [
    scriptPath,
    directory,
    version,
    `v${version}`,
    '2026-07-27T06:00:00Z',
  ]);

  const notice = JSON.parse(await readFile(path.join(directory, 'notice.json'), 'utf8'));
  assert.equal(notice.summary, 'This patch release reorganizes Settings.');
  assert.notEqual(notice.summary, DEFAULT_SUMMARY);

  const updater = JSON.parse(await readFile(path.join(directory, 'updater.json'), 'utf8'));
  assert.equal(updater.notes, notice.summary);
});
