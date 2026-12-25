import type { FusedMemberView, FusedProjectView, FusionProposal } from '../../../api/types';

export const wide: FusedMemberView = {
  member: { catalog: 'wide', catalog_name: 'Wide rig', project: 'p-1', project_name: 'North field' },
  project_id: 1,
  targets: [{ target: 'w-1', name: 'Field' }, { target: 'w-2', name: 'Field east' }],
};
export const long: FusedMemberView = {
  member: { catalog: 'long', catalog_name: 'Long rig', project: 'p-2', project_name: 'North field' },
  project_id: 7,
  targets: [{ target: 'l-1', name: 'Field' }],
};
export const third: FusedMemberView = {
  member: { catalog: 'third', catalog_name: 'Third rig', project: 'p-3', project_name: 'North field' },
  project_id: 3,
  targets: [{ target: 't-1', name: 'Field' }],
};

export const proposal: FusionProposal = {
  draft: {
    name: 'North field',
    cover: 'one_frame',
    mosaic: false,
    members: [wide.member, long.member],
    targets: [{ name: 'Field', members: [{ catalog: 'wide', target: 'w-1' }, { catalog: 'long', target: 'l-1' }] }],
  },
  members: [wide, long],
};

export const fused: FusedProjectView = {
  project: {
    ...proposal.draft,
    id: 'fused-1',
    number: 12,
    revision: 4,
    targets: [{ ...proposal.draft.targets[0], id: 'target-1', number: 13 }],
  },
  members: [wide, long],
  channels: [
    {
      target: 'target-1',
      target_name: 'Field',
      filter: 'Ha',
      state: 'out_of_date',
      changes: ['Long rig has a newer stack.'],
      stack: {
        id: 'stack-1',
        created_unix_seconds: 1_790_000_000,
        summary: '2 stacks fused',
        notes: [],
        frames: 40,
        exposure_seconds: 12_000,
        sources: [{
          catalog: 'wide', catalog_name: 'Wide rig', project_name: 'North field', target_name: 'Field',
          project_id: 1, target_id: 11, filter: 'H', frames: 30, exposure_seconds: 9_000,
          part: { scale_arcsec: 2.4, nights: ['2026-01-02'], masters: 2, share: 0.75, star_width_arcsec: 4.1, missing: 0 },
        }, {
          catalog: 'gone', catalog_name: 'Old rig', project_name: 'North field', target_name: 'Field',
          filter: 'Ha', frames: 10, exposure_seconds: 3_000,
          part: { scale_arcsec: 1.2, nights: [], masters: 0, share: 0.25, missing: 0.4 },
        }],
      },
      sources: [],
    },
    { target: 'target-1', target_name: 'Field', filter: 'OIII', state: 'new', changes: [], sources: [] },
  ],
};
