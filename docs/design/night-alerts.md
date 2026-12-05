# Night alerts

PSF Guard sends a short message to a phone or a chat when something during
the night needs a person: the frames of a target turn bad, or a target
reaches its goal. Every alert is off until someone turns it on. The user
guide is [Alerts](../ALERTS.md).

## What a person gets

- **Frames turning bad.** The newest frames of one target and filter all
  fail screening: likely clouds, soft stars, focus drift, tracking or no
  stars. The message names the target, the filter, how many frames in a row,
  the main reason, and when they were captured. A person can then decide to
  check the sky or the rig before more of the night is lost.
- **Goal reached.** Every exposure plan of a target has as many accepted
  frames as it asks for. The message names the target and its project.
- **A test message**, from the Settings page, to check that a destination
  works.

The messages go to destinations a person adds under **Settings → Exports &
integrations → Alerts**:

| Destination | What PSF Guard sends |
|---|---|
| ntfy | The message as the body, with `Title`, `Tags`, `Priority` and, when the server address is set, `Click`. An optional access token is sent as `Authorization: Bearer`. |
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
  `AnalysisDone`). A database with **Analyze new frames as they arrive**
  scores new frames on fresh measurements only after this analysis, so for
  such a database the alerts job checks after the analysis and skips the
  check after arrival.

Each database has one alerts job (`CatalogJobs<Alerts>`), on the pattern of
the arrival analysis. The job reads the catalog read-only, scores what it
needs, and sends the messages on its runner thread. It writes nothing to the
catalog.

### Frames turning bad

1. Take the targets with a light frame captured in the last 12 hours.
2. Score each target's frames with the server's scoring defaults
   (`stack_preview::build_set::quality_results`), as the automatic stacks
   do. The scores therefore match the Sequence page with default settings.
3. For each filter, take the newest frames in capture order. When the newest
   *N* frames each have a reject reason (`regrade_reason`), and the newest
   was captured in the last two hours, the target and filter are turning
   bad. *N* is a setting, 3 by default, from 2 to 20.
4. Send one alert. The same target and filter alert again only after a
   frame that passes screening arrives, or after six hours. A night of
   cloud therefore sends one message, not one per frame.

The two-hour limit keeps an import of an old night from sending alerts.

### Goal reached

A target's goal is its exposure plans: each plan with `desired > 0` needs
`accepted >= desired`. PSF Guard keeps `accepted` in step with grades
(`db::reconcile_accepted_counts`), and Target Scheduler's own grader updates
it as frames are captured.

The alerts job keeps, for each database, the targets it has seen complete.
The first check of a database records every target without sending
anything, so turning the alert on does not announce targets finished long
ago. After that, a target that becomes complete sends one alert. A target
that drops below its goal (a plan raised, frames rejected) and is completed
again alerts again.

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
  "server_address": "https://guard.example.net"
}
```

`server_address` is optional. When it is set, a message links to the
target's Sequence page, or its Library page for a goal. PSF Guard cannot
know the address a phone reaches it at, so it never guesses one.

What the job remembers (the targets seen complete, and the last bad-frames
alert of each target and filter) is kept in `alerts-state.json` in the
server's cache folder. It is written to a temporary file and renamed. If the
file is lost, the next check of each database starts a new baseline, so
nothing is announced twice.

## Access

Only an editor reads or changes the alerts settings, because a destination's
URL or token lets anyone who holds it post to that channel. A viewer does not
see the page. The server sends messages only to the destinations an editor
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
