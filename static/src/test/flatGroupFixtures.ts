// Flat group answers for tests, with every field the server always sends.
// Pass only the fields a test is about.

import type {
  FlatChangeEvent,
  FlatFamily,
  FlatGroup,
  FlatGroupsRig,
  FlatSpot,
  FlatSpotTotals,
  FlatSplit,
} from '../api/types';

export const NO_SPOTS: FlatSpotTotals = {
  counted: 0,
  within_tolerance: 0,
  by_kind: {},
  by_shape: {},
  listed: 0,
};

export function flatSpot(spot: Partial<FlatSpot> = {}): FlatSpot {
  return {
    kind: 'new',
    darker: true,
    x: 0,
    y: 0,
    radius: 10,
    peak_pct: 0.3,
    shape: 'compact',
    hole: null,
    bounds: [0, 0, 0, 0],
    within_tolerance: false,
    offset_px: null,
    ...spot,
  };
}

export function flatGroup(group: Partial<FlatGroup> = {}): FlatGroup {
  return {
    key: 'group',
    first_night: '2026-09-01',
    last_night: '2026-09-01',
    frames: 0,
    sessions: [],
    pairs: [],
    widest: null,
    ...group,
  };
}

export function flatSplit(split: Partial<FlatSplit> = {}): FlatSplit {
  return {
    before_response: 'before',
    after_response: 'after',
    before_night: '2026-09-01',
    after_night: '2026-09-02',
    start: 0,
    end: 0,
    dust_pct: null,
    broad_pct: null,
    vignetting_pct: null,
    vignetting: [],
    reason: '',
    event_key: null,
    spots: [],
    spot_totals: NO_SPOTS,
    by_hand: null,
    choice: null,
    ...split,
  };
}

export function flatEvent(event: Partial<FlatChangeEvent> = {}): FlatChangeEvent {
  return {
    key: 'event',
    start: 0,
    end: 0,
    what: '',
    dust_pct: 0,
    broad_pct: 0,
    vignetting_pct: 0,
    vignetting: [],
    camera_side: false,
    filters: [],
    rotations: [],
    spots: [],
    spot_totals: NO_SPOTS,
    before_response: 'before',
    after_response: 'after',
    within_flat_run: false,
    ...event,
  };
}

export function flatFamily(family: Partial<FlatFamily> = {}): FlatFamily {
  return {
    key: 'family',
    filter: null,
    rotation: null,
    angles: [],
    angle_label: '',
    groups: [],
    splits: [],
    joins: [],
    ...family,
  };
}

export function flatRig(rig: Partial<FlatGroupsRig> = {}): FlatGroupsRig {
  return {
    rig_uuid: 'rig',
    name: 'Rig',
    measured: true,
    dust_limit_pct: 1,
    pattern_limit_pct: 2,
    own_limits: [],
    angle_term: null,
    angle_pairs: 0,
    clock: [],
    events: [],
    families: [],
    unmeasured: [],
    orphaned: [],
    ...rig,
  };
}
