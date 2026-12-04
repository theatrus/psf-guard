import { spawnSync } from 'node:child_process';
import { copyFileSync, mkdirSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const studio = fileURLToPath(new URL('../studio/', import.meta.url));
const targetDir = path.resolve(process.env.STUDIO_CARGO_TARGET_DIR || path.join(studio, 'target'));
const target = process.env.TAURI_ENV_TARGET_TRIPLE || process.env.CARGO_BUILD_TARGET;
// Studio, and the MCP server an assistant drives it through.
const programs = ['psf-studio', 'psf-studio-mcp'];
const args = ['build', '--locked', '--release', '--target-dir', targetDir];
for (const program of programs) args.push('-p', program);
if (target) args.push('--target', target);

// Studio selects its own pinned toolchain from studio/rust-toolchain.toml.
const env = { ...process.env };
delete env.RUSTUP_TOOLCHAIN;
const build = spawnSync('cargo', args, { cwd: studio, env, stdio: 'inherit' });
if (build.error) throw build.error;
if (build.status !== 0) process.exit(build.status ?? 1);

const built = path.join(targetDir, target ?? '', 'release');
const staging = path.join(studio, 'target', 'windows-bundle');
mkdirSync(staging, { recursive: true });
for (const program of programs) {
  copyFileSync(path.join(built, `${program}.exe`), path.join(staging, `${program}.exe`));
}
