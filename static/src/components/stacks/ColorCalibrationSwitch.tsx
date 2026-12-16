import type { StackColorCalibration } from '../../api/types';
import { defaultColorCalibration } from './stackColorProcessing';

/** The Color calibration switch of a color composition or a one-shot-color
 *  stack's processing, with the filters and sensor whose curves predict the
 *  stars' colors. A request without settings is calibrated with the
 *  defaults, so the switch reads on until it is turned off. */
type Filters = NonNullable<StackColorCalibration['filters']>;
type Sensor = NonNullable<StackColorCalibration['sensor']>;

// Short labels; each option's title says what the set or sensor covers.
const FILTERS: [Filters, string, string][] = [
  ['none', 'None', 'Fit the stars\u2019 colors without curves'],
  ['chroma', 'Chroma LRGB', 'Chroma 27040 L, 27041 R, 27042 G, 27043 B'],
  ['antlia', 'Antlia LRGB-V Pro', 'Antlia LRGB-V Pro'],
  ['astronomik', 'Astronomik Deep-Sky RGB', 'Astronomik Deep-Sky RGB'],
  ['baader', 'Baader LRGB CMOS', 'Baader CMOS-optimized LRGB'],
  ['chroma_sloan', 'Chroma Sloan', 'Chroma Sloan: i\u2032 red, r\u2032 green, g\u2032 blue'],
];

const FROM_CAMERA: [Sensor, string, string] = [
  'auto', 'From camera', 'Found from the camera\u2019s name in the reference frame',
];

const MONO_SENSORS: [Sensor, string, string][] = [
  FROM_CAMERA,
  ['sony_imx571', 'IMX571 mono', 'ASI2600MM, QHY268M'],
  ['sony_imx455', 'IMX455 mono', 'ASI6200MM, QHY600M'],
  ['sony_imx585', 'IMX585 mono', 'ASI585MM, Uranus-M'],
  ['sony_imx533', 'IMX533 mono', 'ASI533MM'],
];

const COLOR_SENSORS: [Sensor, string, string][] = [
  FROM_CAMERA,
  ['sony_imx571_color', 'IMX571 color', 'ASI2600MC, QHY268C'],
  ['sony_imx455_color', 'IMX455 color', 'ASI6200MC, QHY600C'],
  ['sony_imx585_color', 'IMX585 color', 'ASI585MC, Uranus-C'],
  ['sony_imx533_color', 'IMX533 color', 'ASI533MC, Saturn-C'],
  ['sony_imx294_color', 'IMX294 color', 'ASI294MC, Artemis-C'],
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
            <span>LRGB filters</span>
            <select
              aria-label="LRGB filters"
              value={filters}
              disabled={disabled}
              onChange={(event) => onChange({
                ...current,
                filters: event.target.value as Filters,
              })}
            >
              {FILTERS.map(([value, label, title]) => (
                <option key={value} value={value} title={title}>{label}</option>
              ))}
            </select>
          </label>
          )}
          {!oneShotColor && filters === 'none' && (
            <p className="processing-setups-hint">
              Without LRGB filters, the colors stay as the camera recorded them. Choose the
              filters to convert them to sRGB.
            </p>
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
                {sensors.map(([value, label, title]) => (
                  <option key={value} value={value} title={title}>{label}</option>
                ))}
              </select>
            </label>
          )}
        </div>
      )}
    </section>
  );
}
