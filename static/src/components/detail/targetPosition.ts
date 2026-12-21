import type { AstrometryAnalysis } from '../../api/types';

/** Whether a frame's own pixel solve puts the target a tenth of the field's
 *  short side or more from the frame's center: the smallest move Fix target
 *  position makes. Embedded WCS does not count, because it does not prove
 *  where the pixels point. */
export function strayFromTarget(analysis: AstrometryAnalysis): boolean {
  const { solution, pointing } = analysis;
  if (analysis.status !== 'solved' || (analysis.mode !== 'hinted' && analysis.mode !== 'blind') || !solution || !pointing) {
    return false;
  }
  if (!pointing.target_in_frame) return true;
  const scale = solution.pixel_scale_arcsec_per_pixel;
  const shortSide = scale != null ? scale * Math.min(solution.image_width, solution.image_height) : NaN;
  return Number.isFinite(shortSide) && shortSide > 0 && pointing.separation_arcsec >= 0.1 * shortSide;
}
