import { defineConfig, devices } from '@playwright/test';
import releaseHighlights from './src/updates/highlights.json' with { type: 'json' };
import { mkdtempSync, writeFileSync } from 'node:fs';
import { execFileSync } from 'node:child_process';
import { tmpdir } from 'node:os';
import path from 'node:path';

const root = process.env.PSF_GUARD_DIRECTOR_E2E_TMP ?? mkdtempSync(path.join(tmpdir(), 'psf-guard-director-ui-'));
// Some Windows test hosts grant extra users access to TEMP. Protect only this
// newly created fixture directory, keeping the production credential check intact.
if (!process.env.PSF_GUARD_DIRECTOR_E2E_TMP && process.platform === 'win32') {
  execFileSync('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', `
    $sid = [System.Security.Principal.WindowsIdentity]::GetCurrent().User
    $acl = New-Object System.Security.AccessControl.DirectorySecurity
    $acl.SetOwner($sid)
    $acl.SetAccessRuleProtection($true, $false)
    $rule = New-Object System.Security.AccessControl.FileSystemAccessRule($sid, 'FullControl', 'ContainerInherit,ObjectInherit', 'None', 'Allow')
    $acl.AddAccessRule($rule)
    [System.IO.Directory]::SetAccessControl($env:PSF_GUARD_PRIVATE_TEST_ROOT, $acl)
  `], { env: { ...process.env, PSF_GUARD_PRIVATE_TEST_ROOT: root }, windowsHide: true });
}
process.env.PSF_GUARD_DIRECTOR_E2E_TMP = root;
const port = Number(process.env.PSF_GUARD_DIRECTOR_E2E_PORT ?? 13742);
// A stand-in forecast provider, which the server's config file points at.
const forecastPort = Number(process.env.PSF_GUARD_DIRECTOR_FORECAST_PORT ?? port + 1);
const serverConfig = path.join(root, 'server.toml');
writeFileSync(serverConfig, `[server]\n\n[server.forecasts]\nopen_meteo_url = "http://127.0.0.1:${forecastPort}"\n\n[cache]\n`);
const binary = process.env.PSF_GUARD_E2E_BINARY;
const command = binary ? `"${binary}"` : 'cargo run --manifest-path ../Cargo.toml --bin psf-guard --';

// Locally, end a hung run; see playwright.config.ts. CI keeps no limit.
const globalTimeout = process.env.CI
  ? 0
  : Number(process.env.PSF_GUARD_E2E_GLOBAL_TIMEOUT_MS ?? 30 * 60_000);

// One browser engine for each run. The specs build on the plans and rigs
// the specs before them left on the server, and several need a server with
// none, so a second engine cannot follow the first on the same server.
// PSF_GUARD_DIRECTOR_E2E_BROWSER=webkit runs Safari's engine, which the
// macOS app's WebView shares; see playwright.config.ts for what differs
// there and why it asks for reduced motion. In WebKit the specs that check
// layout at several widths, native form fields and the sky drawings run.
// The specs that follow a server-side flow, such as a collaboration import,
// a plugin's reports and a transfer, stay Chromium-only.
// PSF_GUARD_DIRECTOR_E2E_BROWSER=firefox runs only the Settings width spec,
// which covers how Firefox sizes Settings around a wide table (#1300).
const engine = process.env.PSF_GUARD_DIRECTOR_E2E_BROWSER ?? 'chromium';
if (engine !== 'chromium' && engine !== 'webkit' && engine !== 'firefox') {
  throw new Error(`PSF_GUARD_DIRECTOR_E2E_BROWSER is "${engine}": set it to chromium, webkit or firefox, or leave it unset for chromium.`);
}
const project = engine === 'firefox'
  ? {
    name: 'firefox',
    use: { ...devices['Desktop Firefox'], contextOptions: { reducedMotion: 'reduce' as const } },
    testMatch: ['settings-width.spec.ts'],
  }
  : engine === 'webkit'
  ? {
    name: 'webkit',
    use: { ...devices['Desktop Safari'], contextOptions: { reducedMotion: 'reduce' as const } },
    testMatch: ['catalogs.spec.ts', 'forecasts.spec.ts', 'framing-sky.spec.ts', 'layout.spec.ts', 'live.spec.ts', 'management.spec.ts', 'moon.spec.ts', 'mosaic-panels.spec.ts', 'night-overrides.spec.ts', 'nights.spec.ts', 'rig-limits.spec.ts', 'rig-templates.spec.ts', 'settings-width.spec.ts', 'ts-settings.spec.ts', 'weather.spec.ts'],
  }
  : { name: 'chromium', use: devices['Desktop Chrome'] };

export default defineConfig({
  testDir: './e2e-director',
  workers: 1,
  retries: 0,
  timeout: 30_000,
  globalTimeout,
  use: {
    baseURL: `http://127.0.0.1:${port}`,
    trace: 'retain-on-failure',
    screenshot: 'only-on-failure',
    // The plan list opens compact by default; these specs read the full cards.
    storageState: {
      cookies: [],
      origins: [{ origin: `http://127.0.0.1:${port}`, localStorage: [
        { name: 'psf-guard.whats-new.acknowledged', value: releaseHighlights[0].version },
        { name: 'psf-guard.display-preferences', value: JSON.stringify({ libraryDensity: 'detailed' }) },
      ] }],
    },
  },
  projects: [project],
  webServer: [{
    command: `node e2e-director/forecast-provider.mjs ${forecastPort}`,
    url: `http://127.0.0.1:${forecastPort}/health`,
    reuseExistingServer: false,
    timeout: 15_000,
  }, {
    command: `${command} server --host 127.0.0.1 --port ${port} --config "${serverConfig}" --registry "${path.join(root, 'registry.json')}" --cache-dir "${path.join(root, 'cache')}" --director-meta "${path.join(root, 'meta.sqlite')}" --allow-database-management --static-dir "${path.resolve('dist')}"`,
    url: `http://127.0.0.1:${port}/api/info`,
    reuseExistingServer: false,
    timeout: 180_000,
    // No update banner when a newer release is out; see playwright.config.ts.
    env: { PSF_GUARD_UPDATE_NOTICE: 'off' },
  }],
});
