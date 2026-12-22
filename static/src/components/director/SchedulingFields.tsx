import { X } from 'lucide-react';
import NumberInput from '../shared/NumberInput';
import type { SchedulingOverrides, SchedulingValues } from '../../api/types';
import { describeLimit, LIMITS, type LimitKey } from './schedulingModel';
import './SchedulingFields.css';

const groups = [...new Set(LIMITS.map(spec => spec.group))].map(name => ({
  name, limits: LIMITS.filter(spec => spec.group === name),
}));

/** Target Scheduler's scheduling limits at one scope. An empty field
 *  inherits: `inherited` says what it would be and `inheritedFrom` where
 *  that comes from. */
export default function SchedulingFields({ overrides, onChange, inherited, inheritedFrom, varies, disabled, label }: {
  overrides: SchedulingOverrides;
  onChange: (next: SchedulingOverrides) => void;
  inherited: SchedulingValues;
  inheritedFrom: (key: LimitKey) => string;
  varies?: (key: LimitKey) => boolean;
  disabled?: boolean;
  label: string;
}) {
  const set = (key: LimitKey, value: number | boolean | null) => onChange({ ...overrides, [key]: value });
  const field = (spec: typeof LIMITS[number]) => {
    const own = overrides[spec.key];
    const setHere = own !== null && own !== undefined;
    const source = inheritedFrom(spec.key);
    const inheritedValue = varies?.(spec.key) ? 'Varies by rig' : describeLimit(spec, inherited[spec.key]);
    const fallback = inherited[spec.key] == null ? source : `${inheritedValue} · ${source}`;
    return <div key={spec.key} className={`scheduling-field${setHere ? ' is-set' : ''}`} title={spec.hint}>
      <label htmlFor={`${label}-${spec.key}`}>{spec.label}</label>
      <span className="scheduling-control">
        {spec.kind === 'flag'
          ? <select id={`${label}-${spec.key}`} aria-label={spec.label} disabled={disabled} value={setHere ? String(own) : ''}
              onChange={event => set(spec.key, event.target.value === '' ? null : event.target.value === 'true')}>
              <option value="">Inherit ({inheritedValue})</option>
              <option value="true">On</option>
              <option value="false">Off</option>
            </select>
          : spec.kind === 'choice'
          ? <select id={`${label}-${spec.key}`} aria-label={spec.label} disabled={disabled} value={setHere ? String(own) : ''}
              onChange={event => set(spec.key, event.target.value === '' ? null : Number(event.target.value))}>
              <option value="">Inherit ({inheritedValue})</option>
              {spec.choices?.map(choice => <option key={choice.value} value={choice.value}>{choice.label}</option>)}
            </select>
          : <>
              <NumberInput id={`${label}-${spec.key}`} aria-label={spec.label} disabled={disabled} min={spec.min} max={spec.max} step={spec.step}
                placeholder={inheritedValue} value={setHere ? Number(own) : ''}
                onChange={event => set(spec.key, Number(event.target.value))}
                onBlur={event => { if (event.target.value === '') set(spec.key, null); }} />
              {spec.unit && setHere && <small>{spec.unit}</small>}
            </>}
        {setHere && !disabled && <button type="button" className="scheduling-clear" aria-label={`Inherit ${spec.label.toLowerCase()}`} title={`Inherit: ${fallback}`} onClick={() => set(spec.key, null)}><X size={14} /></button>}
      </span>
      <small className="scheduling-source">{setHere ? 'set here' : source}</small>
    </div>;
  };
  return <div className="scheduling-fields" role="group" aria-label={label}>
    {groups.map(({ name, limits }, index) => {
      const count = limits.filter(spec => overrides[spec.key] != null).length;
      return <details key={name} open={index === 0} className="scheduling-group">
        <summary>{name}<small>{count ? `${count} set here` : 'Inherited'}</small></summary>
        {limits.map(field)}
      </details>;
    })}
  </div>;
}
