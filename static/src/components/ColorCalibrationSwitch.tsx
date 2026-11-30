import type { StackColorCalibration } from '../api/types';
import { defaultColorCalibration } from './stackColorProcessing';

/** The Color calibration switch of a color composition or a one-shot-color
 *  stack's processing, with the filters and sensor whose curves predict the
 *  stars' colors. A request without settings is calibrated with the
 *  defaults, so the switch reads on until it is turned off. */
type Filters = NonNullable<StackColorCalibration['filters']>;
type Sensor = NonNullable<StackColorCalibration['sensor']>;

const FILTERS: [Filters, string][] = [
  ['none', 'None: fit the stars\u2019 colors'],
  ['chroma', 'Chroma LRGB and 3 nm narrowband'],
  ['antlia', 'Antlia LRGB-V Pro and 3 nm Pro'],
  ['astronomik', 'Astronomik Deep-Sky RGB and MaxFR 6 nm'],
  ['baader', 'Baader LRGB CMOS and Ultra-Narrowband 3.5 nm'],
  ['chroma_sloan', 'Chroma Sloan: i\u2032 red, r\u2032 green, g\u2032 blue'],
];

const SENSORS: [Sensor, string][] = [
  ['auto', 'From the camera\u2019s name'],
  ['sony_imx571', 'Sony IMX571 (ASI2600MM, QHY268M)'],
  ['sony_imx455', 'Sony IMX455 (ASI6200MM, QHY600M)'],
  ['sony_imx585', 'Sony IMX585 (ASI585MM, Uranus-M)'],
];

export default function ColorCalibrationSwitch({
  calibration, disabled, onChange, curves = true,
}: {
  calibration: StackColorCalibration | null | undefined;
  disabled: boolean;
  onChange: (calibration: StackColorCalibration) => void;
  /** Offer filter and sensor curves: not for a color camera's stack,
   *  whose Bayer filters PSF Guard has no curves for. */
  curves?: boolean;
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
      {enabled && curves && (
        <div className="stack-background-fields">
          <label className="stack-stretch-field">
            <span>Filters</span>
            <select
              aria-label="Filters"
              value={filters}
              disabled={disabled}
              onChange={(event) => onChange({
                ...current,
                filters: event.target.value as Filters,
              })}
            >
              {FILTERS.map(([value, label]) => <option key={value} value={value}>{label}</option>)}
            </select>
          </label>
          {filters !== 'none' && (
            <label className="stack-stretch-field">
              <span>Sensor</span>
              <select
                aria-label="Sensor"
                value={current.sensor ?? 'auto'}
                disabled={disabled}
                onChange={(event) => onChange({
                  ...current,
                  sensor: event.target.value as Sensor,
                })}
              >
                {SENSORS.map(([value, label]) => <option key={value} value={value}>{label}</option>)}
              </select>
            </label>
          )}
        </div>
      )}
    </section>
  );
}
