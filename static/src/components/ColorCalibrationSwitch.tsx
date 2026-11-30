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

const MONO_SENSORS: [Sensor, string][] = [
  ['auto', 'From the camera\u2019s name'],
  ['sony_imx571', 'Sony IMX571 (ASI2600MM, QHY268M)'],
  ['sony_imx455', 'Sony IMX455 (ASI6200MM, QHY600M)'],
  ['sony_imx585', 'Sony IMX585 (ASI585MM, Uranus-M)'],
  ['sony_imx533', 'Sony IMX533 (ASI533MM)'],
];

const COLOR_SENSORS: [Sensor, string][] = [
  ['auto', 'From the camera\u2019s name'],
  ['sony_imx571_color', 'Sony IMX571 color (ASI2600MC, QHY268C)'],
  ['sony_imx455_color', 'Sony IMX455 color (ASI6200MC, QHY600C)'],
  ['sony_imx585_color', 'Sony IMX585 color (ASI585MC, Uranus-C)'],
  ['sony_imx533_color', 'Sony IMX533 color (ASI533MC, Saturn-C)'],
  ['sony_imx294_color', 'Sony IMX294 color (ASI294MC, Artemis-C)'],
];

export default function ColorCalibrationSwitch({
  calibration, disabled, onChange, oneShotColor = false,
}: {
  calibration: StackColorCalibration | null | undefined;
  disabled: boolean;
  onChange: (calibration: StackColorCalibration) => void;
  /** A color camera's stack: it has no filter set, and its sensor's own
   *  red, green and blue pixels give the curves. */
  oneShotColor?: boolean;
}) {
  const enabled = calibration?.enabled ?? true;
  const current = calibration ?? defaultColorCalibration();
  const filters = current.filters ?? 'none';
  const sensors = oneShotColor ? COLOR_SENSORS : MONO_SENSORS;
  const sensor = sensors.some(([value]) => value === current.sensor) ? current.sensor : 'auto';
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
          {!oneShotColor && (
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
          )}
          {(oneShotColor || filters !== 'none') && (
            <label className="stack-stretch-field">
              <span>Sensor</span>
              <select
                aria-label="Sensor"
                value={sensor}
                disabled={disabled}
                onChange={(event) => onChange({
                  ...current,
                  sensor: event.target.value as Sensor,
                })}
              >
                {sensors.map(([value, label]) => <option key={value} value={value}>{label}</option>)}
              </select>
            </label>
          )}
        </div>
      )}
    </section>
  );
}
