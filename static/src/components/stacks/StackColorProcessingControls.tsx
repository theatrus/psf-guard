import StackStarSeparationControls from './StackStarSeparationControls';
import StackFitsDownload from './StackFitsDownload';
import { useMemo, useState, type ReactNode } from 'react';
import type {
  StackBackgroundConfig,
  StackBackgroundExtraction,
  StackBackgroundFit,
  StackBackgroundProtection,
  StackColorProcessing,
  StackColorCombination,
  StackColorJob,
  StackColorRole,
  StackColorStars,
  StackNarrowbandPalette,
  StackDeconvolutionResult,
  StackStretchRequest,
  ExternalToolSchema,
  RcAstroParameterValue,
} from '../../api/types';
import StackEmissionControls from './StackEmissionControls';
import StackDeconvolutionControls, { StackDeconvolutionSummary } from './StackDeconvolutionControls';
import StackRcAstroControls from './StackRcAstroControls';
import { listsProvider, providerSchemas } from './processingTools';
import {
  bxtCorrectOnly,
  defaultParameters,
  offersCorrectOnly,
  rcAstroProblem,
  useRcAstroCapabilities,
} from './rcAstroSchema';
import { validateDeconvolution } from './stackDeconvolution';
import StackStretchStageEditor from './StackStretchStageEditor';
import { defaultStretchRequest, newStretchRequest, stretchModelLabels } from './stackStretchModels';
import {
  colorCalibrationApplies,
  defaultBackgroundModel,
  defaultBackgroundExtraction,
  defaultStarStretchAmount,
  automaticNarrowbandProcessing,
  combinedColorProcessing,
} from './stackColorProcessing';
import { useDefaultColorProcessing } from './defaultColorSetup';
import ColorCalibrationSwitch from './ColorCalibrationSwitch';
import ProcessingSetupsBar from './ProcessingSetupsBar';
import { builtinColorSetups, colorSetupForRoles } from './processingSetups';
import {
  channelToolsLabel,
  ownFromChannels,
  type ChannelPixelProcessing,
  type ChannelProcessing,
} from './channelProcessing';
import '../toolbar/toolbar.css';

const roleLabels: Record<StackColorRole, string> = {
  luminance: 'L', red: 'R', green: 'G', blue: 'B', ha: 'Hα', oiii: 'OIII', sii: 'SII',
};

type AutomaticBackgroundModel = Extract<
  StackBackgroundConfig['model'], { kind: 'automatic' }
>;
type PolynomialBackgroundModel = Extract<
  StackBackgroundConfig['model'], { kind: 'polynomial' }
>;
type RadialBasisBackgroundModel = Extract<
  StackBackgroundConfig['model'], { kind: 'radial_basis' }
>;
type MultiscaleBackgroundModel = Extract<
  StackBackgroundConfig['model'], { kind: 'multiscale' }
>;

function cloneProcessing(processing: StackColorProcessing): StackColorProcessing {
  return JSON.parse(JSON.stringify(processing)) as StackColorProcessing;
}

function hasInvalidNumbers(processing: StackColorProcessing): boolean {
  const stages = [
    ...Object.values(processing.input_stretches).flatMap((value) => value ?? []),
    ...processing.output_stretches,
  ];
  return !Number.isFinite(processing.narrowband?.rgb_star_stretch ?? 0) || !Number.isFinite(processing.narrowband?.star_reduction ?? 0) || !Number.isFinite(processing.narrowband?.green_reduction ?? 0)
    || Object.values(processing.narrowband?.balance ?? {}).some((value) => typeof value === 'number' && !Number.isFinite(value))
    || stages.some((stage) => Object.values(stage.model).some(
    (value) => typeof value === 'number' && !Number.isFinite(value)
  )) || Object.values(processing.input_deconvolutions).some((config) =>
    config && Object.values(config).some((value) => !Number.isFinite(value))
  ) || [...Object.values(processing.input_rc_astro ?? {}), processing.color_rc_astro, processing.narrowband?.rgb_star_processing, processing.narrowband?.nebula_star_separation, processing.narrowband?.rgb_star_separation]
    .some((config) =>
      config?.steps.some((step) => Object.values(step.parameters).some((value) =>
        typeof value === 'number' && !Number.isFinite(value)
      ))
    );
}

/** The categories that run on the color channels together: any provider
 *  that sharpens or reduces noise. Background extraction and star removal
 *  run on the channel stacks only. */
const colorChannelCategories = ['sharpen', 'denoise'] as const;

/** On the color channels, BlurXTerminator starts in Correct only mode when
 *  the installed tool can run it: it fixes star shapes and color fringes,
 *  and each channel's own run can sharpen. */
function colorChannelDefaults(
  schema: ExternalToolSchema
): Record<string, RcAstroParameterValue> {
  return offersCorrectOnly(schema) ? { ...bxtCorrectOnly } : defaultParameters(schema);
}

/** JSON with object keys sorted, so a draft compares equal to what the
 *  server applied whatever order its edits left the keys in. */
function canonicalJson(value: unknown): string {
  return JSON.stringify(value, (_key, inner: unknown) =>
    inner && typeof inner === 'object' && !Array.isArray(inner)
      ? Object.fromEntries(Object.entries(inner).sort(([left], [right]) => left.localeCompare(right)))
      : inner
  );
}

function validateBackground(extraction: StackBackgroundExtraction | null): string | null {
  if (!extraction) return null;
  const { config } = extraction;
  if (!Number.isFinite(extraction.strength) || extraction.strength < 0 || extraction.strength > 1) {
    return 'Background correction strength must be between 0 and 1';
  }
  if (config.model.kind === 'polynomial') {
    if (!Number.isInteger(config.model.degree) || config.model.degree < 0 || config.model.degree > 4) {
      return 'Background polynomial degree must be an integer from 0 to 4';
    }
    if (!Number.isFinite(config.model.ridge) || config.model.ridge < 0) {
      return 'Background ridge must be finite and non-negative';
    }
  } else if (config.model.kind === 'radial_basis') {
    if (!Number.isFinite(config.model.smoothing) || config.model.smoothing < 0 ||
        !Number.isInteger(config.model.max_control_points) ||
        config.model.max_control_points < 16 || config.model.max_control_points > 512) {
      return 'Radial-basis smoothing must be non-negative and control points must be 16 to 512';
    }
  } else if (config.model.kind === 'multiscale') {
    const { scale, smoothness, protection } = config.model;
    if (!Number.isFinite(scale) || scale < 1 / 64 || scale > 0.5) {
      return 'Multiscale scale must be between 1/64 (0.0156) and 1/2 of the frame';
    }
    if (!Number.isFinite(smoothness) || smoothness < 0 || smoothness > 1 ||
        !Number.isFinite(protection) || protection < 0 || protection > 1) {
      return 'Multiscale smoothness and object protection must be between 0 and 1';
    }
  } else {
    if (!Number.isInteger(config.model.max_degree) ||
        config.model.max_degree < 0 || config.model.max_degree > 4 ||
        !Number.isFinite(config.model.ridge) || config.model.ridge < 0 ||
        !Number.isFinite(config.model.rbf_smoothing) || config.model.rbf_smoothing < 0 ||
        !Number.isInteger(config.model.max_control_points) ||
        config.model.max_control_points < 16 || config.model.max_control_points > 512 ||
        !Number.isFinite(config.model.minimum_improvement) ||
        config.model.minimum_improvement < 0 || config.model.minimum_improvement > 0.75) {
      return 'Automatic background model settings are outside their supported ranges';
    }
  }
  if (!Number.isInteger(config.samples_per_axis) ||
      config.samples_per_axis < 3 || config.samples_per_axis > 512) {
    return 'Background samples per axis must be an integer from 3 to 512';
  }
  if (config.sample_radius !== null &&
      (!Number.isInteger(config.sample_radius) || config.sample_radius < 1)) {
    return 'Background sample radius must be blank for automatic or a positive integer';
  }
  if (!Number.isInteger(config.search_steps) || config.search_steps < 0 ||
      config.search_steps > 64) {
    return 'Background search steps must be an integer from 0 to 64';
  }
  if (!Number.isFinite(config.sample_rejection_sigma) || config.sample_rejection_sigma <= 0 ||
      !Number.isFinite(config.fit_rejection_sigma) || config.fit_rejection_sigma <= 0) {
    return 'Background rejection sigmas must be finite and greater than zero';
  }
  if (!Number.isInteger(config.fit_rejection_iterations) ||
      config.fit_rejection_iterations < 0 || config.fit_rejection_iterations > 16) {
    return 'Background rejection passes must be an integer from 0 to 16';
  }
  if (!Number.isFinite(config.border_fraction) ||
      config.border_fraction < 0 || config.border_fraction >= 0.45) {
    return 'Background border fraction must be in the range 0 to 0.45';
  }
  return null;
}

