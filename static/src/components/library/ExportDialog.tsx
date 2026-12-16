import { useState } from 'react';
import { apiClient } from '../../api/client';
import type { ExportChoice, ExportLayout, ExportPlacement, WbppOptions } from '../../api/types';
import { DEFAULT_WBPP_OPTIONS } from '../../api/types';
import Dialog from '../shared/Dialog';
import WbppOptionsFields from './WbppOptionsFields';
import PathField from '../shared/PathField';

/** One export the user has asked for, awaiting its layout choice. */
export interface ExportRequest {
  dbId: string;
  scope: { project_id?: number; target_id?: number };
  label: string;
  /**
   * Which affordance applies: `local` picks a folder through the native
   * picker (desktop), `server` runs in the server's export directory,
   * `download` streams a zip.
   */
  kind: 'local' | 'server' | 'download';
}

interface ExportDialogProps {
  request: ExportRequest;
  /** What the layout choice starts from, per the settings panel. */
  defaultLayout: ExportLayout;
  /** What the WBPP settings start from, per the settings panel. */
  defaultWbpp?: WbppOptions;
  /**
   * The folder the database's image directories share, as the server sees
   * it: what a referenced export names frames below unless told otherwise.
   */
  sourceRoot?: string;
  busy: boolean;
  onClose: () => void;
  /** Runs the local or server export with the chosen options. */
  onConfirm: (choice: ExportChoice) => void;
}

const LAYOUT_HELP: Record<ExportLayout, string> = {
  standard:
    'Grouped by target: <target>/LIGHT/<filter>, with BIAS, DARK and DARKFLAT at the root.',
  wbpp: 'One folder per frame type, with dark flats among the darks, ready for WeightedBatchPreprocessing. Includes run-wbpp scripts.',
};

interface PlacementOption {
  value: ExportPlacement;
  label: string;
  help: string;
}

/** What the server export offers: it clones where it can and copies elsewhere. */
const SERVER_PLACEMENTS: PlacementOption[] = [
  {
    value: 'reflink',
    label: 'Copy',
    help: 'A clone where the filesystem supports it, a copy elsewhere. The export stands on its own.',
  },
  {
    value: 'symlink',
    label: 'Link to the originals',
    help: 'Symbolic links, so the tree costs no space and can point at a network mount. Whatever reads it must see the originals at the same paths.',
  },
  {
    value: 'reference',
    label: 'Reference in place',
    help: 'Copies nothing. A run-wbpp.js PixInsight script points to every frame where it already is and tells WBPP which flats to use for each light. Needs the WBPP layout.',
  },
];

/** What the desktop export offers: it hardlinks on the same drive by default. */
const LOCAL_PLACEMENTS: PlacementOption[] = [
  {
    value: 'hardlink',
    label: 'Copy',
    help: 'A hard link on the same drive, a copy elsewhere. The export stands on its own.',
  },
  SERVER_PLACEMENTS[1],
  SERVER_PLACEMENTS[2],
];

/** What a zip download offers: the frames, or only the scripts that name them. */
const DOWNLOAD_PLACEMENTS: PlacementOption[] = [
  {
    value: 'copy',
    label: 'Zip of the frames',
    help: 'Every frame and the run-wbpp scripts, laid out for WBPP.',
  },
  {
    value: 'reference',
    label: 'Scripts only',
    help: 'A small zip with run-wbpp.js and its launchers, pointing to every frame where it already is on the server\u2019s storage, with each night\u2019s flats matched to its lights. Needs the WBPP layout.',
  },
];

/**
 * The choices made at export time. Every export affordance funnels through
 * here so the choice is per export, not a page-wide mode.
 */
