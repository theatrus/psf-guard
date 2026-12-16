import {
  startingStretchColorStrategy,
  startingStretchKind,
  startingStretchModel,
} from '../../api/stepDefaults';
import type { StackStretchModel, StackStretchRequest } from '../../api/types';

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
  'layered-hdr': 'Layered, HDR',
};

/** Whether a stretch is one of the layered kinds. A layered stretch carries
 *  color by luminance, so it has no color strategy to choose and Seiza
 *  refuses it on unlinked channels. */
export function isLayeredStretch(type: StretchModelType): boolean {
  return type === 'layered' || type === 'layered-hdr';
}

/** The model a new stretch of this kind starts with: the same values PSF
 *  Studio starts it with. */
export function defaultStretchModel(type: StretchModelType): StackStretchModel {
  return startingStretchModel(type);
}

/** A stretch of this kind with the settings a new one starts with. */
export function defaultStretchRequest(type: StretchModelType): StackStretchRequest {
  return {
    model: defaultStretchModel(type),
    color_strategy: startingStretchColorStrategy(),
  };
}

/** The stretch a person starts with when they add one to a stack that has
 *  none: Layered, HDR, as in PSF Studio. The kind comes from the core. */
export function newStretchRequest(): StackStretchRequest {
  return defaultStretchRequest(startingStretchKind());
}
