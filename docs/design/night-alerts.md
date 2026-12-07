# Night alerts

PSF Guard sends a short message to a phone or a chat when something during
the night needs a person: the frames of a target turn bad, or a target
reaches its goal. It can also report when a night's frames have been
stacked. Every alert is off until someone turns it on. The user
guide is [Alerts](../ALERTS.md).

## What a person gets

- **Frames turning bad.** The newest frames of one target and filter all
  fail screening: a reject reason, or likely clouds, an obstruction or no
  stars. The message gives the target, the filter, how many frames in a
  row, the main reason, and when the newest was captured. A person can then
  decide to check the sky or the rig before more of the night is lost.
- **Goal reached.** Every exposure plan of a target has as many accepted
  frames as it asks for. The message gives the target, its project and each
  plan's count.
- **Stacks refreshed.** A night's frames have been stacked. The message
  gives each filter's integration time and what the night added, for one
  target or as a summary of the database.
- **A test message**, from the Settings page, to check that a destination
  works.

The messages go to destinations a person adds under **Settings → Exports &
integrations → Alerts**:

| Destination | What PSF Guard sends |
|---|---|
| ntfy | ntfy's JSON form, posted to the server's root: `topic` (the address's last path segment), `title`, `message`, `tags`, `priority` and, when the server address is set, `click`. ntfy's headers carry only ASCII, and target names often hold other characters. An optional access token is sent as `Authorization: Bearer`. |
| Discord | `{"content": …}` to a channel webhook. |
| Slack | `{"text": …}` to an incoming webhook. |
| Webhook | JSON: `event`, `title`, `message`, `database`, `target`, `filter`, `link` and `at`, for a person's own automation. |

## When PSF Guard checks

Alerts read what PSF Guard already measures. Nothing new is computed for
them.

- **Frames arrive** in a database by plugin sync, peer pull, remote upload or
  auto-import. PSF Guard already notes each arrival
  (`quality_arrival::note_arrival`). The alerts job of that database waits
  for arrivals to settle for three minutes, then checks.
- **The quality analysis of a database finishes** (`quality_scans`,
  `AnalysisDone`). New measurements can turn frames bad, so the job checks
  again.
- **Every five minutes** while an alert is on, and as soon as a database is
  added to a running server. N.I.N.A. writes frames
  straight into a Target Scheduler database that PSF Guard opens, and
  nothing tells PSF Guard. The look reads a cheap summary of the catalog
  (frame count, newest id and capture time, the sum of grades, and the
  plans' counts) and checks only when it changed.

A check after arrival and another after the analysis may both run. The
job's memory keeps the second from sending the same alert again.

Each database has one alerts job (`CatalogJobs<Alerts>`), on the pattern of
the arrival analysis. The job reads the catalog read-only, scores what it
needs, and sends the messages on its runner thread. It writes nothing to the
catalog. It yields to interactive work before it reads. While no alert and
destination are on, no job runs and arrivals start nothing.

### Frames turning bad

1. Take the targets with a light frame captured in the last 12 hours.
2. Score every frame of those targets with the server's scoring defaults
   (`stack_preview::score_with_defaults`), as the automatic stacks do. The
   scores therefore match the Sequence page with default settings. A frame
   is judged against the rest of its target, so the whole target is scored.
3. A frame is bad when the Sequence page's **Recommended** or **Clouded**
   selection would pick it: it has a reject reason (`regrade_reason`), or
   its category is likely clouds, possible obstruction or no stars detected.
   A frame graded Rejected is bad too, with its `rejectreason`: Target
   Scheduler's grader rejects frames as they are captured. A frame without
   measurements has no reject reason, so missing evidence is never bad.
4. For each filter, take the frames newest first. When the newest *N* are
   all bad and the newest was captured in the last two hours, the target
   and filter are turning bad. *N* is a setting, 3 by default, from 2 to 20.
5. Send one alert. The job remembers the capture time of the newest frame it
   reported. A streak that began after that frame had a passing frame
   before it, so it alerts. A streak that began at or before it is the same
   streak, and alerts again only after six hours and only for newer frames.
   A night of cloud therefore sends one message, not one per frame.

The two-hour limit keeps an import of an old night from sending alerts.

### Goal reached

A target's goal is its exposure plans: each plan with `desired > 0` needs
`accepted >= desired`. PSF Guard keeps `accepted` in step with grades
(`db::reconcile_accepted_counts`), and Target Scheduler's own grader updates
it as frames are captured.

A plan Target Scheduler marks disabled (`enabled = 0`, a column later
schemas added and the check probes for) asks for nothing.

The alerts job keeps, for each database, the targets it has seen complete.
The first check of a database records every target without sending
anything, so turning the alert on does not announce targets finished long
ago. After that, a target that becomes complete sends one alert. A target
that drops below its goal (a plan raised, frames rejected) and is completed
again alerts again. Memory older than a day, such as after a server was
stopped, starts a new baseline, and turning the alert off forgets it.

### Stacks refreshed

`alerts::stacks` reads what automatic refresh already wrote: each project's
`latest-project-N.json` stack index (`stack_preview::finished_target_stacks`).
It sums the `total_exposure_seconds` of each target's Ready channels by
filter, and leaves mosaics out. Nothing is stacked or rendered for the alert.

Stacks finish after the last frame arrives, so this check runs at every
five-minute look, even when the catalog did not change. It reads only the
indexes written since the last look, by file time, so a look reads nothing
on a night without stacking.

The memory keeps, for each target, the integration time of each filter as
last announced and as last read. A target whose stacks grew waits until it
is settled:

- **One per target**: no refresh is scheduled for its project or the whole
  database (`AutomaticStackRefresh::scheduled`), no stack job of the project
  is queued or running (`StackPreviewManager::active`), and the target's
  newest frame is at least 90 minutes old.
- **One summary per database**: the same for every project, and the
  database's newest frame is at least 90 minutes old.

A target, or the summary, is announced at most once in 12 hours. The first
check records every target's stacks without sending anything. Growth from
frames captured more than 36 hours ago, such as an import, is recorded
without a message, and so is a shrink.

A message to Chatstronomy carries a picture: the target's newest finished
color preview (`color::target_color_picture`), or else the card preview of
its filter with the most integration time. A summary uses the target that
gained the most, and carries a profile only when every target in it shares
one.

### Tonight's plan

This alert is about a rig, not a database, and it runs on a clock, so it
does not use the database jobs. A timer
(`director::night_plans::tonights_plan`) looks every five minutes while the
alert and a destination are on:

1. It reads each rig's dusk from a one-night summary of the night plans,
   computed as automatic work and kept by the night plans' own cache.
2. For each rig between `minutes_before_dusk` before dusk and dusk, whose
   night has not been sent, it asks the night plans for that night's
   schedule, for those rigs only.
3. It sends one message for each rig and records the night in
   `alerts-tonights-plan.json` in the rig database's cache folder.

Between looks the timer remembers when the next message is due and reads
nothing until then, or for an hour, so a quiet day costs one summary an
hour. A rig that owes no frames is recorded without a message. A message no
destination accepted is not recorded, and the next look sends it again until
dusk.

Times in the message use the site's IANA time zone (`jiff`), or UTC without
one. The alert's `profile_id` is the profile the rig's database plans, so
Chatstronomy posts in that telescope's channels. The Hub lists the alert
kinds it accepts; PSF Guard sends this alert, and any later one the Hub does
not list, as the Hub's general kind `message` (`chatstronomy::hub_kind`).

## Settings and stored state

The settings are one block in the database registry, `alerts`, beside the
export and storage settings:

```json
{
  "destinations": [
    {"id": "…", "name": "Phone", "kind": "ntfy",
     "url": "https://ntfy.sh/my-observatory", "token": null, "on": true}
  ],
  "frames_turning_bad": {"on": true, "frames": 3},
  "goal_reached": {"on": false},
  "stacks_refreshed": {"on": true, "send": "each_target"},
  "tonights_plan": {"on": true, "minutes_before_dusk": 60},
  "server_address": "https://guard.example.net"
}
```

`server_address` is optional. When it is set, a message links to the
target's Sequence page, or its Images page for a goal. PSF Guard cannot
know the address a phone reaches it at, so it never guesses one.

`alerts::configure` reads the block at startup and after each save, as the
scoring defaults do. Saving refuses an address that is not `http` or
`https`, and a Discord or Slack address that is not `https`.

An alert that no destination accepted is taken out of the memory again, and
the next look checks even if the catalog did not change, so the alert is
tried every five minutes until a destination takes it, the frames are no
longer fresh, or the goal memory starts over.

What the job remembers (the targets seen complete, and the last bad-frames
alert of each target and filter) is kept in `alerts-state.json` in the
database's cache folder, so only that database's runner writes it. It is
written to a partial file and renamed. If the file is lost, the next check
records the goals again without sending, and may repeat one bad-frames
alert for frames still failing.

## Chatstronomy

A `chatstronomy` destination posts through the Chatstronomy Hub, which
already posts each N.I.N.A. rig's updates in Discord. PSF Guard pairs with
the Hub as a `psf_guard` device: `POST /api/settings/alerts/pair` sends the
one-time code to the Hub's `/v1/devices/pair` with an installation UUID, and
stores the returned credential in the destination's `pairing` in the
registry. The pairing is never sent to the browser: `GET` lists only the
paired destination ids, and `PUT` keeps the stored pairing for a destination
with the same id, kind and Hub address, ignoring any the browser sends.
Pairing needs the destination saved first, so the stored pairing always
belongs to a stored destination.

Each alert goes to the Hub's `/v1/devices/alerts` with the credential, the
installation ID and the N.I.N.A. profile of the rig: the newest bad frame's
`acquiredimage.profileId`, or the project's `profileId` for a goal. The Hub
posts in the channels of the owner's telescope paired from that profile, in
the servers PSF Guard is attached to, and otherwise in PSF Guard's own
channels. The alert's ID is a UUID v5 of its content, so an unchanged alert
sent again posts once. A bad-frames alert carries the newest frame's cached
screen preview as a JPEG of at most 512 KiB; the job never renders one. The
Hub's side is described in Chatstronomy's `docs/DEVICE_PROTOCOL.md`.

## Access

Only an editor reads or changes the alerts settings, because a destination's
URL or token lets anyone who holds it post to that channel: `requires_write`
treats every method on `/settings/alerts`, including `/pair`, as a write. A viewer does not see
the page. The server sends messages only to the destinations an editor
entered, and the **Send test** result shows only whether the destination
accepted the message and its HTTP status, never the body of the reply.

## Later

These need more than PSF Guard knows about every rig today, and are left for
later:

- **Frames stopped arriving.** A rig that sent frames and then went quiet
  during the dark hours. This needs each rig's dark hours, which only rigs
  with a Director site have. Without them, every dawn would raise a false
  alert.
- **A poor night ahead.** Director's site forecasts already score each
  night's clear dark hours (`director::night_plans`). An alert a few hours
  before dusk could say that a rig's night is mostly cloudy.
- **Email**, which needs SMTP settings and credentials.
- **Quiet hours** and per-database choices.
