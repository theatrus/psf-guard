import { Plus, X } from 'lucide-react';
import type { FusedMemberView, SkyCover } from '../../api/types';
import { addRow, pick, type FusionForm } from './fusionDraft';

const COVERS: { value: SkyCover; label: string; help: string }[] = [
  { value: 'one_frame', label: "One telescope's frame", help: 'The stack is as large as the frame of the telescope that adds the most.' },
  { value: 'all_sky', label: 'All the sky', help: 'The stack covers everything any telescope recorded. Its edges come from fewer telescopes.' },
];

const isUnlisted = (rig: FusedMemberView, pick: string | null) =>
  pick !== null && !rig.targets.some((target) => target.target === pick);

/** The name, the sky and the matched targets of a fused project. */
export default function FusedProjectForm({ form, onChange, disabled }: {
  form: FusionForm;
  onChange: (form: FusionForm) => void;
  disabled: boolean;
}) {
  return (
    <fieldset className="fusion-form" disabled={disabled}>
      <label className="fusion-field">
        <span>Name</span>
        <input value={form.name} maxLength={200} onChange={(event) => onChange({ ...form, name: event.target.value })} />
      </label>
      <label className="fusion-field">
        <span>Sky to cover</span>
        <select value={form.cover} onChange={(event) => onChange({ ...form, cover: event.target.value as SkyCover })}>
          {COVERS.map((cover) => <option key={cover.value} value={cover.value}>{cover.label}</option>)}
        </select>
        <small>{COVERS.find((cover) => cover.value === form.cover)?.help}</small>
      </label>
      <label className="fusion-check">
        <input
          type="checkbox"
          checked={form.mosaic}
          onChange={(event) => onChange({ ...form, mosaic: event.target.checked })}
        />
        <span>
          One mosaic
          <small>Each row is a panel. PSF Guard joins all the panels into one stack for each filter.</small>
        </span>
      </label>
      <div className="fusion-targets-scroll">
        <table className="fusion-targets">
          <caption>Match the targets that show the same sky. Each row becomes {form.mosaic ? 'a panel' : 'its own stacks'}.</caption>
          <thead>
            <tr>
              <th scope="col">{form.mosaic ? 'Panel' : 'Target'}</th>
              {form.rigs.map((rig) => (
                <th scope="col" key={`${rig.member.catalog}:${rig.member.project}`}>
                  {rig.member.catalog_name}
                  <small>{rig.member.project_name}</small>
                </th>
              ))}
              <th scope="col"><span className="visually-hidden">Remove</span></th>
            </tr>
          </thead>
          <tbody>
            {form.rows.map((row, at) => (
              <tr key={row.key}>
                <td>
                  <input
                    aria-label={`Name of row ${at + 1}`}
                    value={row.name}
                    maxLength={200}
                    onChange={(event) => onChange({
                      ...form,
                      rows: form.rows.map((other) => (other === row ? { ...row, name: event.target.value } : other)),
                    })}
                  />
                </td>
                {form.rigs.map((rig, rigAt) => (
                  <td key={`${rig.member.catalog}:${rig.member.project}`}>
                    <select
                      aria-label={`${rig.member.catalog_name} target for ${row.name || `row ${at + 1}`}`}
                      value={row.picks[rigAt] ?? ''}
                      onChange={(event) => onChange(pick(form, row.key, rigAt, event.target.value || null))}
                    >
                      <option value="">None</option>
                      {isUnlisted(rig, row.picks[rigAt]) && <option value={row.picks[rigAt]!}>Cannot be read now</option>}
                      {rig.targets.map((target) => <option key={target.target} value={target.target}>{target.name}</option>)}
                    </select>
                  </td>
                ))}
                <td>
                  <button
                    type="button"
                    className="fusion-icon-button"
                    aria-label={`Remove ${row.name || `row ${at + 1}`}`}
                    title="Remove this row"
                    onClick={() => onChange({ ...form, rows: form.rows.filter((other) => other !== row) })}
                  >
                    <X size={14} aria-hidden="true" />
                  </button>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      <button type="button" className="header-button fusion-add-row" onClick={() => onChange(addRow(form))}>
        <Plus size={14} aria-hidden="true" /> Add a row
      </button>
    </fieldset>
  );
}
