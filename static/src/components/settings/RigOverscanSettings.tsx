import { useEffect, useState } from 'react';
import { useMutation, useQueryClient } from '@tanstack/react-query';
import { apiClient } from '../../api/client';
import type {
  CalibrationRigSettings as RigSettings,
  CalibrationSettings,
  OverscanLevel,
  RigOverscan,
} from '../../api/types';
import { invalidateCalibrationViews } from '../../utils/calibrationQueries';

/** The most overscan regions a rig may set, as the server allows. */
const MAX_REGIONS = 4;

const LEVELS: { value: OverscanLevel; label: string }[] = [
  { value: 'frame', label: 'One median per frame' },
  { value: 'row', label: 'One median per row' },
  { value: 'column', label: 'One median per column' },
];

interface Draft {
  image: string;
  /** One FITS section per line. */
  bias: string;
  level: OverscanLevel;
  hideInViewer: boolean;
}

function draftOf(overscan: RigOverscan | undefined): Draft {
  return {
    image: overscan?.image ?? '',
    bias: (overscan?.bias ?? []).join('\n'),
    level: overscan?.level ?? 'frame',
    hideInViewer: overscan?.hide_in_viewer ?? true,
  };
}

function regionsOf(text: string): string[] {
  return text
    .split('\n')
    .map((line) => line.trim())
    .filter((line) => line.length > 0);
}

function sameDraft(left: Draft, right: Draft): boolean {
  return (
    left.image.trim() === right.image.trim() &&
    regionsOf(left.bias).join('\n') === regionsOf(right.bias).join('\n') &&
    left.level === right.level &&
    left.hideInViewer === right.hideInViewer
  );
}

/**
 * A rig's overscan: the optical area its frames keep for calibration and
 * stacking, and the overscan regions whose level is subtracted. The setting
 * applies to every frame from the rig's camera at its frame size and
 * binning.
 */
