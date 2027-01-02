# Build offline from vendored crates; the frontend dist ships prebuilt in
# Source0 (see scripts/make-rpm-sources.sh), so no network or npm is needed
# here -- this builds cleanly in mock/COPR.

# Rust release binaries carry no DWARF here (the release profile sets no
# debug), so there is nothing for find-debuginfo to harvest.
%global debug_package %{nil}
%global rustflags_debuginfo 0

Name:           psf-guard
Version:        0.18.0
Release:        1%{?dist}
Summary:        Astronomical image analysis and quality assessment tool for N.I.N.A.

License:        Apache-2.0
URL:            https://github.com/theatrus/psf-guard

# Both sources are produced by scripts/make-rpm-sources.sh (the upstream git
# archive does not contain the prebuilt frontend or the vendored crates).
Source0:        %{name}-%{version}.tar.gz
Source1:        %{name}-%{version}-vendor.tar.xz

BuildRequires:  rust >= 1.100.0
BuildRequires:  cargo
# libsqlite3-sys is built with the `bundled` feature: it compiles SQLite from C.
BuildRequires:  gcc
# systemd unit + sysusers.d handling (%%_unitdir, %%systemd_* macros, etc.).
BuildRequires:  systemd-rpm-macros

# Pulls the right Requires for the sysusers.d-created system user.
%{?sysusers_requires_compat}
Requires(post):   systemd
Requires(preun):  systemd
Requires(postun): systemd
# SQLite is statically bundled, so it is not a runtime dependency; image
# processing is pure Rust (seiza-imgproc), so no OpenCV is required.

%description
PSF Guard is a command-line utility and web server for analyzing N.I.N.A.
Target Scheduler databases and managing astronomical image files. It ports the
N.I.N.A. star-detection algorithm, performs PSF fitting (Gaussian/Moffat), and
serves an embedded React web interface for reviewing, grading, and organizing
FITS captures.

%prep
%autosetup -n %{name}-%{version} -p1
# rust-toolchain.toml pins a rustup channel; Fedora's cargo ignores it, but
# remove it so no rustup-based environment tries to fetch a toolchain offline.
rm -f rust-toolchain.toml
# Drop the vendored crates and cargo vendor's complete source-replacement
# config in beside the source. The generated config covers crates.io and any
# pinned Git sources without allowing network access during the RPM build.
tar -xf %{SOURCE1}

%build
# The frontend is already built into static/dist by make-rpm-sources.sh; tell
# build.rs not to invoke npm. Crates resolve from ./vendor, so build offline.
export PSF_GUARD_SKIP_FRONTEND_BUILD=1
export CARGO_NET_OFFLINE=true
# Build only the binary shipped by this package: one rustc job per core, but
# no more than one per 3 GB of memory, so a small builder runs few and a
# 32-core, 64 GB one about 21. `--jobs 1` held every build to one core (26-35
# min on any machine, 2026-10-23); the release profile's thin LTO keeps the
# final link well inside that budget.
%constrain_build -m 3072
cargo build --release --locked --bin psf-guard --jobs %{_smp_build_ncpus}

%install
install -Dpm0755 target/release/%{name} %{buildroot}%{_bindir}/%{name}

# systemd server integration.
install -Dpm0644 packaging/rpm/systemd/psf-guard.service \
    %{buildroot}%{_unitdir}/%{name}.service
install -Dpm0644 packaging/rpm/systemd/psf-guard.sysusers \
    %{buildroot}%{_sysusersdir}/%{name}.conf
install -Dpm0644 packaging/rpm/systemd/psf-guard-server.conf \
    %{buildroot}%{_sysconfdir}/%{name}/server.conf
# The worker: installed, not enabled. Its settings hold a token, so only
# root reads them.
install -Dpm0644 packaging/rpm/systemd/psf-guard-worker.service \
    %{buildroot}%{_unitdir}/%{name}-worker.service
install -Dpm0600 packaging/rpm/systemd/psf-guard-worker.conf \
    %{buildroot}%{_sysconfdir}/%{name}/worker.conf

# The psfguard system user is created by the sysusers.d file trigger that
# systemd installs for %%{_sysusersdir}, so no %%pre useradd is needed.
%post
%systemd_post %{name}.service %{name}-worker.service

