import { X } from 'lucide-react';
import NumberInput from '../shared/NumberInput';
import type { TimingOverrides, TimingValues } from '../../api/types';
import { describeTiming, TIMINGS, type TimingKey } from './timingModel';
import './SchedulingFields.css';

/** How long a rig's steps take in night forecasts, at one scope. An empty
 *  field inherits: `inherited` gives the value it would take and
 *  `inheritedFrom` where that value comes from. */
export default function TimingFields({ overrides, onChange, inherited, inheritedFrom, disabled, label }: {
  overrides: TimingOverrides;
  onChange: (next: TimingOverrides) => void;
  inherited: TimingValues;
  inheritedFrom: (key: TimingKey) => string;
  disabled?: boolean;
  label: string;
}) {
  const set = (key: TimingKey, value: number | null) => onChange({ ...overrides, [key]: value });
  return <div className="scheduling-fields" role="group" aria-label={label}>
    {TIMINGS.map(spec => {
      const own = overrides[spec.key];
      const setHere = own !== null && own !== undefined;
      const fallback = `${describeTiming(spec, inherited[spec.key])} · ${inheritedFrom(spec.key)}`;
      return <div key={spec.key} className={`scheduling-field${setHere ? ' is-set' : ''}`} title={spec.hint}>
        <label htmlFor={`${label}-${spec.key}`}>{spec.label}</label>
        <span className="scheduling-control">
          <NumberInput id={`${label}-${spec.key}`} aria-label={spec.label} disabled={disabled} min={0} max={spec.max} step={spec.step}
            placeholder={describeTiming(spec, inherited[spec.key])} value={setHere ? Number(own) : ''}
            onChange={event => set(spec.key, Number(event.target.value))}
            onBlur={event => { if (event.target.value === '') set(spec.key, null); }} />
          {setHere && <small>{spec.unit}</small>}
          {setHere && !disabled && <button type="button" className="scheduling-clear" aria-label={`Inherit ${spec.label.toLowerCase()}`} title={`Inherit: ${fallback}`} onClick={() => set(spec.key, null)}><X size={14} /></button>}
        </span>
        <small className="scheduling-source">{setHere ? 'set here' : inheritedFrom(spec.key)}</small>
      </div>;
    })}
  </div>;
}
