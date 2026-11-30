import { useEffect, useId, useState } from 'react';
import type { ReactNode } from 'react';
import type {
  StudioEditCommand,
  StudioPictureTree,
  StudioTreeRow,
} from '../../api/types';
import {
  LAYER_CONTROLS,
  OPACITY_CONTROL,
  PICTURE_CONTROLS,
  PICTURE_STEPS,
  RANGE_MASK_CONTROLS,
  controlOf,
  formatSliderValue,
  isSliderKey,
  sliderPosition,
  sliderValueAfterKey,
  sliderValueAt,
  stepControl,
} from '../../api/stepControls';
import type { ChoiceControl, SliderControl, StepControl } from '../../api/stepControls';
import { isLayerRow } from './rows';

/** Sends an edit. `moving` is set while a slider moves, so the page waits
 *  for it to rest before it asks the server. */
export type SendEdit = (command: StudioEditCommand, moving?: boolean) => void;

interface SliderProps {
  control: SliderControl;
  value: number;
  /** The label when it differs from the control's, and what follows it in
   *  place of the value. */
  label?: string;
  shownValue?: string;
  disabled: boolean;
  /** Whether an edit of the page is on its way to the server. */
  busy: boolean;
  onChange: (value: number) => void;
}

/**
 * One slider of a control: its label with its value, as PSF Studio's
 * sliders read. While it moves it shows the value under the thumb; once
 * the server has answered it shows the value the server holds, which may
 * be held to the control's range or to the step's other settings.
 *
 * A slider that goes by ratio is a track of 1,000 positions, which the
 * pointer moves along. Its keys are handled here: a native range input
 * moves one position on a key, which is often less than the control's step
 * and rounds back to the value it had. A screen reader is given the value
 * as the label shows it, not the position.
 */
function Slider({ control, value, label, shownValue, disabled, busy, onChange }: SliderProps) {
  const id = useId();
  const [moved, setMoved] = useState<number | null>(null);
  useEffect(() => {
    if (!busy) setMoved(null);
  }, [busy, value]);
  const shown = moved ?? value;
  const byRatio = control.by_ratio && control.min > 0;
  const words = moved === null && shownValue ? shownValue : formatSliderValue(control, shown);
  const move = (next: number) => {
    setMoved(next);
    onChange(next);
  };
  return (
    <div className="studio-picture-slider">
      <label htmlFor={id}>
        <span>{label ?? control.label}</span>
        <output htmlFor={id}>{words}</output>
      </label>
      <input
        id={id}
        type="range"
        min={byRatio ? 0 : control.min}
        max={byRatio ? 1000 : control.max}
        step={byRatio ? 1 : control.step}
        value={byRatio ? sliderPosition(control, shown) : shown}
        aria-valuetext={words}
        disabled={disabled}
        onChange={(event) => {
          const raw = Number(event.target.value);
          move(byRatio ? sliderValueAt(control, raw) : raw);
        }}
        onKeyDown={byRatio ? (event) => {
          if (!isSliderKey(event.key) || event.altKey || event.ctrlKey || event.metaKey) return;
          // The browser's own move by one position is replaced.
          event.preventDefault();
          const next = sliderValueAfterKey(control, shown, event.key);
          if (next !== shown) move(next);
        } : undefined}
      />
    </div>
  );
}

function Choice({
  control, value, disabled, onChange,
}: { control: ChoiceControl; value: string; disabled: boolean; onChange: (value: string) => void }) {
  const id = useId();
  // The server lists a control only when it is shown. A choice offered only
  // on some steps, such as a layered stretch on an input's first Stretch
  // step, is refused by the server with the reason when it does not apply.
  return (
    <div className="studio-picture-choice">
      <label htmlFor={id}>{control.label}</label>
      <select id={id} value={value} disabled={disabled} onChange={(event) => onChange(event.target.value)}>
        {control.choices.map((choice) => (
          <option key={choice.value} value={choice.value}>{choice.label}</option>
        ))}
      </select>
    </div>
  );
}

function Switch({
  label, on, disabled, onChange,
}: { label: string; on: boolean; disabled: boolean; onChange: (on: boolean) => void }) {
  return (
    <div className="studio-picture-choice">
      <span>{label}</span>
      <button
        type="button"
        role="switch"
        className="studio-picture-switch"
        aria-checked={on}
        aria-label={label}
        disabled={disabled}
        onClick={() => onChange(!on)}
      >
        {on ? 'On' : 'Off'}
      </button>
    </div>
  );
}

