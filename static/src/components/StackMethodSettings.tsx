import { useEffect, useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { apiClient } from '../api/client';
import type { ChoiceControl, ChoiceGroup, StackMethod } from '../api/types';
import { applies, applyPreset, applySettings, getPath, holds, isPreset, setPath } from '../utils/choices';
import { STACK_METHOD_QUERY_KEY, methodName } from '../utils/stackMethod';

type NumberControl = Extract<ChoiceControl, { kind: 'number' }>;

/** A group of choices, one of which the method has. */
function OptionsGroup({
  group,
  method,
  onChange,
}: {
  group: ChoiceGroup;
  method: StackMethod;
  onChange: (next: StackMethod) => void;
}) {
  if (group.control.kind !== 'options') return null;
  return (
    <fieldset
      className="calibration-settings-group stack-method-group"
      disabled={!applies(group, method)}
    >
      <legend>{group.legend}</legend>
      {group.help && <p className="muted stack-method-help">{group.help}</p>}
      {group.control.options.map((option) => (
        <label key={option.label} className="review-preference">
          <input
            type="radio"
            name={`stack-method-${group.key}`}
            checked={holds(method, option.sets)}
            onChange={() => onChange(applySettings(method, option.sets))}
          />
          <span>
            <span className="stack-method-label">
              {option.label}
              {option.recommended && <em className="stack-method-default"> recommended</em>}
            </span>
            <small>{option.help}</small>
          </span>
        </label>
      ))}
    </fieldset>
  );
}

/**
 * A number, such as the orientation group margin. Saved when the field
 * loses focus or Enter is pressed, not on every keystroke.
 */
function NumberGroup({
  group,
  method,
  onChange,
}: {
  group: ChoiceGroup;
  method: StackMethod;
  onChange: (next: StackMethod) => void;
}) {
  const control = group.control as NumberControl;
  const saved = Number(getPath(method, control.path) ?? control.default);
  const [draft, setDraft] = useState(String(saved));
  useEffect(() => setDraft(String(saved)), [saved]);
  const value = Number(draft);
  const valid =
    draft.trim() !== '' && Number.isFinite(value) && value >= control.minimum && value <= control.maximum;
  const commit = () => {
    if (valid && value !== saved) onChange(setPath(method, control.path, value));
    else if (!valid) setDraft(String(saved));
  };
  const unit = control.unit === '°' ? 'Degrees' : control.unit;
  return (
    <fieldset
      className="calibration-settings-group stack-method-group"
      disabled={!applies(group, method)}
    >
      <legend>{group.legend}</legend>
      <label className="review-preference">
        <input
          type="number"
          min={control.minimum}
          max={control.maximum}
          step={control.step}
          value={draft}
          aria-invalid={!valid}
          onChange={(event) => setDraft(event.target.value)}
          onBlur={commit}
          onKeyDown={(event) => {
            if (event.key === 'Enter') commit();
          }}
        />
        <span>
          {unit}, {control.minimum} to {control.maximum}
          {group.help && <small>{group.help}</small>}
        </span>
      </label>
    </fieldset>
  );
}

/**
 * The method every stack preview integrates its frames with. Server-wide,
 * saved as soon as a choice changes, and applied to the next build,
 * including automatic refreshes. Built stacks keep the method they record.
 * The choices, their labels and help come from the server, which PSF Studio
 * shares.
 */
export default function StackMethodSettings() {
  const queryClient = useQueryClient();
  const settings = useQuery({ queryKey: STACK_METHOD_QUERY_KEY, queryFn: apiClient.getStackMethod });
  const save = useMutation({
    mutationFn: apiClient.updateStackMethod,
    onSuccess: (updated) => queryClient.setQueryData(STACK_METHOD_QUERY_KEY, updated),
  });

  if (settings.isLoading) return null;
  if (settings.isError || !settings.data) {
    return (
      <div className="stack-method-settings">
        <h3>Stacking method</h3>
        <p className="muted" role="alert">Could not load the stacking method.</p>
      </div>
    );
  }

  const current = settings.data;
  const method = current.method;
  const choose = (next: StackMethod) => save.mutate(next);
  const name = methodName(method, current);

  return (
    <div className="stack-method-settings">
      <h3>Stacking method</h3>
      <p className="muted">
        How stack previews integrate their frames, on every database on this server. A change
        applies to the next build, automatic refreshes included. Stacks built before it show as
        out of date. PSF Studio offers the same choices for the pictures it stacks itself.
      </p>
      <fieldset className="calibration-settings-group stack-method-presets" disabled={save.isPending}>
        <legend>
          Preset <span className="stack-method-current">Now: {name}</span>
        </legend>
        <div className="stack-method-preset-buttons">
          {current.choices.presets.map((preset) => (
            <button
              key={preset.label}
              type="button"
              aria-pressed={isPreset(method, preset)}
              title={preset.help}
              onClick={() => choose(applyPreset(method, preset))}
            >
              {preset.label}
            </button>
          ))}
        </div>
      </fieldset>
      <fieldset className="stack-method-choices" disabled={save.isPending}>
        {current.choices.groups.map((group) =>
          group.control.kind === 'number' ? (
            <NumberGroup key={group.key} group={group} method={method} onChange={choose} />
          ) : (
            <OptionsGroup key={group.key} group={group} method={method} onChange={choose} />
          )
        )}
      </fieldset>
      {save.isError && (
        <p className="error-text" role="alert">{(save.error as Error).message}</p>
      )}
    </div>
  );
}
