import { useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { apiClient } from '../../api/client';
import type {
  AlertDelivery,
  AlertDestination,
  AlertDestinationKind,
  AlertSettings as Settings,
  AlertStacksMessages,
} from '../../api/alertTypes';
import UnsavedMark from '../shared/UnsavedMark';
import './AlertSettings.css';

const HUB = 'https://hub.chatstronomy.com';

const KINDS: { kind: AlertDestinationKind; label: string; placeholder: string; help: string }[] = [
  {
    kind: 'ntfy',
    label: 'ntfy',
    placeholder: 'https://ntfy.sh/my-observatory',
    help: 'The topic’s address on ntfy.sh or your own ntfy server. Subscribe to the same topic in the ntfy app on your phone.',
  },
  {
    kind: 'discord',
    label: 'Discord',
    placeholder: 'https://discord.com/api/webhooks/…',
    help: 'A channel webhook: in Discord, open the channel’s settings, then Integrations › Webhooks.',
  },
  {
    kind: 'slack',
    label: 'Slack',
    placeholder: 'https://hooks.slack.com/services/…',
    help: 'An incoming webhook of a Slack app in your workspace.',
  },
  {
    kind: 'webhook',
    label: 'Webhook',
    placeholder: 'https://example.net/psf-guard',
    help: 'PSF Guard posts JSON with the event, title, message, database, target, filter, link and time.',
  },
  {
    kind: 'chatstronomy',
    label: 'Chatstronomy',
    placeholder: HUB,
    help: 'The Chatstronomy Hub posts each alert in the Discord channels of the telescope that took the frames. Alerts about other rigs go to the channels you pick for PSF Guard on the Hub.',
  },
];

const kindOf = (kind: AlertDestinationKind) => KINDS.find((entry) => entry.kind === kind)!;
const takesToken = (kind: AlertDestinationKind) => kind === 'ntfy' || kind === 'webhook';

function newId(): string {
  return `destination-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`;
}

function describeDelivery(delivery: AlertDelivery): string {
  if (delivery.sent) return `Test message sent (HTTP ${delivery.status}).`;
  return `Not sent: ${delivery.error ?? 'the destination did not accept it'}.`;
}

/**
 * Settings › Alerts: where night alerts go, and which are on. Server-wide,
 * stored in the registry. Only an editor sees this page: a destination's
 * address or token lets anyone who has it post to that channel.
 */
export default function AlertSettings() {
  const queryClient = useQueryClient();
  const loaded = useQuery({
    queryKey: ['alert-settings'],
    queryFn: apiClient.getAlertSettings,
  });
  // Null shows the server's settings; an edit keeps the form until Save.
  const [draft, setDraft] = useState<Settings | null>(null);
  const [tests, setTests] = useState<Record<string, string>>({});
  const [codes, setCodes] = useState<Record<string, string>>({});
  const [pairings, setPairings] = useState<Record<string, string>>({});

  const save = useMutation({
    mutationFn: (settings: Settings) => apiClient.updateAlertSettings(settings),
    onSuccess: (updated) => {
      queryClient.setQueryData(['alert-settings'], updated);
      setDraft(null);
    },
  });
  const test = useMutation({
    mutationFn: ({ destination, address }: { destination: AlertDestination; address: string | null }) =>
      apiClient.sendTestAlert(destination, address),
    onMutate: ({ destination }) => setTests((all) => ({ ...all, [destination.id]: 'Sending…' })),
    onSuccess: (delivery, { destination }) =>
      setTests((all) => ({ ...all, [destination.id]: describeDelivery(delivery) })),
    onError: (error, { destination }) =>
      setTests((all) => ({ ...all, [destination.id]: `Not sent: ${(error as Error).message}` })),
  });

  const pair = useMutation({
    mutationFn: ({ id, code }: { id: string; code: string }) =>
      apiClient.pairAlertDestination(id, code.trim()),
    onMutate: ({ id }) => setPairings((all) => ({ ...all, [id]: 'Pairing…' })),
    onSuccess: (updated, { id }) => {
      queryClient.setQueryData(['alert-settings'], updated);
      setCodes((all) => ({ ...all, [id]: '' }));
      setPairings((all) => ({ ...all, [id]: 'Paired. Send test to check where alerts appear.' }));
    },
    onError: (error, { id }) =>
      setPairings((all) => ({ ...all, [id]: `Not paired: ${(error as Error).message}` })),
  });

  if (loaded.isLoading) return null;
  if (loaded.isError) {
    return (
      <div className="alert-settings">
        <h3>Alerts</h3>
        <p className="muted">Could not load alerts settings.</p>
      </div>
    );
  }
  const {
    settings: saved,
    can_save,
    min_bad_frames,
    max_bad_frames,
    max_minutes_before_dusk,
    paired,
  } = loaded.data!;
  const settings = draft ?? saved;
  const changed = draft !== null && JSON.stringify(draft) !== JSON.stringify(saved);
  const edit = (change: (current: Settings) => Settings) => setDraft(change(settings));
  const editDestination = (id: string, change: Partial<AlertDestination>) => {
    // A test result describes the destination as it was tested.
    setTests((all) => Object.fromEntries(Object.entries(all).filter(([key]) => key !== id)));
    edit((current) => ({
      ...current,
      destinations: current.destinations.map((destination) =>
        destination.id === id ? { ...destination, ...change } : destination
      ),
    }));
  };
  const anyAlert =
    settings.frames_turning_bad.on ||
    settings.goal_reached.on ||
    settings.stacks_refreshed.on ||
    settings.tonights_plan.on;
  const anyDestination = settings.destinations.some((destination) => destination.on);
  const address = settings.server_address?.trim() || null;

  return (
    <div className="alert-settings">
      <UnsavedMark label="Alerts settings" dirty={changed} />
      <h3>Alerts</h3>
      <p className="review-preferences-note">
        PSF Guard sends a short message to your phone or a chat when something during the night
        needs you, when the night’s stacks are ready, or before dusk with each rig’s plan for the
        night. It checks each database after frames arrive, after the quality analysis, and every
        five minutes while an alert is on.
      </p>
      {!can_save && (
        <p className="muted" role="status">
          This server was started without a registry file, so it cannot save alerts settings.
        </p>
      )}
      {can_save && !changed && (!anyAlert || !anyDestination) && (
        <p className="muted" role="status">
          {!anyAlert && !anyDestination
            ? 'Turn on an alert and add a destination to receive messages.'
            : !anyAlert
              ? 'Turn on an alert to receive messages.'
              : 'Add a destination, or turn one on, to receive messages.'}
        </p>
      )}

      <fieldset className="calibration-settings-group" disabled={!can_save || save.isPending}>
        <legend>Alerts</legend>
        <label className="review-preference">
          <input
            type="checkbox"
            checked={settings.frames_turning_bad.on}
            onChange={(event) =>
              edit((current) => ({
                ...current,
                frames_turning_bad: { ...current.frames_turning_bad, on: event.target.checked },
              }))
            }
          />
          <span>
            Frames turning bad
            <small>
              Send a message when the newest frames of a target and filter all fail screening:
              they have a reject reason, or show clouds, an obstruction or no stars, as the
              Sequence page’s Recommended and Clouded selections pick them. Frames rejected by
              Target Scheduler’s grader count too. Frames are scored with the server’s scoring
              defaults. The same target and filter send again after a frame passes, or after six
              hours of new bad frames.
            </small>
          </span>
        </label>
        <label className="review-preference alert-frames">
          <span>
            Bad frames in a row
            <small>
              How many of the newest frames must fail before PSF Guard sends a message. The
              newest must have been captured in the last two hours, so importing an old night
              sends nothing.
            </small>
          </span>
          <input
            type="number"
            min={min_bad_frames}
            max={max_bad_frames}
            value={settings.frames_turning_bad.frames}
            disabled={!settings.frames_turning_bad.on}
            aria-label="Bad frames in a row"
            onChange={(event) => {
              const frames = Number(event.target.value);
              if (!Number.isFinite(frames)) return;
              edit((current) => ({
                ...current,
                frames_turning_bad: { ...current.frames_turning_bad, frames },
              }));
            }}
          />
        </label>
        <label className="review-preference">
          <input
            type="checkbox"
            checked={settings.goal_reached.on}
            onChange={(event) =>
              edit((current) => ({ ...current, goal_reached: { on: event.target.checked } }))
            }
          />
          <span>
            Goal reached
            <small>
              Send a message when every exposure plan of a target has as many accepted frames as
              it asks for. Targets that reached their goal before you turned this on send
              nothing.
            </small>
          </span>
        </label>
        <label className="review-preference">
          <input
            type="checkbox"
            checked={settings.stacks_refreshed.on}
            onChange={(event) =>
              edit((current) => ({
                ...current,
                stacks_refreshed: { ...current.stacks_refreshed, on: event.target.checked },
              }))
            }
          />
          <span>
            Stacks refreshed
            <small>
              Send a message when a night’s frames have been stacked: no stack build is queued or
              running for the project, and no frame has arrived for 90 minutes. The message
              lists each filter’s integration time and what the night added. A target sends at
              most once every 12 hours. Turn on Automatically refresh stack previews under
              Stacking › Stack previews to stack each night’s frames.
            </small>
          </span>
        </label>
        <label className="review-preference alert-frames">
          <span>
            Stacks messages
            <small>
              One message per target includes the target’s picture on Chatstronomy. One summary
              per database lists every target and waits until no project of the database is
              stacking.
            </small>
          </span>
          <select
            value={settings.stacks_refreshed.send}
            disabled={!settings.stacks_refreshed.on}
            aria-label="Stacks messages"
            onChange={(event) =>
              edit((current) => ({
                ...current,
                stacks_refreshed: {
                  ...current.stacks_refreshed,
                  send: event.target.value as AlertStacksMessages,
                },
              }))
            }
          >
            <option value="each_target">One per target</option>
            <option value="summary">One summary per database</option>
          </select>
        </label>
        <label className="review-preference">
          <input
            type="checkbox"
            checked={settings.tonights_plan.on}
            onChange={(event) =>
              edit((current) => ({
                ...current,
                tonights_plan: { ...current.tonights_plan, on: event.target.checked },
              }))
            }
          />
          <span>
            Tonight’s plan
            <small>
              Send one message for each rig before dusk at its site: when the sky is dark, the
              Moon, and each target the rig is planned to shoot, with its times, filters and
              frames. The plan is the one Rigs › Nights shows. Weather, new frames or a changed
              plan can change the night after the message is sent. A rig with no site, or with
              no frames left to shoot, sends nothing. This alert needs Director.
            </small>
          </span>
        </label>
        <label className="review-preference alert-frames">
          <span>
            Minutes before dusk
            <small>
              How long before the sky is dark at the rig’s site PSF Guard sends the plan, up to{' '}
              {max_minutes_before_dusk} minutes. Dusk is when the Sun is 12° below the horizon.
            </small>
          </span>
          <input
            type="number"
            min={5}
            max={max_minutes_before_dusk}
            step={5}
            value={settings.tonights_plan.minutes_before_dusk}
            disabled={!settings.tonights_plan.on}
            aria-label="Minutes before dusk"
            onChange={(event) => {
              const minutes = Number(event.target.value);
              if (!Number.isFinite(minutes)) return;
              edit((current) => ({
                ...current,
                tonights_plan: { ...current.tonights_plan, minutes_before_dusk: minutes },
              }));
            }}
          />
        </label>
      </fieldset>

      <fieldset className="calibration-settings-group" disabled={!can_save || save.isPending}>
        <legend>Destinations</legend>
        {settings.destinations.length === 0 && (
          <p className="muted">No destinations yet. Add one to receive messages.</p>
        )}
        {settings.destinations.map((destination) => {
          const kind = kindOf(destination.kind);
          const result = tests[destination.id];
          const hub = destination.kind === 'chatstronomy';
          // A pairing belongs to the saved destination and its Hub address.
          const savedOne = saved.destinations.find((entry) => entry.id === destination.id);
          const savedAsShown =
            savedOne !== undefined &&
            savedOne.kind === destination.kind &&
            savedOne.url.trim() === destination.url.trim();
          const isPaired = hub && savedAsShown && paired.includes(destination.id);
          const code = codes[destination.id] ?? '';
          return (
            <section
              key={destination.id}
              className="alert-destination"
              aria-label={`${destination.name || kind.label} destination`}
            >
              <label className="review-preference">
                <input
                  type="checkbox"
                  checked={destination.on}
                  onChange={(event) => editDestination(destination.id, { on: event.target.checked })}
                />
                <span>
                  Send to this destination
                  <small>Off keeps the destination without sending to it.</small>
                </span>
              </label>
              <div className="alert-destination-fields">
                <label className="alert-field">
                  <span>Name</span>
                  <input
                    type="text"
                    value={destination.name}
                    placeholder={kind.label}
                    onChange={(event) => editDestination(destination.id, { name: event.target.value })}
                  />
                </label>
                <label className="alert-field">
                  <span>Service</span>
                  <select
                    value={destination.kind}
                    onChange={(event) => {
                      const next = event.target.value as AlertDestinationKind;
                      editDestination(destination.id, {
                        kind: next,
                        // Most people use the public Hub.
                        ...(next === 'chatstronomy' && !destination.url.trim() ? { url: HUB } : {}),
                      });
                    }}
                  >
                    {KINDS.map((entry) => (
                      <option key={entry.kind} value={entry.kind}>
                        {entry.label}
                      </option>
                    ))}
                  </select>
                </label>
                <label className="alert-field alert-field-wide">
                  <span>
                    Address
                    <small>{kind.help}</small>
                  </span>
                  <input
                    type="url"
                    value={destination.url}
                    placeholder={kind.placeholder}
                    onChange={(event) => editDestination(destination.id, { url: event.target.value })}
                  />
                </label>
                {hub && (
                  <div className="alert-field alert-field-wide alert-pairing">
                    <span className="alert-pairing-state" role="status">
                      {isPaired ? 'Paired with the Hub.' : 'Not paired.'}
                    </span>
                    <label className="alert-field">
                      <span>
                        Pairing code
                        <small>
                          {savedAsShown
                            ? 'On the Hub, open Observatory devices, add PSF Guard, attach it to the servers where your telescopes post, and choose Pair PSF Guard. A code works once, for one hour.'
                            : 'Save the destination, then pair it with a code from the Hub.'}
                        </small>
                      </span>
                      <input
                        type="text"
                        autoComplete="off"
                        spellCheck={false}
                        value={code}
                        placeholder="csdp_…"
                        disabled={!savedAsShown}
                        onChange={(event) =>
                          setCodes((all) => ({ ...all, [destination.id]: event.target.value }))
                        }
                      />
                    </label>
                    <div className="settings-actions">
                      <button
                        type="button"
                        className="header-button"
                        disabled={!savedAsShown || !code.trim() || pair.isPending}
                        onClick={() => pair.mutate({ id: destination.id, code })}
                      >
                        {isPaired ? 'Pair again' : 'Pair'}
                      </button>
                      {pairings[destination.id] && (
                        <span className="alert-test-result" role="status">
                          {pairings[destination.id]}
                        </span>
                      )}
                    </div>
                  </div>
                )}
                {takesToken(destination.kind) && (
                  <label className="alert-field alert-field-wide">
                    <span>
                      Access token
                      <small>
                        Optional. PSF Guard sends it as a bearer token, for an ntfy topic or a
                        webhook that requires one.
                      </small>
                    </span>
                    <input
                      type="password"
                      autoComplete="off"
                      value={destination.token ?? ''}
                      onChange={(event) =>
                        editDestination(destination.id, { token: event.target.value || null })
                      }
                    />
                  </label>
                )}
              </div>
              <div className="settings-actions">
                <button
                  type="button"
                  className="header-button"
                  disabled={!destination.url.trim() || test.isPending || (hub && !isPaired)}
                  onClick={() => test.mutate({ destination, address })}
                >
                  Send test
                </button>
                <button
                  type="button"
                  className="header-button"
                  onClick={() =>
                    edit((current) => ({
                      ...current,
                      destinations: current.destinations.filter((entry) => entry.id !== destination.id),
                    }))
                  }
                >
                  Remove
                </button>
                {result && (
                  <span className="alert-test-result" role="status">
                    {result}
                  </span>
                )}
              </div>
            </section>
          );
        })}
        <div className="settings-actions">
          <button
            type="button"
            className="header-button"
            onClick={() =>
              edit((current) => ({
                ...current,
                destinations: [
                  ...current.destinations,
                  { id: newId(), name: '', kind: 'ntfy', url: '', token: null, on: true },
                ],
              }))
            }
          >
            Add destination
          </button>
        </div>
      </fieldset>

      <fieldset className="calibration-settings-group" disabled={!can_save || save.isPending}>
        <legend>Links</legend>
        <label className="alert-field alert-field-wide">
          <span>
            Server address
            <small>
              The address your phone opens PSF Guard at, such as https://guard.example.net. When
              it is set, each message links to the target. Leave blank to send messages without
              links.
            </small>
          </span>
          <input
            type="url"
            value={settings.server_address ?? ''}
            placeholder="https://guard.example.net"
            onChange={(event) =>
              edit((current) => ({ ...current, server_address: event.target.value || null }))
            }
          />
        </label>
      </fieldset>

      <div className="settings-actions">
        <button
          type="button"
          className="header-button"
          disabled={!can_save || !changed || save.isPending}
          onClick={() => save.mutate(settings)}
        >
          Save
        </button>
        <button
          type="button"
          className="header-button"
          disabled={!changed || save.isPending}
          onClick={() => setDraft(null)}
        >
          Discard changes
        </button>
      </div>
      {save.isError && <p className="error-text">{(save.error as Error).message}</p>}
    </div>
  );
}
