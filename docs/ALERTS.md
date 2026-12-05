# Night alerts

PSF Guard can send a short message to your phone or a chat while your rigs
image:

- **Frames turning bad**: the newest frames of a target and filter all fail
  screening, so you can check the sky or the rig before more of the night is
  lost.
- **Goal reached**: every exposure plan of a target has the accepted frames
  it asks for.

Every alert is off until you turn it on. Only an editor can see or change the
alerts settings.

## Set up alerts

1. Open **Settings → Exports & integrations → Alerts**.
2. Under **Alerts**, turn on **Frames turning bad**, **Goal reached**, or
   both. For **Frames turning bad**, set **Bad frames in a row**: how many of
   the newest frames must fail before PSF Guard sends a message. The default
   is 3; you can choose 2 to 20.
3. Under **Destinations**, click **Add destination**. Choose a **Service**,
   enter its **Address**, and give the destination a **Name**.
4. Click **Send test**. The result appears beside the button: **Test message
   sent** with the HTTP status, or **Not sent** with the reason.
5. Optional: under **Links**, enter the **Server address** your phone opens
   PSF Guard at, such as `https://guard.example.net`. Each message then
   links to the target's page. PSF Guard cannot know which address your
   phone uses, so messages carry no link until you enter one.
6. Click **Save**. PSF Guard starts checking every database.

**Send test** uses the destination as the form shows it, so you can test
before you save. Clear **Send to this destination** to keep a destination
without sending to it. **Remove** deletes it when you save.

## Destinations

| Service | Address | Access token |
|---|---|---|
| **ntfy** | A topic on `ntfy.sh` or your own ntfy server, such as `https://ntfy.sh/my-observatory`. Subscribe to the same topic in the ntfy app on your phone. | Optional, for a topic that requires one. |
| **Discord** | A channel webhook. In Discord, open the channel's settings, then **Integrations → Webhooks**. | None: the address is the secret. |
| **Slack** | An incoming webhook of a Slack app in your workspace. | None: the address is the secret. |
| **Webhook** | Any address that accepts a JSON `POST`, for your own automation. | Optional, sent as `Authorization: Bearer`. |

Anyone who knows an ntfy topic's name can read its messages. Choose a topic
name that is hard to guess, or use a topic that requires a token.

A local ntfy server may use `http://`. Discord and Slack addresses start with
`https://`.

A webhook receives:

```json
{
  "event": "frames_turning_bad",
  "title": "M31: Ha frames are failing",
  "message": "The last 3 Ha frames of M31 (Autumn) failed screening. Main reason: Likely clouds. The newest was captured 4 minutes ago.",
  "database": "Observatory",
  "target": "M31",
  "filter": "Ha",
  "link": "https://guard.example.net/#/sequence?db=observatory&project=1&target=2",
  "at": "2026-12-05T06:00:00Z"
}
```

`event` is `frames_turning_bad`, `goal_reached` or `test`. `target`, `filter`
and `link` are left out when they do not apply.

## When PSF Guard sends a message

PSF Guard checks a database:

- about three minutes after frames arrive by sync, remote upload, peer pull
  or import;
- after the quality analysis of new frames finishes;
- every five minutes, for frames N.I.N.A. writes straight into a Target
  Scheduler database. A check runs only when the catalog changed.

### Frames turning bad

A frame fails screening when the Sequence page's **Recommended** or
**Clouded** selection would pick it: it has a reject reason, or likely
clouds, a possible obstruction or no stars were detected. A frame rejected in
the catalog, for example by Target Scheduler's grader, also counts. PSF Guard
scores frames with the server's scoring defaults
(**Settings → Review → Grading & display**), as automatic stacks do. A frame
whose measurements have not been taken yet is not counted as bad.

PSF Guard sends one message when the newest frames of a target and filter
all fail, as many as **Bad frames in a row**, and the newest was captured in
the last two hours. Importing an old night therefore sends nothing. The
message gives the reason most of the frames share.

When no destination accepts a message, PSF Guard tries again at the next
five-minute check.

A night of cloud sends one message, not one per frame. The same target and
filter send again when:

- a frame passes and then enough frames fail again; or
- six hours have passed and newer frames still fail.

### Goal reached

A target reaches its goal when every enabled exposure plan that asks for
frames has at least as many accepted frames as it asks for. PSF Guard sends
one message when a target reaches its goal. A target that drops below its
goal, for example when you raise a plan or reject frames, sends again when it
reaches the goal again.

When you turn the alert on, PSF Guard records which targets have reached
their goal already and sends nothing for them. It also starts over after a
day without a check, such as a server that was stopped, so it does not
announce every target completed meanwhile.

## Troubleshooting

- **No messages arrive.** Click **Send test**. When the test is not sent,
  the result explains why: no answer, no connection, or the HTTP status the
  service answered with. Check that at least one alert and one destination
  are on, and that you saved.
- **Not sent: Discord answered 404 Not Found.** The webhook was deleted.
  Create a new one and paste its address.
- **The server cannot save alerts settings.** The Alerts page shows this for
  a server started without a registry file. Start it with one
  (`--registry`), as the desktop app does.

PSF Guard keeps what it sent for each database in `alerts-state.json` in that
database's cache folder. If you delete the file, the next check records the
goals again without sending anything, and may repeat a message for frames
that are still failing.

Design: [Night alerts](design/night-alerts.md).
