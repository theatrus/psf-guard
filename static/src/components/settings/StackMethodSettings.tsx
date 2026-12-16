import { useEffect, useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { apiClient } from '../../api/client';
import type { ChoiceControl, ChoiceGroup, ChoiceList, ChoiceSection, StackMethod } from '../../api/types';
import {
  applies,
  applyPreset,
  applySettings,
  getPath,
  holds,
  isPreset,
  opensByItself,
  sectionSummary,
  setPath,
} from '../../utils/choices';
import { STACK_METHOD_QUERY_KEY, methodName } from '../../utils/stackMethod';

type NumberControl = Extract<ChoiceControl, { kind: 'number' }>;

/** The sections a person opened or closed in this browser, by key. */
const SECTIONS_KEY = 'psf-guard.stack-method.sections';

function storedSections(): Record<string, boolean> {
  try {
    const value: unknown = JSON.parse(window.localStorage.getItem(SECTIONS_KEY) ?? '{}');
    return typeof value === 'object' && value !== null ? (value as Record<string, boolean>) : {};
  } catch {
    return {};
  }
}

function storeSections(sections: Record<string, boolean>) {
  try {
    window.localStorage.setItem(SECTIONS_KEY, JSON.stringify(sections));
  } catch {
    // Private windows and blocked storage keep the sections for this page only.
  }
}

/**
 * Which sections are open: as a person last left them in this browser, or,
 * until then, open while their choices are custom. A closed section still
 * shows its choices in its summary.
 */
function useSections() {
  const [stored, setStored] = useState(storedSections);
  const update = (next: Record<string, boolean>) => {
    setStored(next);
    storeSections(next);
  };
  return {
    isOpen: (list: ChoiceList, section: ChoiceSection, method: StackMethod) =>
      stored[section.key] ?? opensByItself(list, section, method),
    toggle: (key: string, open: boolean) => update({ ...stored, [key]: open }),
  };
}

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
  const sections = useSections();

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
  const list = current.choices;
  const method = current.method;
  const choose = (next: StackMethod) => save.mutate(next);
  const name = methodName(method, current);
  const group = (choice: ChoiceGroup) =>
    choice.control.kind === 'number' ? (
      <NumberGroup key={choice.key} group={choice} method={method} onChange={choose} />
    ) : (
      <OptionsGroup key={choice.key} group={choice} method={method} onChange={choose} />
    );
  // Each section stands where its first group would, and holds its groups.
  const shown = list.groups.flatMap((choice) => {
    if (!choice.section) return [group(choice)];
    const section = list.sections.find((candidate) => candidate.key === choice.section);
    if (!section) return [group(choice)];
    const groups = list.groups.filter((candidate) => candidate.section === section.key);
    if (groups[0] !== choice) return [];
    const open = sections.isOpen(list, section, method);
    return [
      <details
        key={section.key}
        className="calibration-settings-group stack-method-section"
        open={open}
        onToggle={(event) => {
          const now = event.currentTarget.open;
          if (now !== open) sections.toggle(section.key, now);
        }}
      >
        <summary>
          {section.legend}
          {!open && (
            <span className="stack-method-section-summary">
              {sectionSummary(list, section.key, method, true)}
            </span>
          )}
        </summary>
        <div className="stack-method-choices">{groups.map(group)}</div>
      </details>,
    ];
  });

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
          {list.presets.map((preset) => (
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
        {shown}
      </fieldset>
      {save.isError && (
        <p className="error-text" role="alert">{(save.error as Error).message}</p>
      )}
    </div>
  );
}