/** A tone curve, drawn as it is: its points are edited in PSF Studio. */
function CurvePoints({ points }: { points: [number, number][] }) {
  const all: [number, number][] = [[0, 0], ...points, [1, 1]];
  const path = all.map(([x, y], at) => `${at === 0 ? 'M' : 'L'}${(x * 100).toFixed(1)} ${(100 - y * 100).toFixed(1)}`).join(' ');
  return (
    <figure className="studio-picture-curve">
      <svg viewBox="0 0 100 100" role="img" aria-label={`Tone curve with ${points.length === 1 ? '1 point' : `${points.length} points`}`}>
        <path d={path} />
        {points.map(([x, y]) => (
          <circle key={`${x}-${y}`} cx={x * 100} cy={100 - y * 100} r="2" />
        ))}
      </svg>
      <figcaption className="muted">
        {points.length === 0 ? 'No points' : points.length === 1 ? '1 point' : `${points.length} points`}
      </figcaption>
    </figure>
  );
}

interface StudioPictureControlsProps {
  tree: StudioPictureTree;
  row: StudioTreeRow;
  canWrite: boolean;
  /** Whether no edit is taken for now: a save is on its way. */
  locked: boolean;
  busy: boolean;
  send: SendEdit;
  /** **Open in PSF Studio**, for what is edited there. */
  openInStudio: ReactNode;
}

/**
 * The selected row's controls: the ones the server lists for it, each
 * drawn from its entry in the control schema, which PSF Studio's inspector
 * reads too. What the row has that is edited in PSF Studio is listed under
 * the controls.
 */
