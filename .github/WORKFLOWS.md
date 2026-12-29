# PSF Guard CI/CD Workflows

This repository contains workflows for building both CLI and desktop versions of PSF Guard.

## Workflow Overview

### Pull requests and branch builds

The CI workflow builds the React app once and shares the `guard-web`
artifact with the Rust tests, Tauri builds and Playwright. Each job
downloads the artifact from its own run. Linux runs Vitest, the Node
script tests and Rust formatting. Clippy, Rust tests and desktop builds
still run on Linux, Windows and macOS.

A push to `main` waits one minute before starting the CI matrix. A newer
push cancels the previous validation run for CI, Studio and RPM. Each PR
has its own run. Publishing Docker images, building tags and running
manual builds stay separate from this batching.

The Docker and RPM checks always report on pull requests. They skip
packaging for changes confined to `docs/`, `.github/WORKFLOWS.md` or
the standalone `studio/` workspace. Docker-only changes skip RPM, and
RPM-only changes skip Docker. Shared Rust crates, the web app, and unknown
paths build both. Run `bash scripts/package-inputs.test.sh` to check these
rules, including moves out of a source directory.

### Release Workflows (Run on version tags)

1. **`release.yml`** - Complete release with both CLI and Desktop apps
   - Creates both CLI binaries and Tauri desktop applications
   - Produces standalone executables and native installers
   - **Artifacts**: 
     - **CLI binaries**: `psf-guard-{platform}-x64` executables
     - **Linux**: `.deb` packages, `.AppImage` bundles
     - **Windows**: `.msi` installers, Inno Setup installers
     - **macOS**: `.dmg` installers, `.app` bundles (zipped)
     - **Updates**: signed Tauri payloads, `updater.json`, and `notice.json`

The operator checklist lives in [`docs/RELEASING.md`](../docs/RELEASING.md).
The update feeds and signing boundary are documented in
[`docs/UPDATES.md`](../docs/UPDATES.md).

## Build Process

### Frontend Build
To reproduce the shared frontend build locally, run the following commands.
```bash
cd static
npm ci
npm run build
```

### Tauri Build Process
The release workflow builds both CLI and Tauri versions:
1. Install system dependencies (WebKit, etc.)
2. Install Node.js and build frontend
3. Install Rust toolchain
4. Install Tauri CLI: `cargo install tauri-cli --version "^2.0"`
5. Build CLI binary: `cargo build --release --locked`
6. Build and sign Tauri updater payloads
7. Package and upload CLI binaries, native bundles, and stable updater files
8. Generate and attach the desktop updater and server notice feeds

## System Dependencies

### Ubuntu/Debian
```bash
sudo apt-get install -y \
  libwebkit2gtk-4.1-dev \
  libappindicator3-dev \
  librsvg2-dev \
  patchelf
```

### macOS
```bash
```

### Windows
- WebKit dependencies are handled by Tauri automatically

## Smart Binary Architecture

PSF Guard uses a smart binary approach:
- Single binary that detects run mode automatically
- GUI mode: When `tauri` feature is enabled and no CLI arguments passed
- CLI mode: When arguments are provided OR `tauri` feature is disabled

This means:
- `cargo run` → GUI mode (if tauri feature enabled)
- `cargo run -- server --help` → CLI mode
- `cargo run --features tauri` → GUI mode
- `cargo run --features tauri -- --help` → CLI mode

## Release Artifacts

All releases now include both CLI binaries and desktop applications:

### CLI Binaries
- `psf-guard-linux-x64` - Standalone Linux binary
- `psf-guard-windows-x64.exe` - Standalone Windows binary
- `psf-guard-macos-arm64` - Standalone Apple Silicon macOS binary

### Desktop Applications
- **Linux**: 
  - `*.deb` - Debian package installer
  - `*.AppImage` - Portable application bundle
- **Windows**:
  - `*.msi` - Windows Installer package
  - `*-setup.exe` - Inno Setup installer
- **macOS**:
  - `*.dmg` - macOS disk image installer
  - `*-macos.zip` - Zipped .app bundle

## Running Workflows

### Trigger CI
- Push to `main` or `master` branch
- Create pull request targeting `main` or `master`

### Trigger Release
- Create and push a version tag: `git tag v1.0.0 && git push origin v1.0.0`
- A single comprehensive release will be created with both CLI binaries and desktop applications
- Release notes are generated automatically
- The workflow attaches update feeds to GitHub. A separate job copies them to
  `updates.psf-guard.com`.

## Development Tips

1. **Test locally before pushing**: Use `cargo tauri build` to test Tauri builds locally
2. **Frontend changes**: Ensure `npm run build` works in the `static/` directory
3. **Version bumps**: Update version in `Cargo.toml` and `tauri.conf.json`
4. **Platform testing**: The CI workflows test on all three major platforms
5. **Cache optimization**: Workflows use extensive caching for faster builds

## Troubleshooting

### Common Issues

1. **Tauri build fails**: 
   - Check system dependencies are installed
   - Ensure frontend builds successfully
   - Verify Tauri CLI is the correct version

   - Verify the two `TAURI_SIGNING_*` secrets in the `release` environment, described in `docs/UPDATES.md`

2. **Bundle generation fails**:
   - Ensure all required system dependencies are installed
   - Check Tauri configuration in `tauri.conf.json`
   - Verify app icons exist and are properly configured

3. **Frontend build fails**:
   - Check Node.js version (should be 24)
   - Verify `package-lock.json` is committed
   - Ensure all npm dependencies are available