function ProcessingStep({ title, summary, children }: {
  title: string;
  summary: string;
  children: ReactNode;
}) {
  const [open, setOpen] = useState(false);
  return (
    <li>
      <details className="stack-processing-step" aria-label={title} open={open}
        onToggle={(event) => setOpen(event.currentTarget.open)}>
        <summary aria-expanded={open}>
          <strong>{title}</strong>
          <span>{summary}</span>
        </summary>
        <div className="stack-processing-step-body">{children}</div>
      </details>
    </li>
  );
}

function BackgroundNumberField({
  label, value, min, max, step = 'any', disabled, onChange,
}: {
  label: string;
  value: number | null;
  min?: number;
  max?: number;
  step?: number | 'any';
  disabled: boolean;
  onChange: (value: number | null) => void;
}) {
  return (
    <label className="stack-stretch-field">
      <span>{label}</span>
      <input
        type="number"
        aria-label={`Background ${label}`}
        value={value ?? ''}
        min={min}
        max={max}
        step={step}
        disabled={disabled}
        placeholder={value === null ? 'Auto' : undefined}
        onChange={(event) => onChange(
          event.target.value === '' ? null : event.target.valueAsNumber
        )}
      />
    </label>
  );
}

function BackgroundControls({
  extraction, backgrounds, protections, fallbacks, disabled, onChange,
}: {
  extraction: StackBackgroundExtraction | null;
  backgrounds: Partial<Record<StackColorRole, StackBackgroundFit>>;
  protections: Partial<Record<StackColorRole, StackBackgroundProtection>>;
  fallbacks: Partial<Record<StackColorRole, string>>;
  disabled: boolean;
  onChange: (extraction: StackBackgroundExtraction | null) => void;
}) {
  const updateConfig = (change: Partial<StackBackgroundConfig>) => {
    if (!extraction) return;
    onChange({ ...extraction, config: { ...extraction.config, ...change } });
  };
  const updateModel = (model: StackBackgroundConfig['model']) => {
    if (!extraction) return;
    updateConfig({ model });
  };
  const selectModel = (kind: StackBackgroundConfig['model']['kind']) => {
    updateModel(defaultBackgroundModel(kind));
  };
  const updateAutomaticModel = (change: Partial<AutomaticBackgroundModel>) => {
    const model = extraction?.config.model;
    if (model?.kind === 'automatic') updateModel({ ...model, ...change });
  };
  const updatePolynomialModel = (change: Partial<PolynomialBackgroundModel>) => {
    const model = extraction?.config.model;
    if (model?.kind === 'polynomial') updateModel({ ...model, ...change });
  };
  const updateRadialBasisModel = (change: Partial<RadialBasisBackgroundModel>) => {
    const model = extraction?.config.model;
    if (model?.kind === 'radial_basis') updateModel({ ...model, ...change });
  };
  const updateMultiscaleModel = (change: Partial<MultiscaleBackgroundModel>) => {
    const model = extraction?.config.model;
    if (model?.kind === 'multiscale') updateModel({ ...model, ...change });
  };
  const sampled = extraction?.config.model.kind !== 'multiscale';
  const fits = Object.entries(backgrounds) as Array<[StackColorRole, StackBackgroundFit]>;

  return (
    <section className="stack-background-controls" aria-label="Background extraction">
      <header>
        <label>
          <input
            type="checkbox"
            checked={extraction !== null}
            disabled={disabled}
            onChange={(event) => onChange(
              event.target.checked ? defaultBackgroundExtraction() : null
            )}
          />
          <strong>Background extraction</strong>
        </label>
        <span>{extraction ? 'Before registration' : 'Disabled'}</span>
      </header>
      <p>
        Fit and correct each linear channel independently before alignment. Subtraction removes
        additive gradients while preserving that channel&apos;s robust sky level.
      </p>
      {extraction && (
        <div className="stack-background-fields">
          <label className="stack-stretch-field">
            <span>Correction</span>
            <select
              aria-label="Background correction mode"
              value={extraction.correction_mode}
              disabled={disabled}
              onChange={(event) => onChange({
                ...extraction,
                correction_mode: event.target.value as 'subtract' | 'divide',
              })}
            >
              <option value="subtract">Subtract</option>
              <option value="divide">Divide</option>
            </select>
          </label>
          <BackgroundNumberField label="Strength" value={extraction.strength}
            min={0} max={1} step={0.05} disabled={disabled}
            onChange={(strength) => onChange({ ...extraction, strength: strength ?? 0 })} />
          <label className="stack-stretch-field stack-background-toggle">
            <span>Protect catalog emission</span>
            <input type="checkbox" aria-label="Protect catalog emission from background fitting"
              checked={extraction.protect_catalog_emission ?? true} disabled={disabled}
              onChange={(event) => onChange({
                ...extraction,
                protect_catalog_emission: event.target.checked,
              })} />
          </label>
          <label className="stack-stretch-field">
            <span>Surface model</span>
            <select
              aria-label="Background surface model"
              value={extraction.config.model.kind}
              disabled={disabled}
              onChange={(event) => selectModel(
                event.target.value as StackBackgroundConfig['model']['kind']
              )}
            >
              <option value="automatic">Automatic</option>
              <option value="polynomial">Polynomial</option>
              <option value="radial_basis">Radial basis (advanced)</option>
              <option value="multiscale">Multiscale</option>
            </select>
          </label>
          {extraction.config.model.kind === 'multiscale' && (
            <>
              <BackgroundNumberField label="Scale (fraction of frame)"
                value={extraction.config.model.scale}
                min={1 / 64} max={0.5} step="any" disabled={disabled}
                onChange={(scale) => updateMultiscaleModel({ scale: scale ?? 0.125 })} />
              <BackgroundNumberField label="Smoothness"
                value={extraction.config.model.smoothness}
                min={0} max={1} step={0.05} disabled={disabled}
                onChange={(smoothness) => updateMultiscaleModel({ smoothness: smoothness ?? 0 })} />
              <BackgroundNumberField label="Object protection"
                value={extraction.config.model.protection}
                min={0} max={1} step={0.05} disabled={disabled}
                onChange={(protection) => updateMultiscaleModel({ protection: protection ?? 0 })} />
            </>
          )}
          {extraction.config.model.kind === 'automatic' && (
            <>
              <BackgroundNumberField label="Maximum degree"
                value={extraction.config.model.max_degree}
                min={0} max={4} step={1} disabled={disabled}
                onChange={(max_degree) => updateAutomaticModel({ max_degree: max_degree ?? 0 })} />
              <BackgroundNumberField label="Minimum improvement"
                value={extraction.config.model.minimum_improvement}
                min={0} max={0.75} step={0.01} disabled={disabled}
                onChange={(minimum_improvement) => updateAutomaticModel({
                  minimum_improvement: minimum_improvement ?? 0,
                })} />
              <label className="stack-stretch-field stack-background-toggle">
                <span>Flexible surface</span>
                <input type="checkbox" aria-label="Allow radial-basis background model"
                  checked={extraction.config.model.allow_radial_basis} disabled={disabled}
                  onChange={(event) => updateAutomaticModel({
                    allow_radial_basis: event.target.checked,
                  })} />
              </label>
              {extraction.config.model.allow_radial_basis && (
                <>
                  <BackgroundNumberField label="RBF smoothing"
                    value={extraction.config.model.rbf_smoothing}
                    min={0} step="any" disabled={disabled}
                    onChange={(rbf_smoothing) => updateAutomaticModel({
                      rbf_smoothing: rbf_smoothing ?? 0,
                    })} />
                  <BackgroundNumberField label="RBF control points"
                    value={extraction.config.model.max_control_points}
                    min={16} max={512} step={1} disabled={disabled}
                    onChange={(max_control_points) => updateAutomaticModel({
                      max_control_points: max_control_points ?? 16,
                    })} />
                </>
              )}
            </>
          )}
          {extraction.config.model.kind === 'polynomial' && (
            <BackgroundNumberField label="Polynomial degree"
              value={extraction.config.model.degree}
              min={0} max={4} step={1} disabled={disabled}
              onChange={(degree) => updatePolynomialModel({ degree: degree ?? 0 })} />
          )}
          {extraction.config.model.kind === 'radial_basis' && (
            <>
              <BackgroundNumberField label="RBF smoothing"
                value={extraction.config.model.smoothing}
                min={0} step="any" disabled={disabled}
                onChange={(smoothing) => updateRadialBasisModel({ smoothing: smoothing ?? 0 })} />
              <BackgroundNumberField label="RBF control points"
                value={extraction.config.model.max_control_points}
                min={16} max={512} step={1} disabled={disabled}
                onChange={(max_control_points) => updateRadialBasisModel({
                  max_control_points: max_control_points ?? 16,
                })} />
            </>
          )}
          {sampled && (
            <>
              <BackgroundNumberField label="Samples per axis"
                value={extraction.config.samples_per_axis}
                min={3} max={512} step={1} disabled={disabled}
                onChange={(samples_per_axis) => updateConfig({
                  samples_per_axis: samples_per_axis ?? 3,
                })} />
              <BackgroundNumberField label="Sample radius" value={extraction.config.sample_radius}
                min={1} step={1} disabled={disabled}
                onChange={(sample_radius) => updateConfig({ sample_radius })} />
              <BackgroundNumberField label="Search steps" value={extraction.config.search_steps}
                min={0} max={64} step={1} disabled={disabled}
                onChange={(search_steps) => updateConfig({ search_steps: search_steps ?? 0 })} />
              <BackgroundNumberField label="Noise sigma"
                value={extraction.config.sample_rejection_sigma}
                min={0.1} step={0.1} disabled={disabled}
                onChange={(sample_rejection_sigma) => updateConfig({
                  sample_rejection_sigma: sample_rejection_sigma ?? 0,
                })} />
              <BackgroundNumberField label="Fit sigma" value={extraction.config.fit_rejection_sigma}
                min={0.1} step={0.1} disabled={disabled}
                onChange={(fit_rejection_sigma) => updateConfig({
                  fit_rejection_sigma: fit_rejection_sigma ?? 0,
                })} />
              <BackgroundNumberField label="Rejection passes"
                value={extraction.config.fit_rejection_iterations}
                min={0} max={16} step={1} disabled={disabled}
                onChange={(fit_rejection_iterations) => updateConfig({
                  fit_rejection_iterations: fit_rejection_iterations ?? 0,
                })} />
            </>
          )}
          <BackgroundNumberField label="Border fraction" value={extraction.config.border_fraction}
            min={0} max={0.449} step={0.01} disabled={disabled}
            onChange={(border_fraction) => updateConfig({ border_fraction: border_fraction ?? 0 })} />
          {(extraction.config.model.kind === 'automatic' ||
            extraction.config.model.kind === 'polynomial') && (
            <BackgroundNumberField label="Ridge" value={extraction.config.model.ridge}
              min={0} step="any" disabled={disabled}
              onChange={(ridge) => extraction.config.model.kind === 'automatic'
                ? updateAutomaticModel({ ridge: ridge ?? 0 })
                : updatePolynomialModel({ ridge: ridge ?? 0 })} />
          )}
        </div>
      )}
      {extraction && (extraction.config.model.kind === 'radial_basis' ||
        (extraction.config.model.kind === 'automatic' &&
          extraction.config.model.allow_radial_basis)) && (
        <p>
          Radial-basis fitting is slower and can follow real nebulosity. Check the result against
          the original stack.
        </p>
      )}
      {extraction?.config.model.kind === 'multiscale' && (
        <p>
          Multiscale models the background from the whole frame down to Scale, so it follows a
          glow from one corner. Stars, and objects smaller than about half of Scale, stay out of
          the model. Raise Scale if a larger object dims.
        </p>
      )}
      {fits.length > 0 && (
        <div className="stack-background-diagnostics" aria-label="Background fit diagnostics">
          {fits.map(([role, fit]) => (
            <span key={role}>
              <strong>{roleLabels[role]}</strong>
              {fit.diagnostics.accepted_samples}/{fit.diagnostics.candidate_samples} samples
              <small>
                {fit.diagnostics.model_selection?.selected ?? fit.model.kind}
                {' · '}radius {fit.diagnostics.sample_radius}
                {' · '}{fit.diagnostics.protected_regions ?? 0} protected
              </small>
              {fallbacks[role] ? (
                <small title={`Protected fit failed: ${fallbacks[role]}`}>
                  Catalog protection skipped after the protected fit failed
                </small>
              ) : !!protections[role]?.object_names.length && (
                <small title={protections[role]?.object_names.join(', ')}>
                  Protected: {protections[role]?.object_names.join(', ')}
                </small>
              )}
            </span>
          ))}
        </div>
      )}
    </section>
  );
}

