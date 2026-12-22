import NumberInput from '../shared/NumberInput';

/** An inherited interval is null in the library and -1 in Target Scheduler.
 *  Keep these storage conventions out of the editor. */
export default function TemplateDither({ value, onChange, max }: {
  value: number | null | undefined;
  onChange: (value: number | null) => void;
  max?: number;
}) {
  const mode = value == null || value < 0 ? 'default' : value === 0 ? 'off' : 'interval';
  return <>
    <label>Dithering
      <select value={mode} onChange={event => onChange(event.target.value === 'default' ? null : event.target.value === 'off' ? 0 : 1)}>
        <option value="default">Use default</option>
        <option value="off">Off</option>
        <option value="interval">Every N frames</option>
      </select>
    </label>
    {mode === 'interval' && <label>Frames between dithers
      <NumberInput min={1} max={max} step={1} value={value ?? 1}
        onChange={event => { if (event.target.valueAsNumber > 0) onChange(event.target.valueAsNumber); }} />
    </label>}
  </>;
}
