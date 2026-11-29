import { startingStretchColorStrategy, startingStretchModel } from '../api/stepDefaults';
import type { StackStretchModel, StackStretchRequest } from '../api/types';

export type StretchModelType = StackStretchModel['type'];

export const stretchModelLabels: Record<StretchModelType, string> = {
  identity: 'Identity',
  linear: 'Linear range',
  asinh: 'Asinh',
  'percentile-asinh': 'Percentile asinh',
  mtf: 'MTF',
  ghs: 'Generalized hyperbolic',
  'auto-mtf': 'Auto MTF',
  'median-anchor': 'Median anchor',
  layered: 'Layered',
};

/** The model a new stretch of this kind starts with: the same values PSF
 *  Studio starts it with. */
export function defaultStretchModel(type: StretchModelType): StackStretchModel {
  return startingStretchModel(type);
}

export function defaultStretchRequest(
  type: StretchModelType = 'auto-mtf'
): StackStretchRequest {
  return {
    model: defaultStretchModel(type),
    color_strategy: startingStretchColorStrategy(),
  };
}
