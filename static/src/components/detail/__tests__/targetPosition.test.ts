import { describe, expect, it } from 'vitest';
import type { AstrometryAnalysis } from '../../../api/types';
import { strayFromTarget } from '../targetPosition';

// A 2,970″ short side: 2,160 px at 1.375″/px.
function analysis(extra: Partial<AstrometryAnalysis>, separation: number, inFrame = true): AstrometryAnalysis {
  return {
    image_id: 1,
    status: 'solved',
    mode: 'hinted',
    solution: { center_ra_deg: 10, center_dec_deg: 41, pixel_scale_arcsec_per_pixel: 1.375, image_width: 3840, image_height: 2160 },
    pointing: { target_in_frame: inFrame, separation_arcsec: separation },
    catalog_hits: [],
    ...extra,
  } as unknown as AstrometryAnalysis;
}

describe('strayFromTarget', () => {
  it('needs a tenth of the field or more between the target and a pixel solve', () => {
    expect(strayFromTarget(analysis({}, 12))).toBe(false);
    expect(strayFromTarget(analysis({}, 296))).toBe(false);
    expect(strayFromTarget(analysis({}, 297))).toBe(true);
    expect(strayFromTarget(analysis({ mode: 'blind' }, 800))).toBe(true);
    expect(strayFromTarget(analysis({}, 6226, false))).toBe(true);
  });

  it('ignores embedded WCS and frames that did not solve', () => {
    expect(strayFromTarget(analysis({ mode: 'embedded_wcs' }, 6226, false))).toBe(false);
    expect(strayFromTarget(analysis({ status: 'failed' }, 6226, false))).toBe(false);
  });
});