function StageLane({
  label, stages, channels, deconvolution, deconvolutionResult, rcAstro, rcAstroResult, inherited,
  disabled, onChange, onDeconvolutionChange, onRcAstroChange, phase = 'stretch', sharedReference,
  output = false,
}: {
  phase?: 'linear' | 'stretch';
  /** The stretches of the composed picture, not of one input. */
  output?: boolean;
  label: string;
  stages: StackStretchRequest[];
  channels: 1 | 3;
  sharedReference?: string;
  /** While the build follows the channel cards: what this input's card
   *  applied, in words, shown in place of the tool editors (`label`, null
   *  when the card applied no tools). `current` is present when the card
   *  now applies something else than the build ran. */
  inherited?: InheritedTools;
  deconvolution?: StackColorProcessing['input_deconvolutions'][StackColorRole];
  deconvolutionResult?: StackDeconvolutionResult;
  rcAstro?: NonNullable<StackColorProcessing['input_rc_astro']>[StackColorRole];
  rcAstroResult?: NonNullable<StackColorJob['resolved_input_rc_astro']>[StackColorRole];
  disabled: boolean;
  onChange: (stages: StackStretchRequest[]) => void;
  onDeconvolutionChange?: (
    config: StackColorProcessing['input_deconvolutions'][StackColorRole] | null
  ) => void;
  onRcAstroChange?: (
    config: NonNullable<StackColorProcessing['input_rc_astro']>[StackColorRole] | null
  ) => void;
}) {
  const replace = (index: number, stage: StackStretchRequest) => {
    const next = [...stages];
    next[index] = stage;
    onChange(next);
  };
  const move = (index: number, direction: -1 | 1) => {
    const destination = index + direction;
    if (destination < 0 || destination >= stages.length) return;
    const next = [...stages];
    [next[index], next[destination]] = [next[destination], next[index]];
    onChange(next);
  };
  // The first stretch of an input starts as the kind a new stretch starts
  // as: Layered, HDR. A layered stretch is made for a linear stack, so a
  // stage added after another stretch, and a stretch of the composed
  // picture, start as Auto MTF.
  const addedStage = () => stages.length === 0 && !output
    ? newStretchRequest()
    : defaultStretchRequest('auto-mtf');

  return (
    <section className="stack-color-stage-lane" aria-label={`${label} ${phase === 'linear' ? 'linear processing' : 'stretch stack'}`}>
      <header>
        <strong>{label}</strong>
        <span>{phase === 'linear' ? 'Before background and alignment' : sharedReference ? 'Shared stretch' : `${stages.length} stage${stages.length === 1 ? '' : 's'}`}</span>
      </header>
      {phase === 'linear' && <>
      {inherited && (
        <p className="processing-setups-hint">
          {inherited.label
            ? `From its channel card: ${inherited.label}.`
            : 'Its channel card applied no deconvolution or RC-Astro steps.'}
          {inherited.current !== undefined && (
            <>
              {' '}
              {inherited.current
                ? `The card now applies: ${inherited.current}.`
                : 'The card now applies no deconvolution or RC-Astro steps.'}
            </>
          )}
        </p>
      )}
      {inherited && deconvolutionResult && (
        <StackDeconvolutionSummary label={label} result={deconvolutionResult} />
      )}
      {onDeconvolutionChange && (
        <StackDeconvolutionControls
          label={label}
          config={deconvolution}
          result={deconvolutionResult}
          disabled={disabled}
          onChange={onDeconvolutionChange}
        />
      )}
      {onRcAstroChange && (
        <StackRcAstroControls label={label} config={rcAstro} result={rcAstroResult}
          disabled={disabled} onChange={onRcAstroChange} />
      )}
      {rcAstroResult && (
        <div className="stack-fits-downloads">
          <StackFitsDownload href={rcAstroResult.fits_url}>
            {label} {rcAstroResult.has_stars ? 'starless FITS' : 'processed FITS'}
          </StackFitsDownload>
          {rcAstroResult.stars_fits_url && (
            <StackFitsDownload href={rcAstroResult.stars_fits_url}>{label} stars FITS</StackFitsDownload>
          )}
        </div>
      )}
      </>}
      {phase === 'stretch' && <>
      {sharedReference ? <p>Uses the stretch resolved from {sharedReference}.</p> : <>
      {stages.length === 0 && (
        <p>{output ? 'No additional output stretch.' : 'Normalized only — no stretch stages.'}</p>
      )}
      {stages.map((stage, index) => (
        <div className="stack-color-stage" key={`${index}:${stage.model.type}`}>
          <div className="stack-color-stage-heading">
            <span>Stage {index + 1} · {stretchModelLabels[stage.model.type]}</span>
            <div>
              <button type="button" disabled={disabled || index === 0}
                aria-label={`Move ${label} stage ${index + 1} earlier`}
                onClick={() => move(index, -1)}>↑</button>
              <button type="button" disabled={disabled || index === stages.length - 1}
                aria-label={`Move ${label} stage ${index + 1} later`}
                onClick={() => move(index, 1)}>↓</button>
              <button type="button" disabled={disabled}
                aria-label={`Remove ${label} stage ${index + 1}`}
                onClick={() => onChange(stages.filter((_, candidate) => candidate !== index))}>
                Remove
              </button>
            </div>
          </div>
          <StackStretchStageEditor
            label={`${label} stage ${index + 1}`}
            channels={channels}
            request={stage}
            disabled={disabled}
            onChange={(next) => replace(index, next)}
          />
        </div>
      ))}
      <button className="stack-color-add-stage" type="button" disabled={disabled}
        onClick={() => onChange([...stages, addedStage()])}>
        Add stage
      </button>
      </>}
      </>}
    </section>
  );
}

