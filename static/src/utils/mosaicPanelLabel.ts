import type { MosaicPanel } from '../api/types';

/** What a mosaic's panel is called in the Library: the name its target's
 *  name gives it, or its id (`r1c2`) without one. */
export const mosaicPanelLabel = (panel: Pick<MosaicPanel, 'panel_id' | 'panel_name'>) => panel.panel_name ?? panel.panel_id;