export default function StudioPictureControls({
  tree, row, canWrite, locked, busy, send, openInStudio,
}: StudioPictureControlsProps) {
  const edit = row.edit;
  const disabled = !canWrite || locked;
  const recipe = tree.recipes.find((offered) => offered.chosen)?.name ?? '';
  const palette = tree.palettes.find((offered) => offered.chosen)?.name ?? '';
  const [adding, setAdding] = useState(PICTURE_STEPS[0] ?? '');
  const isFinal = row.row === 'final';
  const isCombined = row.row === 'combined';

  const stepControlRows: ReactNode[] = [];
  let heading: string | undefined;
  for (const shown of edit.controls) {
    const control: StepControl | undefined = edit.operation
      ? stepControl(edit.operation, shown.id)
      : undefined;
    if (!control || !edit.step) continue;
    if (control.heading !== heading) {
      heading = control.heading;
      if (heading) stepControlRows.push(<h4 key={`heading-${heading}-${shown.id}`}>{heading}</h4>);
    }
    const step = edit.step;
    const set = (value: number | string | boolean, moving = false) =>
      send({ command: 'set_step_setting', step, path: control.path, value }, moving);
    if (control.kind === 'slider') {
      stepControlRows.push(
        <Slider
          key={shown.id}
          control={control}
          value={typeof shown.value === 'number' ? shown.value : control.min}
          disabled={disabled}
          busy={busy}
          onChange={(value) => set(value, true)}
        />,
      );
    } else if (control.kind === 'choice') {
      stepControlRows.push(
        <Choice
          key={shown.id}
          control={control}
          value={typeof shown.value === 'string' ? shown.value : ''}
          disabled={disabled}
          onChange={(value) => set(value)}
        />,
      );
    } else {
      stepControlRows.push(
        <Switch
          key={shown.id}
          label={control.label}
          on={shown.value === true}
          disabled={disabled}
          onChange={(on) => set(on)}
        />,
      );
    }
  }

  const blend = controlOf(LAYER_CONTROLS, 'blend');
  const picture = edit.picture;
  const [hdr, headroom, knee] = ['hdr', 'headroom', 'hdr_knee'].map((id) => controlOf(PICTURE_CONTROLS, id));
  const [from, to, softness] = ['low', 'high', 'feather'].map((id) => controlOf(RANGE_MASK_CONTROLS, id));
  const mask = edit.range_mask;

  return (
    <aside className="studio-picture-controls" aria-label={`Controls of ${row.name}`}>
      <header>
        <h3>{row.name}</h3>
        <p className="muted">{row.words}</p>
        {row.notes.map((note) => (
          <p key={note} className="studio-picture-note">{note}</p>
        ))}
      </header>

      {row.on !== undefined && (
        <Switch
          label={isLayerRow(row) ? 'Shown' : 'On'}
          on={row.on}
          disabled={disabled}
          onChange={(on) => {
            if (isLayerRow(row) && edit.layer) send({ command: 'set_layer_enabled', layer: edit.layer, enabled: on });
            else if (edit.step) send({ command: 'set_step_enabled', step: edit.step, enabled: on });
          }}
        />
      )}

      {picture && hdr && (
        <>
          <Switch
            label={hdr.label}
            on={picture.hdr}
            disabled={disabled}
            onChange={(on) => send({ command: 'set_hdr', on })}
          />
          {picture.hdr && headroom?.kind === 'slider' && (
            <Slider
              control={headroom}
              value={picture.headroom}
              disabled={disabled}
              busy={busy}
              onChange={(stops) => send({ command: 'set_headroom', stops }, true)}
            />
          )}
          {picture.hdr && knee?.kind === 'slider' && (
            <Slider
              control={knee}
              value={picture.hdr_knee}
              disabled={disabled}
              busy={busy}
              onChange={(value) => send({ command: 'set_knee', knee: value }, true)}
            />
          )}
        </>
      )}

      {stepControlRows}

      {edit.curve_points && <CurvePoints points={edit.curve_points} />}

      {edit.opacity !== undefined && (
        <Slider
          control={OPACITY_CONTROL}
          value={edit.opacity}
          disabled={disabled}
          busy={busy}
          onChange={(opacity) => {
            if (edit.layer) send({ command: 'set_layer_opacity', layer: edit.layer, opacity }, true);
            else if (edit.step) send({ command: 'set_step_opacity', step: edit.step, opacity }, true);
          }}
        />
      )}

      {edit.blend !== undefined && edit.layer && blend?.kind === 'choice' && (
        <Choice
          control={blend}
          value={edit.blend}
          disabled={disabled}
          onChange={(value) => send({ command: 'set_layer_blend', layer: edit.layer!, blend: value })}
        />
      )}

      {mask && from?.kind === 'slider' && to?.kind === 'slider' && softness?.kind === 'slider' && (
        <>
          <h4>Mask by brightness</h4>
          <Slider
            control={from}
            value={mask.from}
            disabled={disabled}
            busy={busy}
            onChange={(value) => send({ command: 'set_range_mask', of: mask.of, from: value }, true)}
          />
          <Slider
            control={to}
            value={mask.to ?? to.max}
            shownValue={mask.to === null ? 'the brightest' : undefined}
            disabled={disabled}
            busy={busy}
            onChange={(value) => send({ command: 'set_range_mask', of: mask.of, to: value }, true)}
          />
          <Slider
            control={softness}
            value={mask.softness}
            disabled={disabled}
            busy={busy}
            onChange={(value) => send({ command: 'set_range_mask', of: mask.of, softness: value }, true)}
          />
          <p className="muted">
            Applies only where the brightness is between From and To, fading out over Softness beyond them.
          </p>
        </>
      )}

      {isCombined && (
        <>
          <div className="studio-picture-choice">
            <label htmlFor="studio-picture-recipe">Recipe</label>
            <select
              id="studio-picture-recipe"
              value={recipe}
              disabled={disabled || tree.recipes.length === 0}
              onChange={(event) => {
                if (event.target.value) send({ command: 'choose_recipe', name: event.target.value });
              }}
            >
              {/* Shown only while the picture follows no recipe. It cannot
                  be chosen: a recipe is replaced by another, not removed. */}
              {recipe === '' && <option value="" disabled>No recipe chosen</option>}
              {tree.recipes.map((offered) => (
                <option key={offered.name} value={offered.name} title={offered.help}>{offered.name}</option>
              ))}
            </select>
          </div>
          <p className="muted">
            A recipe replaces the layers that show inputs, and every group, with its parts. Adjustment layers stay.
          </p>
          <div className="studio-picture-choice">
            <label htmlFor="studio-picture-palette">Palette</label>
            <select
              id="studio-picture-palette"
              value={palette}
              disabled={disabled || tree.palettes.length === 0}
              onChange={(event) => {
                if (event.target.value) send({ command: 'choose_palette', name: event.target.value });
              }}
            >
              {palette === '' && <option value="" disabled>No palette chosen</option>}
              {tree.palettes.map((offered) => (
                <option key={offered.name} value={offered.name}>{offered.name}</option>
              ))}
            </select>
          </div>
          <p className="muted">A palette replaces the layers it made. Layers you added stay.</p>
        </>
      )}

      {isFinal && canWrite && (
        <div className="studio-picture-add">
          <label htmlFor="studio-picture-add-step">Step to add</label>
          <select
            id="studio-picture-add-step"
            value={adding}
            disabled={disabled}
            onChange={(event) => setAdding(event.target.value)}
          >
            {PICTURE_STEPS.map((name) => (
              <option key={name} value={name}>{name}</option>
            ))}
          </select>
          <button
            type="button"
            className="stack-preview-card-action"
            disabled={disabled}
            onClick={() => send({ command: 'add_picture_step', operation: adding })}
            title="Adds the step on top of every layer, with the settings PSF Studio starts it with."
          >
            Add step
          </button>
        </div>
      )}

      {edit.removable && edit.step && canWrite && (
        <button
          type="button"
          className="stack-preview-card-action remove-button"
          disabled={disabled}
          onClick={() => send({ command: 'remove_picture_step', step: edit.step! })}
          title="Removes the step from the picture. The saved revision keeps it until you save."
        >
          Remove step
        </button>
      )}

      {edit.in_studio.length > 0 && (
        <section className="studio-picture-in-studio" aria-label="Edited in PSF Studio">
          <h4>Edited in PSF Studio</h4>
          <ul>
            {edit.in_studio.map((sentence) => (
              <li key={sentence}>{sentence}</li>
            ))}
          </ul>
          {openInStudio}
        </section>
      )}
    </aside>
  );
}