interface InheritedTools {
  label: string | null;
  current?: string | null;
}

/** A channel's tools as the server compares them: steps without settings
 *  count as none. */
function sameChannelTools(
  left: ChannelPixelProcessing | undefined,
  right: ChannelPixelProcessing | undefined
): boolean {
  const comparable = (channel: ChannelPixelProcessing | undefined) => JSON.stringify({
    deconvolution: channel?.deconvolution ?? undefined,
    rc_astro: channel?.rc_astro?.steps.length ? channel.rc_astro : undefined,
  });
  return comparable(left) === comparable(right);
}

/** What each channel card shows that a color input can take, in words:
 *  `Hα: BlurXTerminator, NoiseXTerminator · OIII: deconvolution`. */
function channelProcessingSummary(
  channels: ChannelProcessing,
  roles: StackColorRole[],
  toolName: (tool: string) => string
): string {
  return roles.flatMap((role) => {
    const tools = channelToolsLabel(channels[role], toolName);
    return tools ? [`${roleLabels[role]}: ${tools}`] : [];
  }).join(' · ');
}

export default function StackColorProcessingControls({
  label, roles, applied, backgrounds, protections, fallbacks, deconvolutions, rcAstro = {},
  colorRcAstro, channelProcessing = {}, followed, disabled, applyError, onApply,
  automaticNarrowband = false, combination, palette, balanceReport, managesStars = false, stars, resolvedStars, starSeparation,
}: {
  label: string;
  roles: StackColorRole[];
  applied: StackColorProcessing | null;
  automaticNarrowband?: boolean;
  combination?: StackColorCombination;
  palette?: StackNarrowbandPalette;
  balanceReport?: StackColorJob['narrowband_balance'];
  managesStars?: boolean;
  stars?: StackColorStars;
  resolvedStars?: StackColorStars;
  starSeparation?: StackColorJob['narrowband_resolution'];
  backgrounds: Partial<Record<StackColorRole, StackBackgroundFit>>;
  protections: Partial<Record<StackColorRole, StackBackgroundProtection>>;
  fallbacks: Partial<Record<StackColorRole, string>>;
  deconvolutions: Partial<Record<StackColorRole, StackDeconvolutionResult>>;
  rcAstro?: StackColorJob['resolved_input_rc_astro'];
  /** What RC-Astro did on the color channels together. */
  colorRcAstro?: StackColorJob['resolved_color_rc_astro'];
  /** The deconvolution and RC-Astro steps each channel card shows, which
   *  "Use each channel's processing" copies into the inputs. */
  channelProcessing?: ChannelProcessing;
  /** For a build that followed the cards: what each card had applied when
   *  it was built, which is what its inputs ran. */
  followed?: ChannelProcessing;
  disabled: boolean;
  /** Why the server refused the last Apply, shown beside the button. */
  applyError?: string | null;
  onApply: (processing: StackColorProcessing) => void;
}) {
  const rcAstroCapabilities = useRcAstroCapabilities().data;
  const rcAstroTools = providerSchemas(rcAstroCapabilities);
  // The color-channel tools show when the server lists a provider for them.
  const channelToolsAvailable = listsProvider(rcAstroCapabilities, colorChannelCategories);
  const calibrates = colorCalibrationApplies(roles);
  const colorDefaults = useDefaultColorProcessing();
  const defaults = useMemo(() => {
    const processing = colorDefaults(roles);
    return combinedColorProcessing(
      automaticNarrowband ? automaticNarrowbandProcessing(processing) : processing,
      combination,
      roles,
    );
  }, [colorDefaults, roles, automaticNarrowband, combination]);
  const baseline = applied
    ? {
        ...applied,
        input_deconvolutions: applied.input_deconvolutions ?? {},
        input_rc_astro: applied.input_rc_astro ?? {},
      }
    : defaults;
  const [draft, setDraft] = useState<StackColorProcessing>(() => cloneProcessing(baseline));
  const [error, setError] = useState<string | null>(null);
  const baselineJson = canonicalJson(baseline);
  // A new preview's baseline is the default Color setup, which can arrive
  // from the server after the editor opens: a draft nobody edited follows it.
  const [draftBaselineJson, setDraftBaselineJson] = useState(baselineJson);
  if (draftBaselineJson !== baselineJson) {
    setDraftBaselineJson(baselineJson);
    if (canonicalJson(draft) === draftBaselineJson) setDraft(cloneProcessing(baseline));
  }
  const changed = canonicalJson(draft) !== baselineJson;
  const toolName = (tool: string) =>
    rcAstroTools?.find((schema) => schema.key === tool)?.name ?? tool;
  const channelSummary = channelProcessingSummary(channelProcessing, roles, toolName);
  const followsCards = draft.input_processing === 'channels';
  const narrowband = combination !== 'emission' && roles.includes('ha') && roles.includes('oiii');
  const foraxx = palette === 'foraxx-sho' || palette === 'foraxx-hoo';
  // Reference-only broadband channels do not supply the mapped nebula's
  // stretch. Natural-color recipes likewise stretch their broadband base.
  const stretchRoles = combination
    ? roles.filter((role) =>
        narrowband
          ? role === 'ha' || role === 'oiii' || role === 'sii'
          : role === 'luminance' || role === 'red' || role === 'green' || role === 'blue',
      )
    : roles;
  const preparesRgbBranch =
    narrowband &&
    managesStars &&
    (combination === 'broadband_structure' || !stars || stars === 'automatic' || stars === 'rgb');
  const toolSummary = (config: StackColorProcessing['color_rc_astro']) =>
    config?.steps.map((step) => step.tool.toUpperCase()).join(' + ') || 'Off';
  const linearSummary =
    `Color tools: ${toolSummary(draft.color_rc_astro)}` +
    (narrowband && managesStars
      ? preparesRgbBranch
        ? ` · RGB branch: ${toolSummary(draft.narrowband?.rgb_star_processing)} · Gaia ${draft.color_calibration?.enabled === false ? 'off' : 'on'} → SXT`
        : ' · RGB branch inactive'
      : calibrates
        ? ` · Gaia ${draft.color_calibration?.enabled === false ? 'off' : 'on'}`
        : '');
  const flowStepCount = 4 + (combination && draft.emission ? 1 : 0) + (narrowband && managesStars ? 1 : 0);
  const sharedNarrowband = narrowband && !foraxx && draft.narrowband?.shared_stretch;
  const changeNarrowband = (config: NonNullable<StackColorProcessing['narrowband']>) =>
    setDraft((current) => {
      if (
        !config.balance &&
        !config.shared_stretch &&
        !config.rgb_star_processing &&
        !config.nebula_star_separation &&
        !config.rgb_star_separation &&
        config.rgb_star_stretch == null &&
        (config.green_reduction ?? 0) === 0 &&
        (config.star_reduction ?? 0) === 0
      ) {
        const next = { ...current };
        delete next.narrowband;
        return next;
      }
      return { ...current, narrowband: config };
    });
  // What each lane says its card applied: what the build ran, when it
  // followed the cards, and what the card applies now when that differs.
  // Before a build follows them, the cards' current steps are what it runs.
  const builtFromCards = applied?.input_processing === 'channels' ? followed : undefined;
  const inheritedFor = (role: StackColorRole): InheritedTools => {
    const live = channelProcessing[role];
    if (!builtFromCards) return { label: channelToolsLabel(live, toolName) };
    const ran = builtFromCards[role];
    const label = channelToolsLabel(ran, toolName);
    if (sameChannelTools(ran, live)) return { label };
    const now = channelToolsLabel(live, toolName);
    return { label, current: now !== null && now === label ? `${now}, with other settings` : now };
  };

  const updateInput = (role: StackColorRole, stages: StackStretchRequest[]) =>
    setDraft((current) => ({
      ...current,
      input_stretches: { ...current.input_stretches, [role]: stages },
    }));
  const updateDeconvolution = (
    role: StackColorRole,
    config: StackColorProcessing['input_deconvolutions'][StackColorRole] | null,
  ) =>
    setDraft((current) => {
      const input_deconvolutions = { ...current.input_deconvolutions };
      if (config) input_deconvolutions[role] = config;
      else delete input_deconvolutions[role];
      return { ...current, input_deconvolutions };
    });
  const updateRcAstro = (
    role: StackColorRole,
    config: NonNullable<StackColorProcessing['input_rc_astro']>[StackColorRole] | null,
  ) =>
    setDraft((current) => {
      const input_rc_astro = { ...current.input_rc_astro };
      if (config) input_rc_astro[role] = config;
      else delete input_rc_astro[role];
      return { ...current, input_rc_astro };
    });
  // Off leaves the field out, as the server writes it, so a draft turned on
  // and off again matches what was applied.
  const updateColorRcAstro = (config: StackColorProcessing['color_rc_astro']) =>
    setDraft((current) => {
      if (config) return { ...current, color_rc_astro: config };
      const next = { ...current };
      delete next.color_rc_astro;
      return next;
    });
  const submit = () => {
    if (hasInvalidNumbers(draft)) {
      setError('Enter a finite value for every processing parameter');
      return;
    }
    if (combination && draft.emission) {
      const e = draft.emission;
      if (
        !Number.isFinite(e.broadband_amount) ||
        e.broadband_amount < 0 ||
        e.broadband_amount > 1 ||
        Object.values(e.lines).some(
          (line) =>
            !line ||
            !Number.isFinite(line.amount) ||
            line.amount < 0 ||
            line.amount > 5 ||
            line.coefficients.some((v) => !Number.isFinite(v) || v < 0) ||
            line.reference_flux_ratios.some((v) => !Number.isFinite(v) || v <= 0),
        ) ||
        Object.values(e.saturation ?? {}).some(
          (v) => v === undefined || !Number.isFinite(v) || v <= 0,
        )
      ) {
        setError(
          'Enter emission amounts from 0 to 5, structure from 0 to 1, and finite positive scales',
        );
        return;
      }
      const target = e.photometry?.psfMatching?.targetFwhm;
      if (
        target != null &&
        (!Number.isFinite(target) ||
          target <= 0 ||
          target >
            Math.min(
              32,
              e.photometry?.apertureRadius ?? 8,
              (e.photometry?.annulusInner ?? 12) / 1.5,
            ))
      ) {
        setError(
          'Continuum target FWHM must fit inside the photometry aperture and below the sky annulus',
        );
        return;
      }
      if (e.mode === 'manual' && e.photometry?.psfMatching) {
        setError('Disable PSF matching before using Manual continuum weights');
        return;
      }
      if (
        e.mode === 'manual' &&
        Object.entries(e.lines).some(
          ([role, line]) => line?.coefficients.length !== (role === 'oiii' ? 2 : 1),
        )
      ) {
        setError('Enter every reference weight for Manual continuum subtraction');
        return;
      }
    }
    if ((draft.narrowband?.rgb_star_stretch ?? 0) < 0 || (draft.narrowband?.rgb_star_stretch ?? 0) > 8) {
      setError('RGB star stretch amount must be between zero and eight');
      return;
    }
    if (
      (draft.narrowband?.star_reduction ?? 0) < 0 ||
      (draft.narrowband?.star_reduction ?? 0) > 1
    ) {
      setError('RGB star reduction must be between zero and one');
      return;
    }
    if (
      (draft.narrowband?.green_reduction ?? 0) < 0 ||
      (draft.narrowband?.green_reduction ?? 0) > 1
    ) {
      setError('Green reduction must be between zero and one');
      return;
    }
    const balance = draft.narrowband?.balance;
    if (
      balance &&
      (balance.shadow_protection < 0 ||
        balance.shadow_protection > 1 ||
        balance.oiii_boost <= 0 ||
        balance.sii_boost <= 0 ||
        (balance.star_mask_radius != null &&
          (balance.star_mask_radius < 1 || balance.star_mask_radius > 64)) ||
        !Number.isInteger(balance.max_samples) ||
        balance.max_samples < 4 ||
        balance.max_samples > 1_000_000)
    ) {
      setError(
        'Shadow protection must be 0 to 1, boosts positive, and balance samples 4 to 1000000',
      );
      return;
    }
    const backgroundError = validateBackground(draft.background_extraction);
    if (backgroundError) {
      setError(backgroundError);
      return;
    }
    // Following the cards, the server takes each input's tools from its
    // card, so the build's own tool settings are not checked or used.
    if (!followsCards) {
      for (const config of Object.values(draft.input_deconvolutions)) {
        const deconvolutionError = validateDeconvolution(config);
        if (deconvolutionError) {
          setError(deconvolutionError);
          return;
        }
      }
      for (const role of roles) {
        const problem = rcAstroProblem(draft.input_rc_astro?.[role], rcAstroTools);
        if (problem) {
          setError(`${roleLabels[role]}: ${problem}`);
          return;
        }
      }
    }
    const colorProblem = rcAstroProblem(draft.color_rc_astro, rcAstroTools);
    if (colorProblem) {
      setError(`Color channels: ${colorProblem}`);
      return;
    }
    for (const [branch, config] of [['Narrowband nebula', draft.narrowband?.nebula_star_separation], ['RGB stars', draft.narrowband?.rgb_star_separation]] as const) {
      const problem = rcAstroProblem(config, rcAstroTools);
      if (problem) { setError(`${branch} star separation: ${problem}`); return; }
    }
    const starProblem = rcAstroProblem(draft.narrowband?.rgb_star_processing, rcAstroTools);
    if (starProblem) {
      setError(`RGB stars: ${starProblem}`);
      return;
    }
    setError(null);
    onApply(cloneProcessing(draft));
  };

  return (
    <details className="stack-color-processing" aria-label={`${label} processing stack`}>
      <summary>
        <span>Processing stack</span>
        <small>
          {flowStepCount} steps ·{' '}
          {changed ? 'Edits pending' : applied ? 'Applied settings' : 'Default setup'}
        </small>
      </summary>
      <div className="stack-color-processing-body">
        <ProcessingSetupsBar
          kind="color"
          builtins={builtinColorSetups
            .filter(
              (setup) =>
                (!setup.supports || setup.supports(roles)) && (!setup.narrowbandOnly || narrowband),
            )
            .map((setup) => ({
              name: setup.name,
              settings: setup.settings(roles),
            }))}
          current={() => draft}
          disabled={disabled}
          onApply={(settings) => {
            setDraft(
              cloneProcessing(
                combinedColorProcessing(
                  colorSetupForRoles(settings as StackColorProcessing, roles, preparesRgbBranch),
                  combination,
                  roles,
                ),
              ),
            );
            setError(null);
          }}
        />
        <ol className="stack-processing-flow" aria-label="Color processing flow">
          <ProcessingStep
            title="Prepare inputs"
            summary={`${roles.map((role) => roleLabels[role]).join(' / ')} · ${followsCards ? 'Tools from channel cards' : 'Tools set in this build'} · Background ${draft.background_extraction ? 'on' : 'off'}`}
          >
            <div className="processing-channel-bar" role="group" aria-label="Channel processing">
              <div className="processing-setups-row">
                <span className="processing-setups-label">Deconvolution and RC-Astro</span>
                <div
                  className="tool-segmented"
                  role="radiogroup"
                  aria-label="Deconvolution and RC-Astro steps"
                >
                  <button
                    type="button"
                    role="radio"
                    aria-checked={followsCards}
                    disabled={disabled}
                    onClick={() => {
                      setDraft((current) => ({ ...current, input_processing: 'channels' }));
                      setError(null);
                    }}
                  >
                    From each channel card
                  </button>
                  <button
                    type="button"
                    role="radio"
                    aria-checked={!followsCards}
                    disabled={disabled}
                    onClick={() => {
                      if (followsCards) {
                        setDraft((current) => ownFromChannels(current, channelProcessing, roles));
                      }
                      setError(null);
                    }}
                  >
                    Set in this build
                  </button>
                </div>
              </div>
              <span className="processing-setups-hint">
                {!followsCards
                  ? 'Each input runs the deconvolution and RC-Astro steps set in its lane below.'
                  : channelSummary
                    ? `Each input runs the steps its channel card applied (${channelSummary}). ` +
                      'Changing a card makes this preview out of date.'
                    : 'No channel card has deconvolution or RC-Astro steps applied, so the inputs run none.'}
              </span>
            </div>
            <BackgroundControls
              extraction={draft.background_extraction}
              backgrounds={backgrounds}
              protections={protections}
              fallbacks={fallbacks}
              disabled={disabled}
              onChange={(background_extraction) =>
                setDraft((current) => ({
                  ...current,
                  background_extraction,
                }))
              }
            />
            <details className="stack-processing-advanced">
              <summary>Per-channel tools</summary>
              <div className="stack-color-stage-grid">
                {roles.map((role) => (
                  <StageLane
                    phase="linear"
                    key={role}
                    label={`${roleLabels[role]} input`}
                    stages={draft.input_stretches[role] ?? []}
                    channels={1}
                    sharedReference={sharedNarrowband && role !== 'ha' ? 'Hα' : undefined}
                    deconvolution={draft.input_deconvolutions[role]}
                    deconvolutionResult={deconvolutions[role]}
                    rcAstro={draft.input_rc_astro?.[role]}
                    rcAstroResult={rcAstro[role]}
                    inherited={followsCards ? inheritedFor(role) : undefined}
                    disabled={disabled}
                    onChange={(stages) => updateInput(role, stages)}
                    onDeconvolutionChange={
                      followsCards ? undefined : (config) => updateDeconvolution(role, config)
                    }
                    onRcAstroChange={
                      followsCards ? undefined : (config) => updateRcAstro(role, config)
                    }
                  />
                ))}
              </div>
            </details>
          </ProcessingStep>
          {combination && draft.emission && (
            <ProcessingStep
              title="Subtract continuum"
              summary={`${draft.emission.mode === 'automatic' ? 'Automatic stellar fit' : draft.emission.mode === 'manual' ? 'Manual weights' : 'Off'} · Signed residuals retained`}
            >
              {combination && draft.emission && (
                <StackEmissionControls
                  value={draft.emission}
                  combination={combination}
                  disabled={disabled}
                  onChange={(emission) => setDraft((current) => ({ ...current, emission }))}
                />
              )}
            </ProcessingStep>
          )}
          <ProcessingStep title="Process linear color" summary={linearSummary}>
            <div className="stack-linear-branches">
              <section className="stack-linear-branch" aria-label="Color branch">
                <header>
                  <strong>{narrowband ? 'Narrowband nebula' : 'Broadband color'}</strong>
                  <span>Before stretch</span>
                </header>
                {(channelToolsAvailable ||
                  !!draft.color_rc_astro?.steps.length ||
                  colorRcAstro) && (
                  <section
                    className="stack-color-channel-tools"
                    aria-label="Processing on the color channels together"
                  >
                    <StackRcAstroControls
                      label="Color channels"
                      heading="Processing on the color channels together"
                      config={draft.color_rc_astro}
                      result={colorRcAstro ?? undefined}
                      disabled={disabled}
                      categories={colorChannelCategories}
                      defaultsFor={colorChannelDefaults}
                      onChange={updateColorRcAstro}
                    />
                    <span className="processing-setups-hint">
                      Runs on the aligned color channels together, before color calibration and the
                      stretches. Correct only fixes star shapes and color fringes; NoiseXTerminator
                      also reduces color noise.
                    </span>
                    {colorRcAstro && (
                      <div className="stack-fits-downloads">
                        <StackFitsDownload href={colorRcAstro.fits_url}>
                          processed color channels FITS
                        </StackFitsDownload>
                      </div>
                    )}
                  </section>
                )}
                {!channelToolsAvailable &&
                  !draft.color_rc_astro?.steps.length &&
                  !colorRcAstro && (
                    <p className="processing-setups-hint">
                      No additional color-channel tools selected.
                    </p>
                  )}
                {narrowband && managesStars && <StackStarSeparationControls
                  label="Narrowband nebula" config={draft.narrowband?.nebula_star_separation}
                  result={starSeparation?.nebula_star_separation}
                  disabled={disabled || stars === 'narrowband'}
                  onChange={(nebula_star_separation) => changeNarrowband({ ...draft.narrowband,
                    shared_stretch: draft.narrowband?.shared_stretch ?? false, nebula_star_separation })} />}
                {calibrates && !narrowband && (
                  <ColorCalibrationSwitch
                    calibration={draft.color_calibration}
                    disabled={disabled}
                    onChange={(color_calibration) =>
                      setDraft((current) => ({
                        ...current,
                        color_calibration,
                      }))
                    }
                  />
                )}
                {combination === 'emission' && draft.emission && (
                  <StackEmissionControls
                    value={draft.emission}
                    combination={combination}
                    view="blend"
                    disabled={disabled}
                    onChange={(emission) => setDraft((current) => ({ ...current, emission }))}
                  />
                )}
              </section>
              {narrowband && managesStars && (
                <section className="stack-linear-branch" aria-label="RGB branch">
                  <header>
                    <strong>
                      {combination ? 'Broadband structure and RGB stars' : 'RGB stars'}
                    </strong>
                    <span>
                      {preparesRgbBranch ? 'Separate RGB branch' : 'Inactive for this star choice'}
                    </span>
                  </header>
                  <p className="processing-setups-hint">
                    RGB tools → Gaia color calibration → StarXTerminator. The Stars choice on the
                    color card controls whether RGB stars are restored.
                  </p>
                  {managesStars &&
                    narrowband &&
                    (channelToolsAvailable || draft.narrowband?.rgb_star_processing) && (
                      <section className="stack-color-channel-tools">
                        <StackRcAstroControls
                          label={combination ? 'RGB branch' : 'RGB stars'}
                          heading={combination ? 'RGB branch processing' : 'RGB star processing'}
                          config={draft.narrowband?.rgb_star_processing}
                          disabled={disabled || !preparesRgbBranch}
                          categories={colorChannelCategories}
                          onChange={(rgb_star_processing) =>
                            changeNarrowband({
                              ...draft.narrowband,
                              shared_stretch: draft.narrowband?.shared_stretch ?? false,
                              rgb_star_processing,
                            })
                          }
                        />
                        <p className="processing-setups-hint">
                          {combination
                            ? 'Runs BlurXTerminator or NoiseXTerminator on linear RGB before calibration and separation. This branch supplies broadband structure and optional RGB stars.'
                            : 'Runs BlurXTerminator or NoiseXTerminator on linear RGB before star calibration and separation. Applies when Stars uses RGB. The narrowband nebula keeps its own processing.'}
                        </p>
                      </section>
                    )}
                  {preparesRgbBranch && (
                    <ColorCalibrationSwitch
                      calibration={draft.color_calibration}
                      disabled={disabled}
                      onChange={(color_calibration) =>
                        setDraft((current) => ({
                          ...current,
                          color_calibration,
                        }))
                      }
                    />
                  )}
                  <StackStarSeparationControls label="RGB" config={draft.narrowband?.rgb_star_separation}
                    result={starSeparation?.rgb_star_separation} disabled={disabled || !preparesRgbBranch}
                    onChange={(rgb_star_separation) => changeNarrowband({ ...draft.narrowband,
                      shared_stretch: draft.narrowband?.shared_stretch ?? false, rgb_star_separation })} />
                </section>
              )}
            </div>
          </ProcessingStep>
          <ProcessingStep
            title={narrowband ? 'Stretch and narrowband balance' : 'Stretch channels'}
            summary={
              narrowband
                ? `${foraxx ? 'Foraxx mapping' : sharedNarrowband ? 'Shared Hα stretch' : 'Separate channel stretches'} · Balance ${draft.narrowband?.balance && !foraxx ? 'on' : 'off'}`
                : 'Input stretch stages'
            }
          >
            {narrowband && (
              <section className="stack-narrowband-controls">
                <label className="stack-stretch-field">
                  <span>Channel stretch</span>
                  <select
                    aria-label="Narrowband channel stretch"
                    disabled={disabled || foraxx}
                    value={draft.narrowband?.shared_stretch ? 'shared' : 'separate'}
                    onChange={(event) =>
                      changeNarrowband({
                        ...draft.narrowband,
                        shared_stretch: event.target.value === 'shared',
                      })
                    }
                  >
                    <option value="shared">Shared, reference Hα</option>
                    <option value="separate">Separate channel stretches</option>
                  </select>
                </label>
                <label>
                  <input
                    type="checkbox"
                    aria-label="Narrowband balance"
                    checked={!!draft.narrowband?.balance}
                    disabled={disabled || foraxx}
                    onChange={(event) =>
                      changeNarrowband({
                        ...draft.narrowband,
                        shared_stretch: draft.narrowband?.shared_stretch ?? false,
                        balance: event.target.checked
                          ? automaticNarrowbandProcessing({ ...draft, narrowband: undefined })
                              .narrowband?.balance
                          : undefined,
                      })
                    }
                  />{' '}
                  Narrowband balance
                </label>
                {foraxx && (
                  <p className="processing-setups-hint">
                    Foraxx uses its existing dynamic mapping; shared Hα stretching and narrowband
                    balance are not applied.
                  </p>
                )}
                {draft.narrowband?.balance && (
                  <div className="stack-narrowband-fields">
                    {(
                      [
                        'oiii_boost',
                        ...(roles.includes('sii') ? ['sii_boost'] : []),
                        'shadow_protection',
                      ] as const
                    ).map((key) => {
                      const balance = draft.narrowband!.balance!;
                      const field = key as 'oiii_boost' | 'sii_boost' | 'shadow_protection';
                      const label =
                        field === 'oiii_boost'
                          ? 'OIII boost'
                          : field === 'sii_boost'
                            ? 'SII boost'
                            : 'Shadow protection';
                      return (
                        <label className="stack-stretch-field" key={field}>
                          <span>{label}</span>
                          <input
                            type="number"
                            aria-label={label}
                            min={field === 'shadow_protection' ? 0 : 0.01}
                            max={field === 'shadow_protection' ? 1 : undefined}
                            step="0.05"
                            disabled={disabled || foraxx}
                            value={balance[field]}
                            onChange={(event) =>
                              changeNarrowband({
                                ...draft.narrowband!,
                                balance: { ...balance, [field]: event.target.valueAsNumber },
                              })
                            }
                          />
                        </label>
                      );
                    })}
                  </div>
                )}
                <div className="stack-narrowband-options">
                  {draft.narrowband?.balance && (
                    <label className="stack-stretch-field">
                      Exclude stars from balance statistics (radius in pixels)
                      <input
                        type="number"
                        aria-label="Balance star mask radius"
                        min="1"
                        max="64"
                        step="1"
                        disabled={disabled || foraxx}
                        value={draft.narrowband.balance.star_mask_radius ?? ''}
                        onChange={(event) =>
                          changeNarrowband({
                            ...draft.narrowband!,
                            balance: {
                              ...draft.narrowband!.balance!,
                              star_mask_radius:
                                event.target.value === '' ? null : event.target.valueAsNumber,
                            },
                          })
                        }
                      />
                      <small>
                        Blank includes stars. This changes curve statistics and keeps output
                        coverage.
                      </small>
                    </label>
                  )}
                  <label className="stack-stretch-field">
                    Reduce green excess
                    <input
                      type="number"
                      aria-label="Reduce green excess"
                      min="0"
                      max="1"
                      step="0.05"
                      disabled={disabled}
                      value={draft.narrowband?.green_reduction ?? 0}
                      onChange={(event) =>
                        changeNarrowband({
                          ...draft.narrowband,
                          shared_stretch: draft.narrowband?.shared_stretch ?? false,
                          green_reduction: event.target.valueAsNumber,
                        })
                      }
                    />
                    <small>
                      0 keeps mapped color; 1 removes green above both red and blue. Runs before
                      broadband structure and RGB stars.
                    </small>
                  </label>
                </div>
                {balanceReport && (
                  <ul>
                    {balanceReport.channels.map((channel) => (
                      <li key={channel.channel}>
                        {roleLabels[channel.channel as StackColorRole] ?? channel.channel}:{' '}
                        {channel.status}
                        {channel.reason &&
                          ` · ${channel.reason === 'too_little_signal' ? 'too little signal above the background' : channel.reason.replaceAll('_', ' ')}`}
                      </li>
                    ))}
                  </ul>
                )}
              </section>
            )}
            <div className="stack-color-stage-grid">
              {stretchRoles.map((role) => (
                <StageLane
                  key={role}
                  label={`${roleLabels[role]} input`}
                  stages={draft.input_stretches[role] ?? []}
                  channels={1}
                  sharedReference={sharedNarrowband && role !== 'ha' ? 'Hα' : undefined}
                  deconvolution={draft.input_deconvolutions[role]}
                  deconvolutionResult={deconvolutions[role]}
                  rcAstro={draft.input_rc_astro?.[role]}
                  rcAstroResult={rcAstro[role]}
                  inherited={followsCards ? inheritedFor(role) : undefined}
                  disabled={disabled}
                  onChange={(stages) => updateInput(role, stages)}
                  onDeconvolutionChange={
                    followsCards ? undefined : (config) => updateDeconvolution(role, config)
                  }
                  onRcAstroChange={
                    followsCards ? undefined : (config) => updateRcAstro(role, config)
                  }
                />
              ))}
            </div>
          </ProcessingStep>
          {managesStars && narrowband && (
            <ProcessingStep
              title="Combine and restore stars"
              summary={`${stars === 'automatic' || !stars ? `Automatic${resolvedStars ? ` → ${resolvedStars === 'rgb' ? 'RGB stars' : resolvedStars === 'narrowband' ? 'Narrowband stars' : 'No stars'}` : ' · RGB when available'}` : stars === 'rgb' ? 'RGB stars' : stars === 'none' ? 'No stars' : 'Narrowband stars'} · ${stars === 'none' || stars === 'narrowband' ? 'RGB stars inactive' : `${draft.narrowband?.rgb_star_stretch == null ? 'Auto MTF stars' : `Star Stretch ${draft.narrowband.rgb_star_stretch}`} · RGB reduction ${draft.narrowband?.star_reduction ?? 0}`}`}
            >
              {combination === 'broadband_structure' && draft.emission && (
                <StackEmissionControls
                  value={draft.emission}
                  combination={combination}
                  view="blend"
                  disabled={disabled}
                  onChange={(emission) => setDraft((current) => ({ ...current, emission }))}
                />
              )}
              <section className="stack-background-controls" aria-label="RGB star stretch">
                <header><strong>RGB star stretch</strong><span>After linear star separation</span></header>
                <label className="stack-stretch-field">
                  <span>Stretch</span>
                  <select aria-label="RGB star stretch" value={draft.narrowband?.rgb_star_stretch == null ? 'legacy' : 'star'}
                    disabled={disabled || stars === 'none' || stars === 'narrowband'}
                    onChange={(event) => changeNarrowband({ ...draft.narrowband,
                      shared_stretch: draft.narrowband?.shared_stretch ?? false,
                      rgb_star_stretch: event.target.value === 'star' ? defaultStarStretchAmount() : null,
                    })}>
                    <option value="star">Star Stretch</option><option value="legacy">Auto MTF (legacy)</option>
                  </select>
                  <small>StarXTerminator runs on linear RGB after optional BXT and color calibration.
                    Star Stretch then stretches only the extracted stars, using a SetiAstro-style tone curve.</small>
                </label>
                {draft.narrowband?.rgb_star_stretch != null && (
                  <label className="stack-stretch-field">
                    <span>Amount</span>
                    <input type="number" aria-label="RGB star stretch amount" min="0" max="8" step="0.1"
                      value={draft.narrowband.rgb_star_stretch}
                      disabled={disabled || stars === 'none' || stars === 'narrowband'}
                      onChange={(event) => changeNarrowband({ ...draft.narrowband,
                        shared_stretch: draft.narrowband?.shared_stretch ?? false,
                        rgb_star_stretch: event.target.valueAsNumber,
                      })} />
                    <small>Lower amounts keep stars fainter. 5 is the starting value; 0 keeps the linear
                      residual without a nonlinear lift. The nebula stretch is unchanged.</small>
                  </label>
                )}
              </section>
              {managesStars && narrowband && (
                <section className="stack-background-controls" aria-label="RGB star reduction">
                  <header>
                    <strong>RGB star reduction</strong>
                    <span>After star extraction</span>
                  </header>
                  <label className="stack-stretch-field">
                    <span>Amount</span>
                    <input
                      type="number"
                      aria-label="RGB star reduction"
                      min="0"
                      max="1"
                      step="0.05"
                      value={draft.narrowband?.star_reduction ?? 0}
                      disabled={disabled || stars === 'none' || stars === 'narrowband'}
                      onChange={(event) =>
                        changeNarrowband({
                          ...draft.narrowband,
                          shared_stretch: draft.narrowband?.shared_stretch ?? false,
                          star_reduction: event.target.valueAsNumber,
                        })
                      }
                    />
                    <small>
                      0 keeps the extracted RGB stars. Increase to make them smaller and fainter
                      while preserving their color. Applies when Stars uses RGB; the starless nebula
                      is unchanged.
                    </small>
                  </label>
                </section>
              )}
            </ProcessingStep>
          )}
          <ProcessingStep
            title="Finish RGB"
            summary={
              draft.output_stretches.length
                ? `${draft.output_stretches.length} output stretch stage${draft.output_stretches.length === 1 ? '' : 's'}`
                : 'No additional output stretch'
            }
          >
            <StageLane
              label="RGB output"
              output
              stages={draft.output_stretches}
              channels={3}
              disabled={disabled}
              onChange={(output_stretches) =>
                setDraft((current) => ({
                  ...current,
                  output_stretches,
                }))
              }
            />
          </ProcessingStep>
        </ol>
        {(error ?? applyError) && (
          <div className="stack-stretch-error" role="alert">
            {error ?? applyError}
          </div>
        )}
        <div className="stack-stretch-actions">
          <button type="button" disabled={disabled || !changed} onClick={submit}>
            Apply processing stack
          </button>
          <button
            type="button"
            disabled={disabled || !changed}
            onClick={() => {
              setDraft(cloneProcessing(baseline));
              setError(null);
            }}
          >
            Revert edits
          </button>
          <button
            type="button"
            disabled={disabled}
            onClick={() => {
              setDraft(cloneProcessing(defaults));
              setError(null);
            }}
          >
            Reset defaults
          </button>
        </div>
      </div>
    </details>
  );
}
