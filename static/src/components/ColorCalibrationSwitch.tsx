import type { StackColorCalibration } from '../api/types';
import { defaultColorCalibration } from './stackColorProcessing';

/** The Color calibration switch of a color composition or a one-shot-color
 *  stack's processing, with the filters and sensor whose curves predict the
 *  stars' colors. A request without settings is calibrated with the
 *  defaults, so the switch reads on until it is turned off. */
export default function ColorCalibrationSwitch({
  calibration, disabled, onChange,
}: {
  calibration: StackColorCalibration | null | undefined;
  disabled: boolean;
  onChange: (calibration: StackColorCalibration) => void;
}) {
  const enabled = calibration?.enabled ?? true;
  const current = calibration ?? defaultColorCalibration();
  const filters = current.filters ?? 'none';
  return (
    <section className="stack-background-controls" aria-label="Color calibration">
      <header>
        <label>
          <input
            type="checkbox"
            role="switch"
            checked={enabled}
            disabled={disabled}
            onChange={(event) => onChange({
              ...(calibration ?? defaultColorCalibration()),
              enabled: event.target.checked,
            })}
          />
          <strong>Color calibration</strong>
        </label>
        <span>{enabled ? 'Gaia star colors' : 'Off'}</span>
      </header>
      {enabled && (
        <div className="stack-background-fields">
          <label className="stack-stretch-field">
            <span>Filters</span>
            <select
              aria-label="Filters"
              value={filters}
              disabled={disabled}
              onChange={(event) => onChange({
                ...current,
                filters: event.target.value as 'none' | 'chroma',
              })}
            >
              <option value="none">None: fit the stars&apos; colors</option>
              <option value="chroma">Chroma LRGB and 3 nm narrowband</option>
            </select>
          </label>
          {filters !== 'none' && (
            <label className="stack-stretch-field">
              <span>Sensor</span>
              <select
                aria-label="Sensor"
                value={current.sensor ?? 'sony_imx571'}
                disabled={disabled}
                onChange={(event) => onChange({
                  ...current,
                  sensor: event.target.value as 'sony_imx571' | 'sony_imx455',
                })}
              >
                <option value="sony_imx571">Sony IMX571 (ASI2600MM, QHY268M)</option>
                <option value="sony_imx455">Sony IMX455 (ASI6200MM, QHY600M)</option>
              </select>
            </label>
          )}
        </div>
      )}
    </section>
  );
}
