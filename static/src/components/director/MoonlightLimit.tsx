import type { DirectorRigMode } from '../../api/types';
import NumberInput from '../shared/NumberInput';
import './MoonlightLimit.css';
import { DEFAULT_MOONLIGHT_LIMIT } from './moonPolicy';

export const MOONLIGHT_LIMIT_HELP = 'Director skips these exposures while moonlight makes them take this many times longer than with the Moon down. Target Scheduler does not use this limit.';
const NEEDS_PLUGIN = 'Applies when Director schedules this rig, with a plugin that supports moonlight limits. An older plugin starts no new work from this plan.';
const NOT_USED = 'Target Scheduler does not use this limit.';

/** The most moonlight may cost a template's exposures, or no limit. */
export default function MoonlightLimit({ value, label, mode, disabled, onChange }: {
  value: number | null | undefined;
  /** What the limit applies to, for the accessible names. */
  label: string;
  /** The rig's mode, where the limit is one rig's. */
  mode?: DirectorRigMode | null;
  disabled?: boolean;
  onChange: (value: number | null) => void;
}) {
  const on = value != null;
  return <span className="moonlight-limit" title={MOONLIGHT_LIMIT_HELP}>
    <label><input type="checkbox" aria-label={`Limit moonlight for ${label}`} checked={on} disabled={disabled}
      onChange={event => onChange(event.target.checked ? DEFAULT_MOONLIGHT_LIMIT : null)} />
      {on ? 'Skip when moonlight costs over' : 'Limit moonlight'}</label>
    {on && <><NumberInput aria-label={`Moonlight limit for ${label}`} min={1.1} max={100} step={0.1} disabled={disabled} value={value}
      onChange={event => onChange(event.target.valueAsNumber)} />×</>}
    {on && mode !== undefined && <small className="director-muted" role="note">{mode === 'target_scheduler' ? NOT_USED : NEEDS_PLUGIN}</small>}
  </span>;
}
