/**
 * The values each processing step starts with, as PSF Studio and the server
 * have them.
 *
 * `../generated/stepDefaults.json` is written from the core crate
 * (`crates/psf-studio-core/src/studio/step_defaults.rs`) by
 * `src/web_step_defaults.rs`. A Rust test fails when the file differs from the
 * core. Do not edit the file or write a starting value in a component: read
 * it here. To change a value, change it in the core and run
 * `PSF_GUARD_WRITE_STEP_DEFAULTS=1 cargo test -p psf-guard --lib web_step_defaults`.
 */
import generated from '../generated/stepDefaults.json';
import type {
  StackBackgroundConfig,
  StackBackgroundExtraction,
  StackColorCalibration,
  StackColorProcessing,
  StackColorRole,
  StackDeconvolutionConfig,
  StackEmissionProcessing,
  StackStretchColorStrategy,
  StackStretchModel,
} from './types';

export type StretchModelType = StackStretchModel['type'];
export type BackgroundModelKind = StackBackgroundConfig['model']['kind'];
export type EmissionLineSettings = NonNullable<StackEmissionProcessing['lines'][StackColorRole]>;
export type NarrowbandBalance =
  NonNullable<NonNullable<StackColorProcessing['narrowband']>['balance']>;

/** The file's contents. The Rust test keeps the file equal to the core, and
 *  `stepDefaults.test.ts` checks that each value has this form. */
interface StepDefaultsFile {
  stretch: {
    starting_kind: string;
    color_strategy: StackStretchColorStrategy;
    models: Partial<Record<string, StackStretchModel>>;
  };
  deconvolution: StackDeconvolutionConfig;
  star_stretch: { amount: number };
  emission: Pick<StackEmissionProcessing, 'mode' | 'positive_contribution' | 'broadband_amount'> & {
    lines: Partial<Record<string, EmissionLineSettings>>;
  };
  background_extraction: StackBackgroundExtraction;
  background_models: Partial<Record<string, StackBackgroundConfig['model']>>;
  color_calibration: StackColorCalibration;
  narrowband_balance: NarrowbandBalance;
}

const file = generated as unknown as StepDefaultsFile;

/** A value from the file, copied so a caller can change its own. A value the
 *  file lacks is an error in the build, not a setting to guess. */
function starting<T>(value: T | undefined, description: string): T {
  if (value === undefined || value === null) {
    throw new Error(
      `stepDefaults.json has no ${description}. Add it to src/web_step_defaults.rs and rewrite the file.`
    );
  }
  return structuredClone(value);
}

/** The model a new stretch of this kind starts with. */
export function startingStretchModel(type: StretchModelType): StackStretchModel {
  const model = starting(file.stretch.models[type], `starting model for the "${type}" stretch`);
  if (model.type !== type) {
    throw new Error(`stepDefaults.json has a "${model.type}" model for the "${type}" stretch.`);
  }
  return model;
}

/** The kind a stretch starts as when a person adds one: the kind PSF Studio
 *  starts an input's first Stretch step as. */
export function startingStretchKind(): StretchModelType {
  const kind = starting(file.stretch.starting_kind, 'starting stretch kind') as StretchModelType;
  return startingStretchModel(kind).type;
}

/** How a new stretch treats color. */
export function startingStretchColorStrategy(): StackStretchColorStrategy {
  return starting(file.stretch.color_strategy, 'stretch color strategy');
}

/** The settings deconvolution starts with when a person turns it on. */
export function startingDeconvolution(): StackDeconvolutionConfig {
  return starting(file.deconvolution, 'deconvolution settings');
}

/** The amount a Star stretch starts with. */
export function startingStarStretchAmount(): number {
  return starting(file.star_stretch?.amount, 'Star stretch amount');
}

/** The continuum subtraction settings the web UI writes, without the lines. */
export function startingEmission(): Pick<
  StackEmissionProcessing, 'mode' | 'positive_contribution' | 'broadband_amount'
> {
  const emission = starting(file.emission, 'continuum subtraction settings');
  return {
    mode: starting(emission.mode, 'continuum mode'),
    positive_contribution: starting(emission.positive_contribution, 'positive contribution setting'),
    broadband_amount: starting(emission.broadband_amount, 'broadband amount'),
  };
}

/** The settings one emission line starts with. */
export function startingEmissionLine(role: StackColorRole): EmissionLineSettings {
  return starting(file.emission?.lines?.[role], `emission line settings for "${role}"`);
}

/** The background extraction a new one starts with. */
export function startingBackgroundExtraction(): StackBackgroundExtraction {
  return starting(file.background_extraction, 'background extraction settings');
}

/** The settings a background model of this kind starts with. */
export function startingBackgroundModel(kind: BackgroundModelKind): StackBackgroundConfig['model'] {
  const model = starting(file.background_models[kind], `"${kind}" background model`);
  if (model.kind !== kind) {
    throw new Error(`stepDefaults.json has a "${model.kind}" model for the "${kind}" background.`);
  }
  return model;
}

/** The color calibration a new one starts with. */
export function startingColorCalibration(): StackColorCalibration {
  return starting(file.color_calibration, 'color calibration settings');
}

/** The narrowband balance a person starts with when they turn it on. */
export function startingNarrowbandBalance(): NarrowbandBalance {
  return starting(file.narrowband_balance, 'narrowband balance settings');
}
