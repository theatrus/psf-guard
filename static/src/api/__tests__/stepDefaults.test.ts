import { afterEach, describe, expect, it, vi } from 'vitest';
import generated from '../../generated/stepDefaults.json';
import { offeredStretchModels, type StretchModelType } from '../../components/stacks/stackStretchModels';
import {
  startingBackgroundExtraction,
  startingBackgroundModel,
  startingColorCalibration,
  startingDeconvolution,
  startingEmission,
  startingEmissionLine,
  startingNarrowbandBalance,
  startingStarStretchAmount,
  startingStretchColorStrategy,
  startingStretchKind,
  startingStretchModel,
  type BackgroundModelKind,
} from '../stepDefaults';

const offeredStretches = offeredStretchModels;
const offeredBackgrounds: BackgroundModelKind[] = [
  'automatic', 'polynomial', 'radial_basis', 'multiscale',
];

/** Every number in a value is finite, and no setting is left undefined. */
function expectComplete(value: unknown, path: string) {
  if (typeof value === 'number') {
    expect(Number.isFinite(value), path).toBe(true);
  } else if (Array.isArray(value)) {
    value.forEach((item, index) => expectComplete(item, `${path}[${index}]`));
  } else if (value && typeof value === 'object') {
    for (const [key, inner] of Object.entries(value)) expectComplete(inner, `${path}.${key}`);
  } else {
    expect(value, path).not.toBeUndefined();
  }
}

describe('step starting values', () => {
  afterEach(() => vi.doUnmock('../../generated/stepDefaults.json'));

  it('has a starting model for every stretch the UI offers', () => {
    for (const type of offeredStretches) {
      const model = startingStretchModel(type);
      expect(model.type).toBe(type);
      expectComplete(model, type);
    }
    expect(Object.keys(generated.stretch.models).sort()).toEqual([...offeredStretches].sort());
  });

  it('starts a new stretch as the kind the core starts one as', () => {
    expect(generated.stretch.starting_kind).toBe('layered-hdr');
    expect(startingStretchKind()).toBe(generated.stretch.starting_kind);
    expect(offeredStretches).toContain(startingStretchKind());
  });

  it('has the settings each stretch editor shows', () => {
    // The fields the editor reads for each kind. A field Seiza renames would
    // leave its control empty. Kinds the UI does not offer have no entry.
    const fields: Partial<Record<StretchModelType, string[]>> = {
      identity: [],
      linear: ['black', 'white'],
      asinh: ['black', 'white', 'strength'],
      'percentile-asinh': ['black_percentile', 'white_percentile', 'strength'],
      mtf: ['shadows', 'midtone', 'highlights'],
      ghs: [
        'stretch_factor', 'local_intensity', 'symmetry_point', 'protect_shadows',
        'protect_highlights', 'black', 'white',
      ],
      'auto-mtf': ['target_median', 'shadows_clip'],
      'median-anchor': [
        'target_median', 'black_point_sigma', 'curves_boost', 'hdr_amount', 'hdr_knee', 'normalize',
      ],
      layered: [
        'target_background', 'aggressiveness', 'dynamic_range_compression', 'scale_separation',
        'contrast_recovery', 'saturation_amount', 'saturation_boost', 'lightness_mask',
      ],
      'layered-hdr': [
        'target_background', 'aggressiveness', 'contrast_recovery', 'knee', 'core_compression',
        'core_threshold', 'core_scale', 'sky_floor',
      ],
    };
    for (const type of offeredStretches) {
      const expected = fields[type];
      expect(expected, type).toBeDefined();
      expect(Object.keys(startingStretchModel(type))).toEqual(
        expect.arrayContaining(['type', ...(expected ?? [])])
      );
    }
  });

  it('has a starting model for every background kind the UI offers', () => {
    for (const kind of offeredBackgrounds) {
      const model = startingBackgroundModel(kind);
      expect(model.kind).toBe(kind);
      expectComplete(model, kind);
    }
    expect(Object.keys(generated.background_models).sort()).toEqual([...offeredBackgrounds].sort());
    expect(startingBackgroundExtraction().config.model).toEqual(startingBackgroundModel('automatic'));
  });

  it('has every other starting value the UI writes', () => {
    expect(startingStretchColorStrategy()).toBe('linked');
    expect(Object.keys(startingDeconvolution()).sort()).toEqual([
      'amount', 'iterations', 'max_correction', 'noise_fraction', 'psf_fwhm_pixels',
    ]);
    expectComplete(startingDeconvolution(), 'deconvolution');
    expect(Number.isFinite(startingStarStretchAmount())).toBe(true);
    expect(Object.keys(startingEmission()).sort()).toEqual([
      'broadband_amount', 'mode', 'positive_contribution',
    ]);
    for (const role of ['ha', 'oiii', 'sii'] as const) {
      expect(Object.keys(startingEmissionLine(role)).sort()).toEqual([
        'amount', 'coefficients', 'reference_flux_ratios',
      ]);
    }
    expect(Object.keys(startingColorCalibration()).sort()).toEqual([
      'enabled', 'filters', 'narrowband', 'neutralize_background', 'sensor', 'white_reference',
    ]);
    expect(startingNarrowbandBalance()).toMatchObject({
      has_sii: expect.any(Boolean),
      shadow_protection: expect.any(Number),
      oiii_boost: expect.any(Number),
      sii_boost: expect.any(Number),
      max_samples: expect.any(Number),
    });
    expectComplete(startingBackgroundExtraction().strength, 'strength');
  });

  it('gives each caller its own copy', () => {
    const first = startingDeconvolution();
    first.amount = 0.9;
    expect(startingDeconvolution().amount).not.toBe(0.9);
  });

  it('fails when the file lacks a kind, rather than starting from a guess', async () => {
    vi.resetModules();
    vi.doMock('../../generated/stepDefaults.json', () => ({
      default: {
        ...generated,
        stretch: { ...generated.stretch, models: { identity: { type: 'identity' } } },
        background_models: {},
      },
    }));
    const lacking = await import('../stepDefaults');
    expect(lacking.startingStretchModel('identity')).toEqual({ type: 'identity' });
    expect(() => lacking.startingStretchModel('ghs')).toThrow(/no starting model for the "ghs" stretch/);
    // The starting kind must be a kind the file has a model for.
    expect(() => lacking.startingStretchKind()).toThrow(/"layered-hdr" stretch/);
    expect(() => lacking.startingBackgroundModel('multiscale')).toThrow(/"multiscale" background model/);
    vi.resetModules();
  });
});