%preun
%systemd_preun %{name}.service %{name}-worker.service

%postun
%systemd_postun_with_restart %{name}.service %{name}-worker.service

%files
%license LICENSE
%doc README.md psf-guard.toml.example
%{_bindir}/%{name}
%{_unitdir}/%{name}.service
%{_unitdir}/%{name}-worker.service
%{_sysusersdir}/%{name}.conf
%dir %{_sysconfdir}/%{name}
%config(noreplace) %{_sysconfdir}/%{name}/server.conf
%config(noreplace) %attr(0600,root,root) %{_sysconfdir}/%{name}/worker.conf

%changelog
* Fri Jan 01 2027 Yann Ramin <github@theatr.us> - 0.18.0-1
- Plan narrowband exposures around moonlight and search frames with queries.
- Combine channels with different binning and save partial mosaics.

* Sun Dec 27 2026 Yann Ramin <github@theatr.us> - 0.17.0-1
- Combine stacks from several rigs and compare captures with night forecasts
- Add coverage and rejection maps, Gaia DR4 color calibration and Studio video

* Sat Dec 19 2026 Yann Ramin <github@theatr.us> - 0.17.0~dev-1
- Interim development version on main; released builds come from release/* branches

* Fri Dec 18 2026 Yann Ramin <github@theatr.us> - 0.16.4-1
- Stop grading darks as stray light or noisy when their level drifts a few ADU
- Update to Seiza 0.73; stacks and masters are made again, update remote workers
- Dither each filter at its own template interval under Director
- Use each rig's own step times in night forecasts
- Set Target Scheduler flats handling for every project on a rig
- Show each rig as a card on the Live rigs page, with planning and pairing problems
- List every light and every project, including projects with no frames yet
- Fix every target's stored position at once from the Databases settings

* Tue Dec 15 2026 Yann Ramin <github@theatr.us> - 0.16.3-1
- Add WBPP master lights from folder imports as WBPP stacks of their target
- List each master, its target and how the target was found in the import preview
- Keep a copy of the WBPP log with each stack for download

* Mon Dec 14 2026 Yann Ramin <github@theatr.us> - 0.16.2-1
- Name mosaic panels in the planner by a pattern or by hand
- Read panel names from Target Scheduler targets and show them in the Library
- Raise the planning store to schema 39

* Sun Dec 13 2026 Yann Ramin <github@theatr.us> - 0.16.1-1
- Place imported targets at the imaged object, not the mount's position
- Add Fix target position to move a target to where its frames point
- Build macOS releases on the self-hosted Apple silicon runner

* Fri Dec 11 2026 Yann Ramin <github@theatr.us> - 0.16.0-1
- Drizzle dithered stacks and mosaics in PSF Guard and PSF Studio
- Calibrate color with camera and filter curves and tag exported files
- Add recipes, catalog masks and export proofing in PSF Studio

* Wed Dec 09 2026 Yann Ramin <github@theatr.us> - 0.15.5-1
- PSF Studio stacks light frames and mosaics, opens comets and line stacks from files with continuum subtraction, and turns a picture by 90°; simplified cards in PSF Guard; stacks no longer use a light with no stars as the reference frame

* Tue Dec 08 2026 Yann Ramin <github@theatr.us> - 0.15.4-1
- Catalog color and stars from another program in PSF Studio, tonight's plan alerts, and a fix for saving storage settings on Windows

* Mon Dec 07 2026 Yann Ramin <github@theatr.us> - 0.15.3-1
- Publish the Linux packages and the update feed that 0.15.2 lacked

* Sun Dec 06 2026 Yann Ramin <github@theatr.us> - 0.15.2-1
- Stack and plan comets, and send night alerts
- Show HDR and wide color in PSF Studio on Windows
- Run Seiza's models on the ONNX Runtime inside the Mac apps

* Sat Dec 05 2026 Yann Ramin <github@theatr.us> - 0.15.1-1
- Release PSF Studio for Linux as an archive and an AppImage

* Fri Dec 04 2026 Yann Ramin <github@theatr.us> - 0.15.0-1
- Open project stacks in PSF Studio and edit saved pictures in the browser
- Split color stacks into channels, calibrate overscan and export lights without calibration frames

* Sat Nov 21 2026 Yann Ramin <github@theatr.us> - 0.14.2-1
- Download ONNX Runtime from PSF Guard's copy while Microsoft's is offline
- Start a plan from the Library toolbar or the project picker
- Add objective so a rig can join a plan that has none

* Fri Nov 20 2026 Yann Ramin <github@theatr.us> - 0.14.1-1
- Offer only the rig's own N.I.N.A. profile's exposure templates
- Accept horizon files that repeat an azimuth, read as N.I.N.A. reads them
- Let Run now wait for the import lock instead of failing
- Remove duplicate release downloads and fix update summaries

* Tue Nov 17 2026 Yann Ramin <github@theatr.us> - 0.14.0-1
- Add Sync live status, rig plugin setup and activation review in the Library
- Add seasonal sky visibility, offline maps and Seiza noise reduction
- Improve catalog merging, calibration matching and worker setup

* Sun Nov 01 2026 Yann Ramin <github@theatr.us> - 0.13.0-1
- Add GPU stacking, integrated mosaics, live previews and remote workers
- Add color-processing steps, stack inspection tools and grouped Settings

* Thu Oct 29 2026 Yann Ramin <github@theatr.us> - 0.12.5-1
- Keep renamed lights renamed in catalogs a sync writes, and merge their twins
- Name a missing image folder in the renamed-lights check

* Wed Oct 28 2026 Yann Ramin <github@theatr.us> - 0.12.4-1
- Start the server when an image folder is missing
- Keep a renamed file's frame, and merge frames imported twice after a rename
- Judge flat coverage by the nearest contributing flat
- Fix a stale processing result after a reload, and a second scrollbar over Stacks
- Update zstd for four memory-safety advisories

* Fri Oct 23 2026 Yann Ramin <github@theatr.us> - 0.12.3-1
- Add project and plan removal, collaboration exit, and color-channel processing
- Fix stack orientation, clipped star colors, and large-file downloads

* Wed Oct 21 2026 Yann Ramin <github@theatr.us> - 0.12.2-1
- Show completed stack previews on the desktop Sky map
- Fix Windows desktop startup and keep its server socket reserved across restarts
- Resolve matching frame copies while files move between image folders

* Wed Oct 21 2026 Yann Ramin <github@theatr.us> - 0.12.1-1
- Stop trusting HTTPS certificates issued through distrusted emSign
  intermediates (RUSTSEC-2026-0382, RUSTSEC-2026-0383)

* Tue Oct 20 2026 Yann Ramin <github@theatr.us> - 0.12.0-1
- Add measured flat matching, calibration review, new stack processing,
  scheduled backups, and Target Scheduler imports into owned catalogs
- Deprecate direct Target Scheduler access; support continues through 0.12

* Sun Oct 11 2026 Yann Ramin <github@theatr.us> - 0.11.0-1
- Planning: frame targets and mosaics on the sky, set exposure plans per rig, and write them into each rig's Target Scheduler database
- Stacks has a view of its own: noise-weighted channel stacks, colour composed after the last channel, and WBPP runs from the same page
- Dark and bias masters prefer a complete set at the set point; lights the library cannot calibrate are named; Settings, Calibration tab
- PSF Guard is an MCP server: agents read and change catalogs, plans and stacks within the app's limits
- Quality scans measure signal-to-noise against Gaia stars
- Stacks and masters can use their own folders, a disk limit clears old previews, and Purge Rejects moves old rejects to a trash folder
- Pairing a rig with the N.I.N.A. Director plugin is an early beta; Target Scheduler with PSF Guard Sync stays the main path

* Wed Oct 07 2026 Yann Ramin <github@theatr.us> - 0.10.5-1
- WBPP exports and runs give each night's darks their own set, so WBPP no longer averages them into one master
- Dark masters use the nearest complete night of darks, and darks more than six months from the lights no longer match
- The calibration coverage report says why a night has no flats and which masters from other software it uses
- The desktop app writes a daily log file; Settings, Open logs opens the folder

* Sat Oct 03 2026 Yann Ramin <github@theatr.us> - 0.10.4-1
- Analyze new frames as they arrive, an option per database, scores frames that sync, upload or import brings in
- Frames with plenty of stars no longer score near zero because one measurement found none
- The quality scan no longer records zero stars for a frame still being copied
- Calibration frames are dated by the night they belong to; dawn flats west of Greenwich no longer land a day late
- Frames far softer than their target's best score low, judged across every night
- A rotator that slipped is caught: frames turned away from the target's framing without a reported turn score low and stay out of stacks

* Sun Sep 27 2026 Yann Ramin <github@theatr.us> - 0.10.3-1
- A server that ran a newer preview build starts again on 0.10: the browser user file keeps fields this version does not know, such as API tokens, instead of refusing to load

* Sat Sep 26 2026 Yann Ramin <github@theatr.us> - 0.10.2-1
- Stack in WBPP runs PixInsight's WeightedBatchPreprocessing on the server, with a queue across databases
- WBPP settings for exports and runs: quality, Fast Integration, drizzle, autocrop, rejection
- Automatic import scans image directories on open and on a schedule
- AstroBin acquisition CSV from the Overview and the astrobin-csv command
- RGB masters preview in colour instead of crashing the preview worker
- N.I.N.A. flat coverage sync no longer fails after a server update

* Thu Sep 24 2026 Yann Ramin <github@theatr.us> - 0.10.1-1
- Empty catalogs and projects show zero grading counts instead of a database error

* Mon Sep 21 2026 Yann Ramin <github@theatr.us> - 0.10.0-1
- Sky view: all-sky map of every catalog's targets, flat or globe, with stack previews, constellations, and a night-by-night replay
- Overview summaries answered from covering indexes; large catalogs load in well under a second
- Import keeps another rig's frames out of a catalog that knows its own; uploads from another rig are refused
- Sky view remembers its turn and zoom for the session

* Wed Sep 16 2026 Yann Ramin <github@theatr.us> - 0.9.6-1
- Exports keep each night's flats with its lights; link or reference frames in place; scripts-only download
- Stack previews rebuild on their own after new frames or grades, with a per-project exposure-group split
- Rotation skew and warm-sensor frames are flagged and recommended for rejection
- A flat master is checked against the flats that made it; drifting frames stay out
- Hot-pixel suppression per calibration session; sky-flat masters reject moving stars better; native star masks for flats
- Inspect the masters behind a stack; review and invalidate scheduler flat coverage
- Integrated exposure in hours and minutes on stack and color previews
- Import preview and progress show under the right database and report when finished

* Tue Sep 08 2026 Yann Ramin <github@theatr.us> - 0.9.5-1
- Merge alternate target names and move exposures between targets, with a preview
- RC-Astro tool steps per linear input channel in color-stack processing
- Completed stacks get a second integration pass that rejects trails in early frames
- Bounded, pool-aware stack preparation with a serial fallback when memory is short
- Scheduler merge adopts rows an import or upload already added instead of duplicating them
- A calibration file moved by a filer and imported again keeps one row; stacking hands each file to the integrator once
- Applied stack processing and reverts survive reloads
- PixInsight master bias files with a blank FILTER header work during stacking

* Mon Sep 08 2026 Yann Ramin <github@theatr.us> - 0.9.4-1
- Browser sign-in works over direct HTTP; local servers on different ports keep separate sessions
- Remote uploads take the receive directory's usual file permissions
- New server option keep_failed_uploads keeps a rejected upload's staged file for inspection

* Tue Sep 01 2026 Yann Ramin <github@theatr.us> - 0.9.3-1
- Images tab Status filter works again
- Master darks, biases, and flats from PixInsight or Siril match and calibrate stacks
- The catalog is backed up beside itself before each schema upgrade
- Startup no longer reads every calibration frame's header; readout names fill in afterwards
- A chosen remote upload folder layout replaces the detected one; dates inside folder names become tokens

* Tue Sep 01 2026 Yann Ramin <github@theatr.us> - 0.9.2-1
- Max HFR and Min stars reject limits, like N.I.N.A. subframe selection
- Satellite-trail checking can be turned off for grading
- Calibration matching tells named readout modes apart
- Stack previews remember the scoring settings that admitted their frames
- Remote image intake keeps a durable identity and can match a catalog folder tree
- Remote sync waits out transient SQLite locks

* Fri Aug 29 2026 Yann Ramin <github@theatr.us> - 0.9.1-1
- Every view lays out for phone screens
- RC-Astro steps cache one by one, so changing a later step reuses earlier work

* Fri Aug 29 2026 Yann Ramin <github@theatr.us> - 0.9.0-1
- Run RC-Astro BlurXTerminator, NoiseXTerminator, and StarXTerminator on stack previews
- Star removal keeps starless and stars as separate stacked outputs
- Fence calibration frames around an optical change; library grouped by night
- Measure stack signal-to-noise growth with depth, with an SNR curve per channel
- Calibrate each night of a multi-night stack with its own masters
- Sensor tilt and aberration inspector with ASTAP-style figures
- Database filters on the Overview and project picker; per-export WBPP layout
- One-time-code pairing for remote clients
* Fri Aug 14 2026 Yann Ramin <github@theatr.us> - 0.8.0-1
- Read XISF frames everywhere FITS frames are read
- Export a WBPP-ready tree with a PixInsight launch script
- Star detector presets sized to the telescope, plus upstream detector options
- Label annotated stars with their measured HFR
- Fill measured star count and HFR into imported images after analysis
- Cap the quality score of frames measured to have zero stars
- Named processing setups; faster stack previews

* Sun Aug 02 2026 Yann Ramin <github@theatr.us> - 0.7.0-1
- Queue stack builds and resume them as a night grows
- Require a login on a server that listens beyond loopback
- Keep every channel of a target facing the same way
- Crop color previews to the sky every channel covers

* Tue Jul 28 2026 Yann Ramin <github@theatr.us> - 0.6.6-1
- Notarize and staple the macOS disk image for Gatekeeper

* Tue Jul 28 2026 Yann Ramin <github@theatr.us> - 0.6.5-1
- Fix N.I.N.A. pixel-scale hints and install star identifier catalogs
- Show the release summary in update notices

* Sun Jul 26 2026 Yann Ramin <github@theatr.us> - 0.6.4-1
- Split Settings into Databases, Catalogs, and Sync tabs

* Sun Jul 26 2026 Yann Ramin <github@theatr.us> - 0.6.3-1
- Offer both catalog import paths on first run

* Sun Jul 26 2026 Yann Ramin <github@theatr.us> - 0.6.2-1
- Label the Apple Silicon standalone CLI with its correct architecture

* Sun Jul 26 2026 Yann Ramin <github@theatr.us> - 0.6.1-1
- Fix Windows release packaging and publish the 0.6 feature set

* Sun Jul 26 2026 Yann Ramin <github@theatr.us> - 0.6.0-1
- Add FITS catalog import and export, stack and color previews, calibration
  libraries, satellite trail checks, remote sync, and signed desktop updates

* Sun Jul 19 2026 Yann Ramin <github@theatr.us> - 0.5.0-1
- Add Seiza plate solving, astrometry overlays and evidence, off-target
  sequence grading, and astrometry-aware regrading

* Sun Jul 12 2026 Yann Ramin <github@theatr.us> - 0.4.2-1
- Update to 0.4.2: FITS reading, header parsing, and image statistics now go
  through seiza-fits, substantially speeding up every FITS-backed operation
  (screening, previews, star detection)

* Mon Jul 06 2026 Yann Ramin <github@theatr.us> - 0.4.1-1
- Update to 0.4.1: detail-view image rendering fixes while navigating and
  zooming, restored NSIS release uploads, release/CI reliability improvements,
  README screenshot refreshes, and dependency updates

* Sun Jul 05 2026 Yann Ramin <github@theatr.us> - 0.4.0-1
- Update to 0.4.0: priority-aware worker pools, async on-demand preview
  generation, occlusion/cloud photometric screening improvements, two-database
  sync commands, out-of-tree reject archive, dedicated psf-guard-cli binary,
  and a working server --host flag

* Sun Jun 28 2026 Yann Ramin <github@theatr.us> - 0.3.0-2
- Bump packaging release

* Sun Jun 28 2026 Yann Ramin <github@theatr.us> - 0.3.0-1
- Initial Fedora packaging (offline build from vendored crates + prebuilt frontend)
- Ship psf-guard.service (server mode) with a dedicated psfguard system user,
  StateDirectory registry, CacheDirectory cache, and /etc/psf-guard/server.conf
