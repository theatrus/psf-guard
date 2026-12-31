# Remote workers

Status: **built for RC-Astro steps and stack builds' channels.**
Last updated: 2026-10-24

This record describes how PSF Guard hands work to another machine: the task
board, the worker protocol, how files move, and which work goes first. It is
step 11 of [One job line](job-line.md#migration). The user guide is
[Workers](../REMOTE_WORKERS.md).

## Shape

```text
work on this server ──submit──► task board ◄──claim / report / complete── worker
   (waits on a Ticket)           (server)                                  │
                                    ▲                        this server's worker (in process)
                                    └──────── the same calls ────────────┘
```

- **The task board** (`crates/guard/workers/src/workers/board.rs`) holds the tasks waiting
  for a worker, the workers connected, and the lease each running task is
  under. It lives on `AppState.jobs.workers`.
- **A task** is a kind, a JSON spec, named input files, named output files
  and what a worker must offer to run it (`TaskNeeds`). The shared types are
  in `crates/guard/workers/src/remote_work/`.
- **A worker advertises its work**: the task kinds it accepts
  (`Offers.work`) and the provider of each processing step it runs
  (`Offers.steps`; `Offers.rc_astro` for a server from before providers). `psf-guard worker
  --work` narrows them; without it a worker accepts everything it can run.
- **Work on this server** submits a task and waits on its `Ticket`, on its
  own thread. Dropping the ticket takes the task off the board and removes
  its files.
- **A worker** claims the first queued task it can run, reports progress,
  sends back its outputs, and completes or fails the task.
- **This server's own worker** (`crates/guard/workers/src/workers/local.rs`) registers on
  the board and claims tasks through the same calls, without HTTP. Every
  RC-Astro step this server runs takes the path a remote one does, as
  [the job line decided](job-line.md#decisions-on-earlier-open-questions).

The board sits below the job line: a processing run is still an entry in the
stack line, and only its RC-Astro steps become tasks. Moving whole line
entries to workers waits for the work below.

## Leases and priority

- A claim gives the worker a lease that lasts a minute. Each progress report
  renews it; the worker reports six times a lease, through its downloads,
  the run and its uploads.
- A task goes back in its place when its lease runs out, or when its worker
  leaves, registers again or has its token revoked. Each counts one attempt;
  the third fails the task with the reason.
- A worker runs as many tasks at once as its slots (`--slots`, 1 to 16,
  default 1). This server's own worker has one slot, so two processing runs
  no longer run RC-Astro tools on this server at once; one GPU runs them
  faster one after the other.
- A person's task goes ahead of automatic work. Otherwise tasks run in the
  order they were submitted.
- **Placement.** Each kind of task has a `WorkPlacement`, set in Settings ›
  Workers and stored in `remote_workers` in the registry: `workers_first`
  (the default), `workers_only` or `this_server`. Under workers first, this
  server's worker is the fallback: it claims a task only when no connected
  worker of another machine can run it, so a worker that accepts a tool runs
  it even while busy, and this server takes over once that worker has not
  been heard from for 90 seconds. Stack builds and WBPP runs are not tasks
  yet and stay on this server.
- This server's worker always counts as connected, since a tool it runs may
  report nothing for minutes.
- A queued task that no connected worker can run waits 30 seconds for one,
  then fails with what it needs.
- A stop takes the task off the board. The worker's next report is
  answered with a stop, and the worker stops the task.
- A task that a worker of another machine fails goes back in the queue for
  this server when this server can run it at the same version, such as
  when the worker's GPU driver or licence broke. That worker is not sent the
  task again. Otherwise the task fails with the worker's error. A task this server's worker
  runs is stopped before the stop returns, so a stopped tool is killed and
  its folder removed, as before.
- This server's worker holds no expiring lease: it cannot vanish without the
  server, and a tool may report nothing for minutes.

## Trust

A worker in remote mode gets a spec and the files that spec lists, and
nothing else. A worker in shared mode can also read the rest of the
exchange folder through the share.

- **Tokens.** Settings › Performance › Workers mints one token per worker (`psfw_` and 64
  hex digits). The registry keeps its SHA-256 (`remote_workers.tokens`).
  The workers' routes (`/api/workers/v1/`) skip the user sign-in, and each
  request is checked against the tokens. A token reaches only the sessions
  registered with it and the tasks those sessions hold. Revoking a token
  removes its sessions and requeues their tasks.
- **Leases.** Every request about a task sends its lease
  (`x-psf-worker-lease`). An answer under a lease that is not current is
  refused with `409`.
- **Outputs.** An upload carries its SHA-256 (`x-psf-sha256`) and is
  refused when the bytes differ. On completion the server reads each output
  in the task folder and checks its size and digest against the worker's
  list, and checks that every required output is there. Only then does the
  waiting work read it. File names are restricted, so no name leaves the
  task's folder.
- **Settings.** Minting, revoking and the exchange folder need read-write
  access on a server that allows database management. A token is minted
  only from a signed-in session, not with an API token.

## Files

A task's files live in its own folder,
`<exchange>/psf-guard-exchange/tasks/<task>/`, and each lease writes its
outputs in `<task>/<lease>/`, so a worker that lost its lease cannot
overwrite the next worker's outputs. The exchange folder is
`<cache>/workers` unless one is chosen in Settings › Performance › Workers. PSF Guard
removes only what it wrote: a server start removes task folders and probes
older than six hours, named by a task or session id, since another server
may share the folder.

- **Remote mode.** The worker downloads each input
  (`GET …/inputs/{name}`) into its scratch folder, and uploads each output
  (`PUT …/outputs/{name}`), streamed in both directions.
- **Shared mode.** The worker registers its maps from server folders to its
  own. The claim sends each input's server path and size; the worker reads
  it through its maps when the size matches and downloads it otherwise. The
  server writes a probe file in the exchange folder at registration; a
  worker that reads it and writes the same bytes beside it is sent output
  paths too, and writes its outputs straight into its lease's folder. A worker
  that fails the probe uploads its outputs.

Inputs that are already on shared storage, such as a stack build's frames,
will reach a shared worker by path without passing through the exchange
folder.

## Protocol

All under `/api/workers/v1`, with `Authorization: Bearer psfw_…`:

| Request | Answer |
|---|---|
| `POST /register` with name, version, protocol, offers and file access | session, lease and poll seconds, and a probe for shared mode |
| `POST /sessions/{s}/probe` with the probe's digest | whether files go by path |
| `POST /sessions/{s}/claim` | `200` with a task, or `204` after 25 seconds without one |
| `POST /sessions/{s}/tasks/{t}/progress` with a fraction | whether to stop |
| `GET /sessions/{s}/tasks/{t}/inputs/{name}` | the file |
| `PUT /sessions/{s}/tasks/{t}/preview` with a PNG and its frame count in `x-psf-frames` | `204` |
| `PUT /sessions/{s}/tasks/{t}/outputs/{name}` with its digest | `204` |
| `POST /sessions/{s}/tasks/{t}/complete` with the result and each output's size and digest | `204`, or why the check failed |
| `POST /sessions/{s}/tasks/{t}/fail` with the error and its cause | `204` |
| `POST /sessions/{s}/leave` | `204`; its task goes back in the queue |

`401` means the token is not valid: the worker stops its tasks and exits.
`404` means the session is unknown, such as after a server restart: the
worker stops its tasks and registers again. Either answer to a progress
report stops the task in hand. The worker refuses an assignment whose task
id is not a UUID or whose file names are not plain names. A worker that
registers again under its name replaces its old session. `register` answers
`423` when that would replace a running worker that itself replaced a
running one within 150 seconds, or when the token already has 16 running
workers: two workers with one token and name would otherwise replace each
other without end. A worker counts as running when it was heard from within
30 seconds. Workers up to 0.17 also back off at `423`, up to a minute
between attempts. The protocol has a version; a server refuses a worker that
speaks another one and explains which release to install.

## RC-Astro steps

Each tool in a chain is one task (`rc_astro_step`). The chain's prefix
caching stays on the server, so a chain resumes from its deepest cached
step whichever worker ran the earlier steps.

- **Schemas.** A chain's schemas come from the connected workers that the
  placement allows, by name first, then from this server's rc-astro,
  licensed first. A processing run restored from the journal retries, for
  up to 30 minutes, while no connected worker offers its tools, since
  workers join again some time after a restart. A step falls
  back to this server only at the same version, since the version is part
  of the chain's cache identity; otherwise it fails, and the next apply picks
  this server's version. This server's
  rc-astro is probed again once a minute, so installing it needs no
  restart. `PSF_GUARD_RC_ASTRO=off` leaves rc-astro to the workers.
- **Needs.** The task needs that tool at that CLI and model version,
  licensed, since both versions are part of the result's cache identity.
- **Spec.** The schema, the request and the headers rc-astro reads, with
  the padded image as `input.fits`. Outputs are `processed.fits` and,
  optionally, `stars.fits`. Coverage is restored on the server.
- **Progress.** The stage reads `NoiseXTerminator on studio-pc` while a
  remote worker runs it.

## Processing steps by provider

A chain's steps are grouped by category (`sharpen`, `denoise`,
`star_removal`), each run by one provider: an RC-Astro tool, Seiza's
noise model (`noise-model`, a `denoise` provider) or Seiza's sharpen model
(`sharpen-model`, a `sharpen` provider). `remote_work/steps.rs`
lists the providers, and every other part reads that list, so a new model
is one more provider and an engine behind the same interface.

- **One runner interface.** `StepRunner` is what an engine implements: the
  schemas of the providers this machine can run, the payload a task
  carries, the outputs, whether it reads the image's holes, the run, and
  what a person does when no machine has it. `RcAstroEngine` runs the three
  RC-Astro providers; `SeizaNoiseEngine` runs the model. A provider's
  schema is its contract: name, the version that identifies its output,
  license, and parameters with ranges. PSF Guard builds the model's schema,
  with the amounts as parameters and the model's identity as the version:
  the card's hash, `seiza_model::OUTPUT_VERSION`, the backend, the
  precision, the band scale and the ONNX Runtime version.
- **One step record.** `ProcessingStep` is a provider and its parameters;
  the provider decides the category. It is written as `{category,
  provider, tool, parameters}` and read from that or from the earlier
  `{tool, parameters}`, where the tool is the provider. `tool` is still
  written so a release from before providers reads a setup this release
  saved. A chain refuses two providers of one category.
- **One chain.** Ids, manifests, prefix caching and pruning are the ones
  RC-Astro steps had. A step's id still hashes the step as `{tool,
  parameters}` with the schema's version, so results cached before
  providers keep their ids.
- **One task kind.** `processing_step`, whose spec is `{category, provider}`
  beside the engine's payload. For an RC-Astro provider the payload is the
  spec an `rc_astro_step` always had.
- **Offers and needs.** A worker offers each provider with its schema in
  `Offers.steps`. A task needs a provider, licensed, at its version.
- **Older peers.** A worker from before providers sends no `steps`; the
  server reads its `rc_astro` tools as offers, and sends it an RC-Astro
  provider's step as `rc_astro_step`, with the same spec. A newer worker
  still lists its RC-Astro tools in `rc_astro` and leaves the new kind out
  of `work`, so a server from before providers reads its registration and
  sends it `rc_astro_step` tasks, which it runs. Tasks live in memory only,
  so none is stored across the change.
- **Placement.** One choice places every provider's steps. It is stored
  under the RC-Astro kind (`rc_astro` in the registry), as before.
- **One capabilities answer.** `GET /api/tools/processing` lists each
  provider's state, reason, remedy, version, schema and where it runs.
- **Run.** The model's engine reads `input.fits` with its holes as they
  are, runs in a `ComputePool`, and writes `processed.fits`.
- **Threads on this server.** The stretch or color job that waits for a
  step holds its leased workers while it waits, so the step runs on those:
  the job records them (`steps::hold_threads`, or its pool when it applies
  the step inside one) and the task's spec carries the count. Leasing again
  would be left one thread, since the job holds the budget. A run with no
  waiting job's count leases its own (`workers::set_local_compute`):
  `Interactive` for a person's run, `Viewed` otherwise. Seiza gives ONNX
  Runtime no thread count, so ONNX Runtime's own threads are outside the
  lease.
- **Automatic runs give way.** Seiza reports after each tile on the thread
  that runs the tiles in turn, so an automatic run waits there while a
  person's work runs (`workers::set_local_yield`). Seiza can stop a run but
  not resume one, so when a person's task needs this server's worker and
  automatic work has it, the board stops that work and queues it again
  without counting a failure (`Inner::preempt_automatic_work`); the
  person's task goes first.
- **Step rules test the category.** A rule such as "no star removal on the
  color channels together" asks a step's category, never a provider's key,
  on the server and in the controls.
- **Identities.** Wherever a value that holds steps is hashed, it is encoded
  with `steps::identity_json`, which writes each step as `{tool,
  parameters}`: color jobs, stretches and emission inputs keep the ids they
  had before providers.
- **The models' code is shared with PSF Studio.** The models through
  `seiza-model` (`SeizaEngine`), where their downloads are found
  (`Config`), what identifies a run (`Identity`) and a step's settings
  (`Settings`) are in `crates/shared/psf-studio-core/src/noise_model.rs`, behind
  that crate's `noise-model` feature. `remote_work::noise_model` re-exports
  them at the paths PSF Guard uses and keeps what is PSF Guard's: the
  worker task, its `ComputePool` and the downloads. PSF Studio runs the
  same engine in its own process through `ModelTool`, on a pool of its own
  threads, and reads the same `noise-model` folder, so a model PSF Guard
  downloaded runs in both. `Config::program` is the program its messages
  name.
- **One code path for both models.** `Model` is which model a step runs:
  `Noise` or `Sharpen`. `Engine::identity(model)` and `Engine::run` serve
  both, as do `Config::bundle(model)`, `install::download_model` and the
  worker task `SeizaModelEngine(model)`. An `Identity` with its `sharpen`
  card is a sharpen model's: its schema has the shares and the holds, with
  the card's defaults, and its version line has no band scale. A task
  carries `Settings`, written as `amounts` for the noise model, as before,
  and as `sharpen` for the sharpen model. The sharpen model's card has no
  hole guard, so the chain fills an image's holes before the step, as it
  does for an RC-Astro tool.
- **Downloads.** Neither side fetches anything by itself. The server's
  download is a tracked job (`server/noise_model.rs`) with a row in the job
  line; a worker's is `psf-guard-cli noise-model download` or the desktop
  app's button. Seiza verifies the model; PSF Guard verifies the ONNX
  Runtime archive against a SHA-256 in `noise_model/install.rs`. Each
  ONNX Runtime download unpacks to a folder of its own, and
  `onnxruntime.current` is switched to it by one rename, so a library a
  process has open is never deleted. The next download sweeps folders no
  longer in use and whatever a stopped download left. A drop guard removes
  a stopped download's archive and tells an unpack still running to discard
  its work. The desktop app reads the worker's install from disk and does
  not open the library: it shares a process with the app's server.
- **One library per process.** ONNX Runtime opens once, and Seiza keeps a
  failed open until the process ends. PSF Guard therefore finds the library
  file itself and calls Seiza only when the file exists, so installing ONNX
  Runtime needs no restart. Changing the path of one that has run does.

## RC-Astro license checks

A worker registers the rc-astro path it found (`Offers.rc_astro_path`), and
its tools' schemas already carry each tool's local license state, so
Settings › Workers shows both with no online check. `rc-astro license
--json` forces an online check, and RC-Astro asks hosts not to run it
routinely, so it runs only when a person clicks.

- **Runner and parser** (`remote_work/rc_astro.rs`): one run, a 60 second
  limit, no retries, and it can be stopped. A tool's local document gives
  the contract version first: below 5 the CLI has no such command and no
  online check is made; from 6 the run carries `--host psf-guard-<version>`
  as every other run does. The NDJSON is read tolerantly: unknown events,
  keys and tokens are passed over and each product's `message` is kept as
  given. A refusal gives its report and its error; offline gives the error
  alone. RC-Astro's own error (`error`) and PSF Guard's failure to get an
  answer (`failure`: could not start, no report, too slow, too old) are
  kept apart, and a CLI is called too old only when its contract version
  says so or it turns the command down itself. `seiza_stacking::RcAstroCli`
  cannot run a command of the caller's choosing, so the process is built
  here; the follow-up is a `license` method there.
- **A tracked job** (`crates/guard/workers/src/workers/license.rs`): `POST
  /api/tools/rc-astro/license-check` starts a check, of this server or of
  the worker whose session it is given, and returns at once. `GET
  …/license-check/{key}` gives its state and, once it ended, its report;
  `POST …/{key}/stop` stops it. Each check has one runner thread and a row
  in the job line that gives the computer and no result. A second start
  for the same computer while one runs returns the running check. This
  server's check holds the interactive guard.
- **Who may read it.** The report holds the RC-Astro account's address.
  All three routes are for accounts that may write, and a worker's check
  also needs database management, as the rest of Settings › Workers does.
- **A worker's check is a side request, not a task.** The worker asks
  `POST /api/workers/v1/sessions/{session}/side` on a connection of its
  own and answers at `…/side/{id}`. So a worker with every slot busy still
  answers, nothing it or this server runs is stopped or requeued for the
  check, and a failure is the worker's own message, at once. The request
  is kept for the worker's token and name: a worker that registers again
  while a check waits still gets it. A worker that does not answer in 90
  seconds ends the check with a message that gives the time and what to
  try.
- **Older peers.** A worker offers `license_check`; one from before the
  check lacks the field, is never asked, and its row gives the command to
  run there. A server from before side requests answers the worker's
  request `404`, and the worker stops asking.
- **At the worker:** `psf-guard-cli rc-astro license` prints the report,
  and exits 0 for a report with no error, 77 when RC-Astro reported an
  error, and 1 when rc-astro gave no answer.

## Desktop worker

`psf-guard worker --tray` runs the desktop app's worker: a second process of
the app's binary, a Tauri app with a tray icon and no window
(`src/desktop/worker_tray.rs`), so the worker keeps running when the app's window
closes. On macOS it is an accessory app, with no Dock icon. It reuses the
app's Tauri context (`desktop::app::context`), which embeds the frontend once,
and registers no plugins.

- **Settings.** `WorkerSettings` (`worker/settings.rs`) is the
  worker's arguments as a file, `worker.json` in the user's local settings
  folder, written with mode 0600 on Unix. `--config FILE` runs a worker
  from it. The desktop app never returns the token to the page; a blank
  token on save keeps the saved one.
- **Status and controls.** `WorkerControl` (`worker/control.rs`)
  keeps the worker's status (connection, running tasks and their progress,
  the latest problem) and its pause and quit. A paused slot claims no new
  task; running tasks finish, and a claim already waiting at the server can
  still bring one task. A failed claim marks the worker as connecting, with
  the error, until a claim succeeds.
- **Control port.** The tray serves `GET /status` and `POST /pause`,
  `/resume` and `/quit` on a localhost port, behind a random secret in the
  `x-psf-worker-control` header, on a thread of its own. The port, the
  secret and the process id go in `<settings stem>-control.json` beside the
  settings, mode 0600. The port outlives the worker, so the app can show why
  a worker stopped. A second `--tray` start that finds a worker answering
  there exits.
- **Ending.** Clicking **Quit worker** or calling `/quit` closes the tray
  after the worker leaves the server, or after 35 seconds. The control file
  is removed first. If a worker stops after a failure, its tray stays open
  so the app can show the reason. **Start worker** closes that stopped tray
  before starting a new worker.
- **Opening the app.** The tray's process runs the app's executable, so
  macOS counts it as the running PSF Guard and sends it the reopen request
  when the app is opened from the Dock or the Finder. The tray answers that,
  and **Open PSF Guard**, by starting the executable with no arguments. The
  main app registers `tauri-plugin-single-instance` first, so a launch while
  its window is open brings that window forward and exits. It loads the
  registry and starts the desktop server in `setup`, after that check.
- **Desktop app.** `src/desktop/worker.rs` has the commands behind
  **Settings › Performance › Workers › Worker on this computer**. They read and save settings,
  start the tray process, and pause, resume and stop it through the control port.
- **Windows service** (`worker/service.rs`). Service startup uses
  copies that unprivileged processes cannot modify. `worker-service install`
  copies the executable to `%ProgramFiles%\PSF Guard Worker\psf-guard-worker.exe`
  and settings to `%ProgramData%\PSF Guard Worker\worker.json`. It sets
  `work_dir` to the service's own `tasks` folder. The service runs as the
  account running `install` (or `--account NAME`), because rc-astro keeps
  licenses per Windows account and network shares need a user. Install
  decides the account work with a pure `plan`, tested on every platform. It
  grants `SeServiceLogonRight` when the account lacks it, and checks the
  password with a service logon before it stops the old service. Before
  changing anything it writes `account.json`: every SID an install granted
  the right to, and the previous account still to clean up. A retry after a
  failure finishes that clean-up, and each install takes back rights it
  granted to accounts the service no longer uses. Reinstalling over the same
  account keeps the stored password; a logon failure at start asks for the
  new one, and `--new-password` asks up front. `--virtual-account` keeps the
  older `NT SERVICE\PSFGuardWorker`; moving to it first sets LocalService
  with an empty password, since Windows otherwise keeps the user's stored
  password. `SetNamedSecurityInfoW` replaces the data folder's whole DACL,
  protected, with SYSTEM, Administrators and the service account's SID, so
  no earlier or hand-added entry survives. Settings and task files inherit
  the folder's permissions; reinstalling repairs permissions left by earlier
  installs.
  Running install again stops the service, updates its copies and
  configuration, and restarts it. Installation and removal wait for the
  stopped service's process to exit before replacing or deleting its
  executable. Startup is automatic and delayed. During preshutdown, Windows
  allows up to 60 seconds for the worker to disconnect; the service reports
  `StopPending` with an increasing checkpoint every five seconds.
  A failed run logs its reason and exits with a service-specific code;
  Windows restarts it after 30 seconds. `worker-service uninstall` stops
  and removes the service, then deletes its executable, settings, task files
  and logs, the virtual account's profile, and a logon right install gave. The desktop app disables **Start worker** until the service
  stops. A Windows service state does not prove a connection to the
  processing server, so the UI reports it separately.
- **Start worker at login** (`worker/login.rs`): a LaunchAgent with
  `RunAtLoad` on macOS, and a value under
  `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` on Windows. Both
  run `psf-guard worker --tray --config <settings>`.
- **Windows console windows.** The tray reads the host name without starting
  `hostname`, and Seiza starts rc-astro with `CREATE_NO_WINDOW` (from
  `seiza-stacking` 0.51.2), so a worker without a console opens no console
  windows.

## Stack channels

Each channel of a stack build can be a task (`stack_channel`). The build's
own work splits where the catalog stops:

- **This server prepares the channel** in `mono_build::run_group`, as it
  does for itself: the reference (`choose_references`), the calibration plan
  and its masters, the resume decision, and the orientation, including the
  reference's plate solve for a north-up stack.
- **The integration** (`stack_preview::integrate`) is the same code on
  either machine: it opens or resumes the live stack, swaps each session's
  masters, pushes the frames, checkpoints, measures the SNR curve, runs the
  final pass, orients and writes the FITS. It reads neither the catalog nor
  the build record, and reports through `ChannelEvents`.
- **On a worker** (`stack_preview::remote_channel`), the spec carries the
  group with its frames named by input, each session's masters as a
  `MasterRecipe` (the bias, dark and flat files and how they combine, or a
  flat with a fitted pedestal), the checkpoint's ledger, the method, the GPU
  setting and the orientation. The worker loads the masters from their
  files, so they match this server's, and reopens the checkpoint context.
- **Events.** Each `ChannelEvents` call becomes an event in a progress
  report, numbered over the task; the server skips numbers it already has,
  and the worker keeps each event until the server acknowledges it. The
  worker reports every two seconds while it runs, and sends every event
  before it completes, so the card is filled before the result arrives.
- **Running image.** The worker renders the running image on this
  server's cadence (`live::Cadence`, about every five seconds, with batches
  sized to keep it). It sends the newest PNG once the server has
  acknowledged every event reported before the image was rendered, so the
  card never shows an image ahead of its frames; the last one goes after
  the final events. The board keeps only the newest per task, in memory,
  cleared on requeue; the waiting build reads it after the events and
  writes it where this server writes its own running image. A restarted
  stack (a requeue or a fallback) clears the card's image. A failed send is
  not retried, and the image does not renew the lease.
- **Outputs.** `stack.fits`, `clipped.fits`, and the checkpoint's context
  and manifest. The server moves them into place and renders the previews.
  The frame decisions keep this server's file fingerprints; the worker
  checks its own copies (`PreparedFrame::read_fingerprint`) in the final
  pass.
- **Needs.** A worker that takes stack builds on this server's PSF Guard
  release and Seiza stacking output version: the method and the final pass
  are PSF Guard's, and the version is part of a stack's identity.
- **Resources.** The worker gives a channel its share of its cores and
  free memory, one per slot, and keeps the final pass's copies of the frames
  in its work folder. This server's GPU setting applies on the worker. The
  worker plans memory with the default processing memory budget, not this
  server's **Settings › Performance › CPU & memory › Processing memory**, so a mosaic
  canvas that fits here can be too large for a worker.
- **Placement.** `remote_workers.stack` in the registry, this server only by
  default. This server stacks its own channels in process rather than
  through its worker; under workers first, it stacks the channel when no
  worker can take it. It releases its
  CPU lease while a worker stacks, and leases again for the previews.
- **Stop.** A stop on the build asks the worker to finish
  (`ProgressReply::finish`): the integration stops at its next frame and
  checkpoints, and the worker completes the task with the checkpoint, so the
  next build continues from it. The server waits until two minutes after
  the worker's last report or upload. A worker asked to finish before it
  began drops the task, and the server keeps its checkpoint. A stopped task
  goes to no new worker, and a requeued task's events start again from 0.
- **Failure.** Under workers first, a channel a worker fails is stacked on
  this server. A failure's `cause` is `inputs` when the task's inputs
  decide it, so every machine would fail it the same way; this server
  then neither runs the task itself nor stacks the channel. Any other
  cause, and a failure from a worker older than the field, is `other`.
- **Mosaics** go to workers too. The spec carries each frame's panel
  target and the group's panels. The worker writes the panel references
  to its work folder, plans the canvas, and writes the stack on that
  canvas (`Orientation::MosaicCanvas`). Planning checks each reference
  against the fingerprint of the worker's own copy (`read_fingerprint`),
  as the final pass does, because `source_fingerprint` includes this
  server's path and never matches a worker's copy. A mosaic writes no
  checkpoint, and this server leaves its checkpoint for that target and
  filter unchanged.
- **Mosaic failures.** This server checks the panels
  (`mosaic::panel_references`) before it sends a mosaic, and does not
  fall back on a mosaic that joined from too few panels
  (`ChannelError::IncompleteMosaic`, sent with the `inputs` cause), which
  its frames decide. Other failures fall back as for any channel.
- **Changed frames.** When a task completes, this server checks each
  frame's fingerprint again, so a frame replaced here while the worker
  stacked its copy fails the channel.
- A test stacks a synthetic four-panel mosaic here and on a worker, in both
  file modes, and checks that the pixels match bit for bit and that this
  server's checkpoint is left in place.

A test stacks one synthetic channel on this server and on a real worker,
over HTTP in both file modes, and checks the pixels match bit for bit on
one machine. A worker's GPU can make its passes differ slightly from a
CPU's, as on this server.
