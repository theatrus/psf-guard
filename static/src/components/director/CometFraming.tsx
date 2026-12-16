import { useQuery } from '@tanstack/react-query';
import { apiClient } from '../../api/client';
import NumberInput from '../shared/NumberInput';
import { normaliseAngle, type FramingState } from './framingModel';
import { movePanel, turnPanel } from './mosaicLayout';
import { useDebounced } from './useSurveyCutout';

const directions = [
  { label: 'Left', angle: -90, x: -0.25, y: 0 },
  { label: 'Up', angle: 0, x: 0, y: 0.25 },
  { label: 'Right', angle: 90, x: 0.25, y: 0 },
  { label: 'Down', angle: 180, x: 0, y: -0.25 },
];

// Panel coordinates describe the camera center relative to the nucleus.
// Show the inverse here so positive values move the nucleus right and up.
export default function CometFraming({ state, update, disabled, fixedCamera }: {
  state: FramingState; update: (patch: Partial<FramingState>) => void; disabled: boolean; fixedCamera: boolean;
}) {
  const name = state.targetName.trim();
  const query = useDebounced(name, 250);
  const search = useQuery({
    queryKey: ['directorNameSearch', query],
    queryFn: () => apiClient.searchDirectorNames(query),
    enabled: query.length >= 2 && query === name, staleTime: 5 * 60_000, retry: false, refetchOnWindowFocus: false,
  });
  // Match the catalog's named_by rule, including a designation without the discoverers.
  const fold = (s: string) => s.toLowerCase().replace(/\s/g, '');
  const wanted = fold(name);
  const comet = query === name && wanted.length >= 3 && search.data?.local.items.find(hit => {
    const canonical = fold(hit.name);
    return hit.kind === 'comet' && (canonical === wanted || canonical.split('(')[0] === wanted);
  });
  if (!comet) return null;
  const panel = state.layout.panels[0];
  if (!state.panel || !panel) return <p className="director-muted">Choose a field of view to place the comet.</p>;
  if (state.layout.panels.length !== 1) return <p className="director-muted">Each panel follows the comet at its own offset. Move panels on the map to frame the tail.</p>;
  const angle = comet.tail_pa_degrees;
  const held = disabled || panel.locked || !!panel.measured;
  const move = (x: number, y: number) => update({ layout: movePanel(state.layout, panel.id, x, y) });
  const offset = (value: number) => -Math.max(-50, Math.min(50, value)) / 100;
  return <fieldset className="comet-framing" disabled={held}>
    <legend>Comet framing</legend>
    {angle !== undefined && <>
      <small>Point the estimated tail toward an edge and leave more room on that side.</small>
      <div className="director-actions">{directions.map(({ label, angle: turn, x, y }) =>
        <button key={label} type="button" aria-label={`Tail ${label.toLowerCase()}`} onClick={() => update({
          positionAngle: normaliseAngle(angle + turn),
          layout: movePanel(turnPanel(state.layout, panel.id, 0), panel.id, x, y),
        })}>{label}</button>)}</div>
      <small>Tail estimate now is {angle.toFixed(1)}° east of north, away from the Sun. The saved camera angle stays fixed.</small>
    </>}
    <div className="framing-grid">
      <label>Nucleus horizontal<span className="framing-input"><NumberInput aria-label="Nucleus horizontal offset" min={-50} max={50} step="any"
        value={Number((-panel.x * 100).toFixed(3))} onChange={e => move(offset(Number(e.target.value)), panel.y)} /><small>%</small></span></label>
      <label>Nucleus vertical<span className="framing-input"><NumberInput aria-label="Nucleus vertical offset" min={-50} max={50} step="any"
        value={Number((-panel.y * 100).toFixed(3))} onChange={e => move(panel.x, offset(Number(e.target.value)))} /><small>%</small></span></label>
    </div>
    <small>From frame center, positive moves right or up. Adjust Camera angle below to rotate manually.</small>
    <div className="director-actions"><button type="button" onClick={() => move(0, 0)}>Center nucleus</button></div>
    {fixedCamera && <small>This rig has no rotator. Set the camera angle on the rig by hand.</small>}
  </fieldset>;
}