export default function RigOverscanSettings({ rig }: { rig: RigSettings }) {
  const queryClient = useQueryClient();
  const saved = draftOf(rig.overscan);
  const [draft, setDraft] = useState<Draft>(saved);
  const savedKey = JSON.stringify(rig.overscan ?? null);
  useEffect(() => {
    setDraft(draftOf(rig.overscan));
    // Start again from the saved setting only when it changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [savedKey]);

  const settled = (updated: CalibrationSettings) => {
    queryClient.setQueryData(['calibration-settings'], updated);
    invalidateCalibrationViews(queryClient);
    // Grid, Detail and Comparison draw the optical area from the image list.
    void queryClient.invalidateQueries({ queryKey: ['db'] });
  };
  const save = useMutation({
    mutationFn: (overscan: RigOverscan) =>
      apiClient.updateRigOverscan(rig.rig_uuid, { name: rig.name, ...overscan }),
    onSuccess: settled,
  });
  const remove = useMutation({
    mutationFn: () => apiClient.deleteRigOverscan(rig.rig_uuid),
    onSuccess: settled,
  });
  const busy = save.isPending || remove.isPending;
  const sensor = rig.sensor;
  const regions = regionsOf(draft.bias);
  const tooMany = regions.length > MAX_REGIONS;
  const dirty = !sameDraft(draft, saved) || !rig.overscan;
  const canSave = !!sensor && draft.image.trim().length > 0 && !tooMany && dirty && !busy;
  const id = `rig-overscan-${rig.rig_uuid}`;
  const error = (save.error ?? remove.error) as Error | null;

  return (
    <section className="rig-overscan" aria-labelledby={`${id}-title`}>
      <h4 id={`${id}-title`}>Overscan</h4>
      {sensor ? (
        <p className="calibration-group-note">
          If {rig.camera ? <strong>{rig.camera}</strong> : 'this camera'} reads out overscan, enter its optical area and
          overscan regions. Calibration and stacking keep only the optical area of each {sensor.width}×{sensor.height}{' '}
          frame at bin {sensor.binning_x}×{sensor.binning_y} from this camera, whatever the telescope, and subtract the
          overscan level first. Quality scans still read the whole file. When this rig has no setting, PSF Guard uses
          the frame&apos;s TRIMSEC and BIASSEC headers, if it has them.
        </p>
      ) : (
        <p className="calibration-group-note">
          This rig&apos;s frames record no frame size, so overscan cannot be set for it.
        </p>
      )}
      <fieldset
        className="calibration-settings-group calibration-matching-group"
        disabled={!sensor || busy}
        aria-label="Overscan"
      >
        <label className="review-preference" htmlFor={`${id}-image`}>
          <span>
            Optical area
            <small>
              The pixels calibration and stacking keep, as a FITS section counted from 1: [x1:x2,y1:y2].
            </small>
          </span>
          <input
            id={`${id}-image`}
            type="text"
            className="rig-overscan-section"
            spellCheck={false}
            placeholder={sensor ? `[1:${sensor.width},1:${sensor.height}]` : '[x1:x2,y1:y2]'}
            value={draft.image}
            onChange={(event) => setDraft((current) => ({ ...current, image: event.target.value }))}
          />
        </label>
        <label className="review-preference" htmlFor={`${id}-bias`}>
          <span>
            Overscan regions
            <small>
              Pixels no light reaches, one FITS section per line, up to {MAX_REGIONS}. Their level is subtracted from the
              optical area. Leave this empty to trim frames without subtracting a level.
            </small>
          </span>
          <textarea
            id={`${id}-bias`}
            className="rig-overscan-section"
            spellCheck={false}
            rows={2}
            placeholder="[x1:x2,y1:y2]"
            value={draft.bias}
            aria-invalid={tooMany || undefined}
            onChange={(event) => setDraft((current) => ({ ...current, bias: event.target.value }))}
          />
        </label>
        {tooMany && <p className="error-text">Enter at most {MAX_REGIONS} overscan regions.</p>}
        <label className="review-preference" htmlFor={`${id}-level`}>
          <span>
            Overscan level
            <small>
              How the level is measured. Per row or per column follows bias that drifts across the readout; a row or
              column with no overscan pixels uses the frame median.
            </small>
          </span>
          <select
            id={`${id}-level`}
            value={draft.level}
            disabled={regions.length === 0}
            onChange={(event) =>
              setDraft((current) => ({ ...current, level: event.target.value as OverscanLevel }))
            }
          >
            {LEVELS.map((level) => (
              <option key={level.value} value={level.value}>
                {level.label}
              </option>
            ))}
          </select>
        </label>
        <label className="review-preference">
          <span>
            Hide overscan in the viewer
            <small>Grid, Detail and Comparison draw only the optical area of this rig&apos;s frames.</small>
          </span>
          <input
            type="checkbox"
            checked={draft.hideInViewer}
            onChange={(event) => setDraft((current) => ({ ...current, hideInViewer: event.target.checked }))}
          />
        </label>
      </fieldset>
      <p className="calibration-group-note">
        After you save, the next master build and stack for this rig use the new setting. Existing masters and stacks
        stay as they are until then.
      </p>
      {error && (
        <p className="error-text" role="alert">
          {error.message}
        </p>
      )}
      <div className="settings-actions">
        <button
          type="button"
          className="save-button"
          disabled={!canSave}
          onClick={() =>
            save.mutate({
              image: draft.image.trim(),
              bias: regions,
              level: draft.level,
              hide_in_viewer: draft.hideInViewer,
            })
          }
        >
          {save.isPending ? 'Saving…' : 'Save overscan'}
        </button>
        <button
          type="button"
          className="calibration-rig-reset"
          disabled={busy || !rig.overscan}
          onClick={() => remove.mutate()}
        >
          Remove overscan
        </button>
      </div>
    </section>
  );
}
