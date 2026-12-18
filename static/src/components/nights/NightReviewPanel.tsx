import { useId } from 'react';
import { useQuery } from '@tanstack/react-query';
import { apiClient } from '../../api/client';
import type { NightReview, NightReviewRow, NightReviewStepKind, RigNight, RigNights } from '../../api/types';
import { formatClock, usableZone } from './nightsModel';
import { formatHours } from '../director/visibilityFormat';

const STEP_LABEL: Record<NightReviewStepKind, string> = {
  unpark: 'Unpark',
  centering: 'Centering',
  before_target: 'Before-target instructions',
  filter_change: 'Filter change',
  dither: 'Dither',
  readout_mode: 'Readout mode change',
};

/** A length of time: seconds under a minute, minutes and seconds under an
 *  hour, hours beyond. */
function formatDuration(seconds: number): string {
  const whole = Math.round(seconds);
  if (whole < 60) return `${whole} s`;
  if (whole < 3600) {
    const rest = whole % 60;
    return rest ? `${Math.floor(whole / 60)} min ${rest} s` : `${whole / 60} min`;
  }
  return formatHours(seconds / 3600);
}

const plural = (count: number, one: string, many: string) => `${count} ${count === 1 ? one : many}`;

/** A night that has begun: the forecast saved before it beside what the rig
 *  captured, by target and filter, and the time between exposures. */
export default function NightReviewPanel({ rig, night }: { rig: RigNights; night: RigNight }) {
  const headingId = useId();
  const query = useQuery({
    queryKey: ['nightReview', rig.rig.id, night.date],
    queryFn: () => apiClient.getNightReview(rig.rig.id, night.date),
  });
  return <section className="nights-plans nights-review" aria-labelledby={headingId}>
    <h4 id={headingId}>Planned and captured</h4>
    {query.isPending && <p className="director-muted">Loading what was captured…</p>}
    {query.isError && <p className="director-muted" role="alert">{query.error.message}</p>}
    {query.data && <Review rig={rig} review={query.data} />}
  </section>;
}

function Review({ rig, review }: { rig: RigNights; review: NightReview }) {
  const zone = usableZone(rig.time_zone);
  const clock = (ms: number) => formatClock(ms, zone);
  const { forecast, rows, totals, between, steps, pauses } = review;
  const planned = forecast !== null;
  const status = (row: NightReviewRow) => !planned ? undefined
    : row.planned_frames > 0 && row.captured === 0 ? 'missed'
      : row.planned_frames === 0 ? 'unplanned' : undefined;
  return <>
    <p className="director-muted">{planned
      ? `Planned from the forecast of ${new Date(forecast.saved_at_ms).toLocaleString()}, the last before the night began.`
      : 'No forecast was saved before this night began, so only what the rig captured is listed. PSF Guard saves one each time it plans a night that has not begun.'}</p>
    {rows.length === 0
      ? <p className="director-muted">{planned ? 'Nothing was planned or captured this night.' : 'The rig captured nothing this night.'}</p>
      : <div className="director-table-scroll"><table className="nights-plan-table" aria-label="Planned and captured by target and filter">
        <thead><tr><th>Project</th><th>Target</th><th>Filter</th>{planned && <th>Planned</th>}<th>Captured</th><th>Accepted</th><th>Rejected</th><th>Not graded</th></tr></thead>
        <tbody>
          {rows.map(row => {
            const kind = status(row);
            return <tr key={`${row.project_id}:${row.target_id}:${row.filter}`} className={kind === 'missed' ? 'is-idle-plan' : undefined}>
              <td>{row.project_name || `Project ${row.project_id}`}</td>
              <td>{row.target_name || `Target ${row.target_id}`}</td>
              <td>{row.filter}</td>
              {planned && <td>{row.planned_frames > 0
                ? `${row.planned_frames} · ${formatDuration(row.planned_seconds)}`
                : <span className="director-muted">not planned</span>}</td>}
              <td>{row.captured > 0 ? `${row.captured} · ${formatDuration(row.captured_seconds)}` : <span className="director-muted">{kind === 'missed' ? 'missed' : 'none'}</span>}</td>
              <td>{row.accepted}</td>
              <td>{row.rejected}</td>
              <td>{row.pending}</td>
            </tr>;
          })}
        </tbody>
        <tfoot><tr>
          <th scope="row" colSpan={3}>All</th>
          {planned && <td>{totals.planned_frames} · {formatDuration(totals.planned_seconds)}</td>}
          <td>{totals.captured} · {formatDuration(totals.captured_seconds)}</td>
          <td>{totals.accepted}</td>
          <td>{totals.rejected}</td>
          <td>{totals.pending}</td>
        </tr></tfoot>
      </table></div>}
    <h5>Time between exposures</h5>
    {between.count === 0
      ? <p className="director-muted">No two exposures in a row have recorded start times and lengths.</p>
      : <p>{plural(between.count, 'gap', 'gaps')} between exposures, {formatDuration(between.total_seconds)} in all; median {formatDuration(between.median_seconds ?? 0)}, longest {formatDuration(between.longest_seconds ?? 0)}.</p>}
    {steps === null
      ? <p className="director-muted">Only Director rigs report how long each step takes, so this time is not broken down.</p>
      : steps.length === 0 ? <p className="director-muted">The rig reported no steps this night.</p>
      : <ul className="nights-review-steps" aria-label="Reported steps">
        {steps.map(step => <li key={step.step}>{STEP_LABEL[step.step]}: {plural(step.count, 'time', 'times')}, {formatDuration(step.total_seconds)} in all, median {formatDuration(step.median_seconds)}</li>)}
        {between.unexplained_seconds !== null && between.count > 0 && <li>Not explained by any reported step: {formatDuration(between.unexplained_seconds)}</li>}
      </ul>}
    {between.frames_without_start > 0 && <p className="director-muted">{plural(between.frames_without_start, 'frame has', 'frames have')} no recorded start time or length and {between.frames_without_start === 1 ? 'is' : 'are'} left out of these times.</p>}
    {pauses.length > 0 && <p>Breaks of 15 minutes or more, with no recorded cause: {pauses.map(pause => `${clock(pause.start_ms)} – ${clock(pause.end_ms)}`).join(', ')}.</p>}
    {review.warnings.map(warning => <p key={warning} className="director-muted" role="note">{warning}</p>)}
  </>;
}
