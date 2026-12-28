import { useQuery } from '@tanstack/react-query';
import { Link } from 'react-router-dom';
import { apiClient } from '../../api/client';
import type { DirectorRigStatusView, NewestLight, NightFrame } from '../../api/types';
import { useColorPreview } from '../../hooks/useColorPreview';
import { imageDetailPath } from '../../utils/imageDetailRoutes';
import { formatDecShort, formatRaShort } from '../../utils/skyProjection';
import PreviewImage from '../images/PreviewImage';
import { describeNow, errorsOf, formatAge, statusIsStale } from './dashboardModel';
import { retryWhenBusy } from './retry';
import { RigWeatherSummary } from './RigWeather';
import { altitudeFromAirmass, cameraText, guidingText, lightTime, NEWEST_LIGHT_POLL_MS, trendSeries } from './rigCardsModel';
import { describeRecent, describeSequence, describeSyncAction } from './syncLiveModel';
import { RigProblem } from './RigProblems';
import { rigProblemKey } from './rigReachModel';
import { rigIsRunning } from './rigNow';

const STATE_LABEL: Record<DirectorRigStatusView['connectivity']['state'], string> = { online: 'Online', stale: 'Quiet', offline: 'Offline', never: 'Never seen' };

const message = (error: unknown) => error instanceof Error ? error.message : 'Request failed';

/** Every rig as a card: its newest light, what it is doing, its numbers,
 *  a trend over the night and its problems. The running rigs come first, on
 *  larger cards. */
export default function RigCards({ rows, now, receivedAt, tonight }: {
  rows: DirectorRigStatusView[];
  now: number;
  /** When the statuses arrived, for the weather's age. */
  receivedAt: number;
  /** The rig's night under way, as the table's Tonight cell shows it. */
  tonight: (rigId: string) => React.ReactNode;
}) {
  const running = rows.filter(view => rigIsRunning(view, now));
  const others = rows.filter(view => !rigIsRunning(view, now));
  const cards = (views: DirectorRigStatusView[]) => views.map(view => <RigCard key={view.rig.id} view={view} now={now} receivedAt={receivedAt} tonight={tonight(view.rig.id)} />);
  return <div className="live-card-groups" data-testid="rig-cards">
    {running.length > 0 && <section aria-labelledby="live-running">
      <h3 id="live-running">Running <span className="director-muted">({running.length})</span></h3>
      <div className="live-cards is-running">{cards(running)}</div>
    </section>}
    {others.length > 0 && <section aria-labelledby="live-not-running">
      <h3 id="live-not-running">Not running <span className="director-muted">({others.length})</span></h3>
      <div className="live-cards">{cards(others)}</div>
    </section>}
  </div>;
}

/** The mount's pointing from a fresh Director report, ICRS degrees. */
function pointingOf(view: DirectorRigStatusView, now: number): { ra: number; dec: number } | null {
  if (!view.status || statusIsStale(view, now)) return null;
  const pointing = view.status.payload.pointing as Record<string, unknown> | undefined;
  const ra = pointing?.ra_degrees;
  const dec = pointing?.dec_degrees;
  return typeof ra === 'number' && typeof dec === 'number' && Number.isFinite(ra) && Number.isFinite(dec) ? { ra, dec } : null;
}

