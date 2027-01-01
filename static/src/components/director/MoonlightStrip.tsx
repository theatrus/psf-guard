import { useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { apiClient } from '../../api/client';
import type { DirectorMoonlight, DirectorRigFeasibility } from '../../api/types';
import { httpStatus } from '../../utils/httpStatus';
import { filterWords, strength, times, usableSteps } from './moonlightModel';
import { retryWhenBusy } from './retry';
import { DEFAULT_W, PAD, chartSpan, clock, useMeasuredWidth } from './visibilityChart';

const ROW = 18;
/** Room above the rows for the reading under the pointer. */
const HEAD = 16;

/** What moonlight costs each narrowband filter tonight, a row per filter on
 *  the altitude chart's time axis: the brighter, the longer the exposure.
 *  It asks the server apart from the chart, so the chart never waits. */
export default function MoonlightStrip({ rig }: { rig: DirectorRigFeasibility }) {
  const night = rig.curve.night.noon_ms;
  const query = useQuery({
    queryKey: ['directorMoonlight', rig.rig.id, rig.center, night],
    queryFn: () => apiClient.getDirectorMoonlight(rig.rig.id, { position: rig.center, start_ms: night }),
    retry: retryWhenBusy, retryDelay: 1200, staleTime: 5 * 60_000,
    placeholderData: previous => previous?.rig.id === rig.rig.id ? previous : undefined,
  });
  // A rig without a site has its own message in the panel.
  if (query.isError && httpStatus(query.error) !== 422) {
    return <p className="director-muted">The cost of moonlight could not be computed.</p>;
  }
  if (!query.data || query.data.filters.length === 0) return null;
  return <Strip rig={rig} view={query.data} />;
}

/** Apart from the request, so that it is measured once it is on the page. */
function Strip({ rig, view }: { rig: DirectorRigFeasibility; view: DirectorMoonlight }) {
  const [box, measured] = useMeasuredWidth<HTMLDivElement>(DEFAULT_W);
  const [pointed, setPointed] = useState<number | null>(null);
  const W = Math.max(320, measured);
  const { start, end } = chartSpan(rig);
  const x = (t: number) => PAD.left + ((t - start) / (end - start)) * (W - PAD.left - PAD.right);
  const rows = view.filters.map(filter => ({ filter, steps: usableSteps(view, filter, rig) }));
  const drawn = rows.filter(row => row.steps.length > 0);
  const H = HEAD + drawn.length * ROW;
  const at = (row: typeof rows[number], t: number) => row.steps.find(step => step.t === t);
  const point = (event: React.PointerEvent<SVGSVGElement>) => {
    const left = event.currentTarget.getBoundingClientRect().left;
    const t = start + ((event.clientX - left - PAD.left) / (W - PAD.left - PAD.right)) * (end - start);
    const index = Math.round((t - view.start_ms) / view.step_ms);
    const step = view.start_ms + index * view.step_ms;
    setPointed(drawn.some(row => at(row, step)) ? step : null);
  };
  const hours = [...new Set(drawn.flatMap(row => row.steps.map(step => step.t)))]
    .sort((a, b) => a - b)
    .filter((t, index) => index === 0 || new Date(t).getMinutes() < view.step_ms / 60_000);
  return <div ref={box} className="moonlight">
    {drawn.length > 0 && <svg className="moonlight-strip" width={W} height={H} viewBox={`0 0 ${W} ${H}`} role="img"
      aria-label={`Exposure needed in tonight's moonlight at ${rig.catalog_name}`} onPointerMove={point} onPointerLeave={() => setPointed(null)}>
      <text className="reading" x={PAD.left} y={HEAD - 5}>{pointed === null ? 'Exposure needed in moonlight (1× with the Moon down)'
        : `${clock(pointed)}  ${drawn.flatMap(row => { const step = at(row, pointed); return step ? [`${row.filter.filter_name} ${times(step.penalty)}`] : []; }).join('  ')}`}</text>
      {drawn.map((row, index) => <g key={row.filter.filter_name} transform={`translate(0 ${HEAD + index * ROW})`}>
        {row.steps.map(step => <rect key={step.t} className="cost" x={x(step.t)} y={1} height={ROW - 3}
          width={x(step.t + view.step_ms) - x(step.t)} fillOpacity={strength(step.penalty)} />)}
        <text className="filter" x={4} y={ROW - 5}>{row.filter.filter_name}</text>
      </g>)}
      {pointed !== null && <line className="pointer" x1={x(pointed)} x2={x(pointed)} y1={HEAD} y2={H} />}
    </svg>}
    <p className="director-muted" data-testid="moonlight-words">Moonlight tonight. {rows.map(row => filterWords(row.filter, row.steps)).join('; ')}.</p>
    {drawn.length > 0 && <details className="visibility-more"><summary>Moonlight by the hour</summary>
      <p className="director-muted">A prediction for clear sky, from the Moon&apos;s position and the background noise of this rig&apos;s own frames. At 2×, two hours in moonlight match one hour without it.</p>
      <div className="director-table-scroll"><table className="visibility-nights"><thead><tr><th>Time</th>{drawn.map(row => <th key={row.filter.filter_name}>{row.filter.filter_name}</th>)}</tr></thead>
        <tbody>{hours.map(t => <tr key={t}><td>{clock(t)}</td>{drawn.map(row => { const step = at(row, t); return <td key={row.filter.filter_name}>{step ? times(step.penalty) : ''}</td>; })}</tr>)}</tbody></table></div>
    </details>}
  </div>;
}
