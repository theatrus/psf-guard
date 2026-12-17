import { useEffect, useState } from 'react';
import { useMutation, useQueryClient } from '@tanstack/react-query';
import { apiClient } from '../../api/client';
import type {
  CalibrationRigSettings as RigSettings,
  CalibrationSettings,
  ControlChoice,
  FilterChoices,
  FilterSets,
} from '../../api/types';

const SETS: { key: keyof FilterSets; label: string }[] = [
  { key: 'lrgb', label: 'LRGB filters' },
  { key: 'narrowband', label: 'Narrowband filters' },
];

/** The sets a person picked, without those left unset. */
function picked(draft: FilterSets): FilterSets {
  return Object.fromEntries(
    SETS.filter(({ key }) => draft[key]).map(({ key }) => [key, draft[key]]),
  );
}

function FilterSelect({
  label, value, choices, disabled, onChange,
}: {
  label: string;
  value: string | undefined;
  choices: ControlChoice[];
  disabled: boolean;
  onChange: (value: string | undefined) => void;
}) {
  return (
    <label className="review-preference">
      <span>{label}</span>
      <select
        value={value ?? ''}
        disabled={disabled}
        onChange={(event) => onChange(event.target.value || undefined)}
      >
        <option value="">Not set</option>
        {choices.map((choice) => (
          <option key={choice.value} value={choice.value}>{choice.label}</option>
        ))}
      </select>
    </label>
  );
}

/**
 * The filters a rig's images are taken through. New stacks record them, and
 * a new PSF Studio picture starts its color calibration with them.
 */
export default function RigFilterSettings({ rig, choices }: { rig: RigSettings; choices: FilterChoices }) {
  const queryClient = useQueryClient();
  const saved = rig.filters ?? {};
  const [draft, setDraft] = useState<FilterSets>(saved);
  useEffect(() => {
    setDraft({ lrgb: saved.lrgb, narrowband: saved.narrowband });
  }, [saved.lrgb, saved.narrowband]);

  const save = useMutation({
    mutationFn: (filters: FilterSets) =>
      apiClient.updateRigFilters(rig.rig_uuid, { name: rig.name, ...filters }),
    onSuccess: (updated: CalibrationSettings) =>
      queryClient.setQueryData(['calibration-settings'], updated),
  });
  const dirty = SETS.some(({ key }) => draft[key] !== saved[key]);
  const id = `rig-filters-${rig.rig_uuid}`;

  return (
    <section className="rig-overscan" aria-labelledby={`${id}-title`}>
      <h4 id={`${id}-title`}>Filters</h4>
      <p className="calibration-group-note">
        New PSF Studio pictures start their color calibration with these filters. Stacks built after you save record
        them too. Pictures you already have keep their own choice.
      </p>
      <fieldset
        className="calibration-settings-group calibration-matching-group"
        disabled={save.isPending}
        aria-label="Filters"
      >
        {SETS.map(({ key, label }) => (
          <FilterSelect
            key={key}
            label={label}
            value={draft[key]}
            choices={choices[key]}
            disabled={save.isPending}
            onChange={(value) => setDraft((current) => ({ ...current, [key]: value }))}
          />
        ))}
      </fieldset>
      {save.isError && (
        <p className="error-text" role="alert">{(save.error as Error).message}</p>
      )}
      <div className="settings-actions">
        <button
          type="button"
          className="save-button"
          disabled={!dirty || save.isPending}
          onClick={() => save.mutate(picked(draft))}
        >
          {save.isPending ? 'Saving…' : 'Save filters'}
        </button>
      </div>
    </section>
  );
}