function RigCard({ view, now, receivedAt, tonight }: { view: DirectorRigStatusView; now: number; receivedAt: number; tonight: React.ReactNode }) {
  const slug = view.catalog_slug;
  const name = view.catalog_name ?? view.rig.name;
  const lights = useQuery({
    queryKey: ['newestLights', slug],
    queryFn: () => apiClient.getNewestLights(slug!),
    enabled: !!slug,
    retry: retryWhenBusy,
    retryDelay: 1200,
    refetchInterval: NEWEST_LIGHT_POLL_MS,
    refetchOnWindowFocus: true,
  });
  const errors = errorsOf(view);
  const sequence = describeSequence(view.sync, now);
  const recent = describeRecent(view.sync, now);
  // Without a Director report, the Sync plugin's report is the rig's.
  const directorNow = view.status || !sequence ? describeNow(view, now) : null;
  const problems = view.sync?.problems ?? [];
  const reachProblems = view.reach.problems;
  const problemCount = errors.length + problems.length + reachProblems.length;
  const newest = lights.data?.newest ?? null;
  const pointing = pointingOf(view, now);
  const flip = view.sync?.sequence?.recent.meridian_flip_ms;
  const numbers = newest?.numbers;
  const guiding = numbers ? guidingText(numbers) : null;
  const camera = numbers ? cameraText(numbers) : null;
  const facts: [string, string][] = [
    ...(pointing ? [['Pointing', `${formatRaShort(pointing.ra)} ${formatDecShort(pointing.dec)}`] as [string, string]] : []),
    ...(numbers?.airmass != null ? [['Altitude', `${altitudeFromAirmass(numbers.airmass).toFixed(0)}° at capture`] as [string, string]] : []),
    ...(guiding ? [['Guiding RMS', guiding] as [string, string]] : []),
    ...(camera ? [['Camera', camera] as [string, string]] : []),
    ...(numbers?.stars != null ? [['Stars', numbers.stars.toFixed(0)] as [string, string]] : []),
    ...(numbers?.hfr != null ? [['HFR', numbers.hfr.toFixed(2)] as [string, string]] : []),
    ...(numbers?.pier_side ? [['Pier side', numbers.pier_side] as [string, string]] : []),
    ...(flip ? [['Meridian flip', formatAge(now - flip)] as [string, string]] : []),
  ];
  return <article className={`live-card is-${view.connectivity.state}`} aria-label={name} data-testid="rig-card">
    <header className="live-card-head">
      <h4>{name}</h4>
      <span className={`director-connectivity is-${view.connectivity.state}`}>{STATE_LABEL[view.connectivity.state]}</span>
      {view.connectivity.age_ms !== null && <span className="director-muted">{formatAge(view.connectivity.age_ms)}</span>}
      {problemCount > 0 && <span className="live-card-problems">{problemCount === 1 ? '1 problem' : `${problemCount} problems`}</span>}
    </header>
    <p className="live-card-now">
      {directorNow}
      {sequence && <span data-testid="sync-sequence" title={view.sync?.sequence?.operation}>{directorNow && <span className="director-muted"> · Sync plugin: </span>}{sequence}{recent && <small className="director-muted"> · {recent}</small>}</span>}
    </p>
    <NewestLightView slug={slug} light={newest} pending={lights.isPending && !!slug} failed={lights.isError ? message(lights.error) : null} now={now} />
    {facts.length > 0 && <dl className="live-card-numbers">
      {facts.map(([label, value]) => <div key={label}><dt>{label}</dt><dd>{value}</dd></div>)}
    </dl>}
    <Trend night={lights.data?.night ?? []} />
    {problemCount > 0 && <ul className="live-card-messages" aria-label="Problems">
      {errors.map(error => <li key={error} className="director-error">{error}</li>)}
      {problems.map(problem => <li key={`${problem.action}:${problem.operation ?? ''}`} className="director-error">{describeSyncAction(problem)} <span className="director-muted">{formatAge(now - problem.at_ms)}</span></li>)}
      {reachProblems.map(problem => <RigProblem key={rigProblemKey(problem)} problem={problem} slug={slug} now={now} item />)}
    </ul>}
    <footer className="live-card-foot">
      <div><span className="director-muted">Tonight: </span>{tonight}</div>
      <RigWeatherSummary weather={view.weather} now={now} receivedAt={receivedAt} compact />
      {slug && <Link to={`/?${new URLSearchParams({ db: slug, dbfilter: slug, show: 'active' })}`}>{view.active_projects == null ? 'Active projects' : `${view.active_projects} active ${view.active_projects === 1 ? 'project' : 'projects'}`}</Link>}
    </footer>
  </article>;
}

/** The newest light in the rig's catalog, linked to it in Images. */
function NewestLightView({ slug, light, pending, failed, now }: { slug: string | null; light: NewestLight | null; pending: boolean; failed: string | null; now: number }) {
  const color = useColorPreview();
  if (!slug) return <div className="live-card-light is-empty"><span className="director-muted">No database</span></div>;
  if (failed) return <div className="live-card-light is-empty"><span className="director-error">{failed}</span></div>;
  if (!light) return <div className="live-card-light is-empty"><span className="director-muted">{pending ? 'Reading the newest light...' : 'No lights yet'}</span></div>;
  const time = lightTime(light);
  const href = imageDetailPath(light.id, new URLSearchParams({ db: slug, project: String(light.project_id), target: String(light.target_id) }), 'grid');
  const title = [light.target_name, light.filter_name].filter(Boolean).join(', ');
  return <figure className="live-card-light">
    <Link to={href} className="live-card-preview" aria-label={`Open the newest light, ${title}`}>
      <PreviewImage
        key={light.id}
        dbId={slug}
        src={apiClient.getPreviewUrl(slug, light.id, { size: 'screen', color })}
        descriptor={{ imageId: light.id, kind: 'preview', size: 'screen', color }}
        alt={`Newest light: ${title}`}
        loading="eager"
      />
    </Link>
    <figcaption>
      <strong>{light.target_name ?? 'Unknown target'}</strong>
      {' · '}{light.filter_name || 'no filter'}
      {light.exposure_seconds != null && ` · ${light.exposure_seconds} s`}
      {light.grading_status !== 'pending' && <span className={`live-card-grade is-${light.grading_status}`}> · {light.grading_status === 'accepted' ? 'Accepted' : 'Rejected'}</span>}
      <span className="director-muted" title={new Date(time.at).toLocaleString()}> · {time.label} {formatAge(now - time.at)}</span>
    </figcaption>
  </figure>;
}

const TREND_WIDTH = 240;
const TREND_HEIGHT = 40;

/** HFR and guiding RMS over the night's frames. */
function Trend({ night }: { night: NightFrame[] }) {
  const series = trendSeries(night, TREND_WIDTH, TREND_HEIGHT);
  if (series.length === 0) return null;
  const label = `Over ${night.length} frames that night: ${series.map(line => `${line.label} ${line.min.toFixed(2)} to ${line.max.toFixed(2)}`).join('; ')}`;
  return <figure className="live-card-trend">
    <svg viewBox={`0 0 ${TREND_WIDTH} ${TREND_HEIGHT}`} preserveAspectRatio="none" role="img" aria-label={label}>
      {series.map(line => <polyline key={line.key} className={`live-trend-${line.key}`} points={line.points} fill="none" vectorEffect="non-scaling-stroke" />)}
    </svg>
    <figcaption>
      {series.map(line => <span key={line.key} className={`live-trend-key live-trend-${line.key}`}>{line.label} {line.latest}</span>)}
      <span className="director-muted">{night.length} frames</span>
    </figcaption>
  </figure>;
}