export default function ExportDialog({
  request,
  defaultLayout,
  defaultWbpp = DEFAULT_WBPP_OPTIONS,
  sourceRoot,
  busy,
  onClose,
  onConfirm,
}: ExportDialogProps) {
  const [layout, setLayout] = useState<ExportLayout>(defaultLayout);
  const [wbpp, setWbpp] = useState<WbppOptions>(defaultWbpp);
  // Ungraded lights are what a fresh night mostly is, and the stack previews
  // include them, so an export does too unless told otherwise.
  const [includePending, setIncludePending] = useState(true);
  const [includeCalibration, setIncludeCalibration] = useState(true);
  const placements =
    request.kind === 'local'
      ? LOCAL_PLACEMENTS
      : request.kind === 'server'
        ? SERVER_PLACEMENTS
        : DOWNLOAD_PLACEMENTS;
  const [placement, setPlacement] = useState<ExportPlacement>(
    placements[0]?.value ?? 'copy'
  );
  const [localRoot, setLocalRoot] = useState(sourceRoot ?? '');
  const [remoteRoot, setRemoteRoot] = useState('');
  // Referencing frames in place only produces the runner, which the standard
  // layout has none of.
  const referenceUnavailable = layout !== 'wbpp';
  const effectivePlacement =
    placement === 'reference' && referenceUnavailable ? placements[0].value : placement;

  const confirmLabel =
    request.kind === 'local'
      ? 'Choose folder…'
      : request.kind === 'server'
        ? 'Start export'
        : 'Download zip';

  const choice = (): ExportChoice => ({
    layout,
    include_pending: includePending,
    ...(includeCalibration ? {} : { exclude_calibration: true }),
    placement: effectivePlacement,
    ...(layout === 'wbpp' ? { wbpp } : {}),
    ...(effectivePlacement === 'reference' && localRoot.trim()
      ? { local_root: localRoot.trim() }
      : {}),
    ...(effectivePlacement === 'reference' && remoteRoot.trim()
      ? { remote_root: remoteRoot.trim() }
      : {}),
  });

  return (
    <Dialog
      open
      title={`Export ${request.label}`}
      onClose={onClose}
      className="export-dialog"
      footer={
        <>
          <button type="button" className="header-button" onClick={onClose}>
            Cancel
          </button>
          {request.kind === 'download' ? (
            <a
              className="action-button export-dialog-download"
              href={apiClient.exportDownloadUrl(request.dbId, { ...request.scope, ...choice() })}
              onClick={onClose}
            >
              {confirmLabel}
            </a>
          ) : (
            <button
              type="button"
              className="action-button"
              disabled={busy}
              onClick={() => onConfirm(choice())}
            >
              {confirmLabel}
            </button>
          )}
        </>
      }
    >
      <p className="export-dialog-scope">
        {includePending ? 'Accepted and ungraded' : 'Accepted'} lights
        {includeCalibration
          ? ' and their calibration frames; rejects excluded. Each night\u2019s flats keep their own folder beside the lights they calibrate.'
          : '; rejects excluded. No calibration frames.'}
      </p>
      <label className="export-dialog-option">
        <input
          type="checkbox"
          checked={includePending}
          onChange={(event) => setIncludePending(event.target.checked)}
        />
        <span>
          <strong>Include ungraded lights</strong>
          <small>Frames the grader has not judged yet, as the stack previews do.</small>
        </span>
      </label>
      <label className="export-dialog-option">
        <input
          type="checkbox"
          checked={includeCalibration}
          onChange={(event) => setIncludeCalibration(event.target.checked)}
        />
        <span>
          <strong>Include calibration frames</strong>
          <small>
            Flats, darks, dark flats and bias frames that match the lights. Turn this off to
            export the lights alone and calibrate them with your own masters.
          </small>
        </span>
      </label>
      <fieldset className="export-layout-options">
        <legend>Layout</legend>
        {(['standard', 'wbpp'] as const).map((option) => (
          <label key={option} className="export-layout-option">
            <input
              type="radio"
              name="export-layout"
              value={option}
              checked={layout === option}
              onChange={() => setLayout(option)}
            />
            <span>
              <strong>{option === 'wbpp' ? 'WBPP' : 'Grouped by target'}</strong>
              <small>{LAYOUT_HELP[option]}</small>
            </span>
          </label>
        ))}
      </fieldset>
      {layout === 'wbpp' && (
        <fieldset className="export-layout-options">
          <legend>WBPP settings</legend>
          <WbppOptionsFields value={wbpp} onChange={setWbpp} idPrefix="export-wbpp" />
        </fieldset>
      )}
      {(
        <fieldset className="export-layout-options">
          <legend>Files</legend>
          {placements.map((option) => {
            const unavailable = option.value === 'reference' && referenceUnavailable;
            return (
              <label key={option.value} className="export-layout-option">
                <input
                  type="radio"
                  name="export-placement"
                  value={option.value}
                  checked={effectivePlacement === option.value}
                  disabled={unavailable}
                  onChange={() => setPlacement(option.value)}
                />
                <span>
                  <strong>{option.label}</strong>
                  <small>{option.help}</small>
                </span>
              </label>
            );
          })}
          {effectivePlacement === 'reference' && (
            <>
              <label className="export-dialog-remote-root">
                <span>
                  Server path
                  <small>Frames are listed relative to this folder.</small>
                </span>
                <PathField
                  dialogTitle="Select the folder frames are listed from"
                  value={localRoot}
                  placeholder="/mnt/nas/astro"
                  onChange={setLocalRoot}
                />
              </label>
              <label className="export-dialog-remote-root">
                <span>
                  PixInsight path
                  <small>Path to the same folder on the PixInsight machine. Leave blank to use the server path.</small>
                </span>
                <input
                  type="text"
                  value={remoteRoot}
                  placeholder="P:\\ or \\\\nas\\astro or /Volumes/astro"
                  onChange={(event) => setRemoteRoot(event.target.value)}
                />
              </label>
            </>
          )}
        </fieldset>
      )}
    </Dialog>
  );
}
