import type {BackgroundConfig, ColorContinuum, EmissionProcessing, StackBackgroundExtraction, StackColorCalibration, StackCombinedColorRecipe, StackColorJob, StackColorProcessing, StackColorRole} from '../../api/types';
import {
  startingBackgroundExtraction,
  startingBackgroundModel,
  startingColorCalibration,
  startingEmission,
  startingEmissionLine,
  startingNarrowbandBalance,
  startingStarStretchAmount,
} from '../../api/stepDefaults';
import { defaultStretchRequest } from './stackStretchModels';

export const BACKGROUND_COLOR_CACHE_VERSION = 4;

/** Every channel a color preview can use, in display order. */
export const ALL_COLOR_ROLES: StackColorRole[] = [
  'luminance', 'red', 'green', 'blue', 'ha', 'oiii', 'sii',
];

// Each default below is the value PSF Studio starts the step with. They are
// read from `../api/stepDefaults`; do not write a starting value here.

export function defaultBackgroundModel(
  kind: BackgroundConfig['model']['kind'] = 'automatic'
): BackgroundConfig['model'] {
  return startingBackgroundModel(kind);
}

export function defaultBackgroundExtraction(): StackBackgroundExtraction {
  return startingBackgroundExtraction();
}

export function defaultColorCalibration(): StackColorCalibration {
  // The filter set, sensor and narrowband switch are left out while they
  // are at their defaults, as the server's Default setup leaves them out:
  // the switch reads a missing one as its default.
  const { filters, sensor, narrowband, ...calibration } = startingColorCalibration();
  return {
    ...calibration,
    ...(filters && filters !== 'none' ? { filters } : {}),
    ...(sensor && sensor !== 'auto' ? { sensor } : {}),
    ...(narrowband ? { narrowband } : {}),
  };
}

/** Whether a composition of these channels can be color calibrated: RGB and
 *  LRGB can, false-color narrowband palettes cannot. */
export function colorCalibrationApplies(roles: StackColorRole[]): boolean {
  return (['red', 'green', 'blue'] as const).every((role) => roles.includes(role));
}

/** The built-in color pipeline, for these channels. Its inputs run the
 *  deconvolution and RC-Astro steps their channel cards applied. The server
 *  seeds the "Default" Color setup with this pipeline for every channel
 *  (crates/shared/psf-studio-core/src/default_color.json, checked by a test), and new
 *  color builds start from whichever setup is marked default; this is the
 *  fallback when the server's choice is not available. */
export function defaultColorProcessing(roles: StackColorRole[]): StackColorProcessing {
  return {
    input_processing: 'channels',
    background_extraction: defaultBackgroundExtraction(),
    input_deconvolutions: {},
    input_rc_astro: {},
    input_stretches: Object.fromEntries(
      roles.map((role) => [role, [defaultStretchRequest('auto-mtf')]])
    ),
    output_stretches: [],
    ...(colorCalibrationApplies(roles) ? { color_calibration: defaultColorCalibration() } : {}),
  };
}

/** The amount an RGB Star stretch starts with when a person chooses it. */
export function defaultStarStretchAmount(): number {
  return startingStarStretchAmount();
}

/** Explicit starting recipe for a new automatic narrowband card. Existing
 *  artifacts keep their saved pipeline. Preserve custom per-filter stretches. */
export function automaticNarrowbandProcessing(processing: StackColorProcessing): StackColorProcessing {
  if (processing.narrowband) return processing;
  const stages = ['ha', 'oiii', 'sii'].flatMap((role) => {
    const value = processing.input_stretches[role as StackColorRole];
    return value ? [JSON.stringify(value)] : [];
  });
  return {
    ...processing,
    narrowband: {
      rgb_star_stretch: defaultStarStretchAmount(),
      shared_stretch: stages.every((value) => value === stages[0]),
      balance: startingNarrowbandBalance(),
    },
  };
}

/** Drop tool settings for inputs that a changed star choice no longer uses. */
export function retainColorInputRoles(processing: StackColorProcessing, roles: StackColorRole[]): StackColorProcessing {
  const keep = <T,>(entries: Partial<Record<StackColorRole, T>>) => Object.fromEntries(
    Object.entries(entries).filter(([role]) => roles.includes(role as StackColorRole))
  );
  return {
    ...processing,
    input_stretches: keep(processing.input_stretches),
    input_deconvolutions: keep(processing.input_deconvolutions ?? {}),
    input_rc_astro: keep(processing.input_rc_astro ?? {}),
  };
}

/** What a color build of these channels runs: the preview's own processing,
 *  or, for a new or outdated preview, `defaults` for its channels. */
export function processingForColorBuild(
  artifact: Pick<StackColorJob, 'cache_version' | 'processing'> | undefined,
  roles: StackColorRole[],
  defaults: (roles: StackColorRole[]) => StackColorProcessing = defaultColorProcessing
): StackColorProcessing {
  if (!artifact || artifact.cache_version < BACKGROUND_COLOR_CACHE_VERSION) {
    return defaults(roles);
  }
  const processing = artifact.processing ?? defaults(roles);
  return {
    ...processing,
    background_extraction: processing.background_extraction
      ? {
          ...processing.background_extraction,
          strength: processing.background_extraction.strength ?? 1,
          protect_catalog_emission:
            processing.background_extraction.protect_catalog_emission ?? true,
        }
      : null,
    input_deconvolutions: processing.input_deconvolutions ?? {},
    input_rc_astro: processing.input_rc_astro ?? {},
  };
}

/** How the continuum follows color, when it does. Manual weights and Off do not. */
export function continuumByColor(emission: EmissionProcessing): ColorContinuum | null {
  return (emission.mode === 'automatic' && emission.color) || null;
}

/** Why the color settings cannot be built, or null when they can. */
export function continuumByColorProblem(emission: EmissionProcessing): string | null {
  const color = continuumByColor(emission);
  if (!color) return null;
  const within = (value: number, low: number, high: number) => value >= low && value <= high;
  if (!within(color.strength, 0.5, 1.5) || !within(color.core_strength, 0.5, 1.5) || !within(color.edge, 3, 60)) {
    return 'Enter Strength % and Core strength % from 50 to 150, and Color cutoff from 3 to 60';
  }
  return emission.flux_calibration
    ? 'Remove the flux calibration, or choose One scale as the Method'
    : null;
}

/** The Subtract continuum step's summary. */
export function continuumSummary(emission: EmissionProcessing): string {
  if (emission.mode === 'off') return 'Off';
  if (emission.mode === 'manual') return 'Manual weights';
  const colors = continuumByColor(emission)?.colors;
  return colors === 'stars' ? 'Stars' : colors === 'galaxy' ? 'Galaxy' : 'One scale';
}

/** Combined recipes opt into continuum processing; ordinary saved recipes keep their settings. */
export function combinedColorProcessing(processing: StackColorProcessing, combination: StackCombinedColorRecipe | undefined, roles: StackColorRole[]): StackColorProcessing {
  if (!combination) {
    const next = { ...processing }; delete next.emission; return next;
  }
  const lines = Object.fromEntries(roles.filter((r) => ['ha', 'oiii', 'sii'].includes(r)).map((role) => [role,
    processing.emission?.lines[role] ?? startingEmissionLine(role)]));
  return { ...processing, emission: { ...startingEmission(), ...processing.emission, lines } };
}
