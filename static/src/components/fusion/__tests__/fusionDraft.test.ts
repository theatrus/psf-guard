import { describe, expect, it } from 'vitest';
import { addRow, draftOf, formOf, formProblem, pick, withRigs } from '../fusionDraft';
import { fused, long, proposal, third, wide } from './fixtures';

const form = () => formOf(fused.project, fused.members);

describe('the form of a fused project', () => {
  it('saves what it read, with the ids of its targets', () => {
    expect(draftOf(form())).toEqual({
      name: 'North field',
      cover: 'one_frame',
      mosaic: false,
      members: [wide.member, long.member],
      targets: [{ ...proposal.draft.targets[0], id: 'target-1' }],
    });
  });

  it("keeps the targets of a rig that cannot be read", () => {
    const away = { ...long, project_id: undefined, problem: 'Not registered', targets: [] };
    // The server gives a target its number.
    const targets = fused.project.targets.map(({ id, name, members }) => ({ id, name, members }));
    expect(draftOf(formOf(fused.project, [wide, away])).targets).toEqual(targets);
  });

  it('moves a target to the row it is chosen in', () => {
    const two = addRow(form());
    const moved = pick(two, two.rows[1].key, 1, 'l-1');
    expect(moved.rows.map((row) => row.picks)).toEqual([['w-1', null], [null, 'l-1']]);
    expect(formProblem(moved)).toMatch(/at least two rigs/);
    // In a mosaic a panel may come from one rig.
    expect(formProblem({ ...moved, mosaic: true })).toBeNull();
  });

  it('leaves out an empty row and names a row after its first target', () => {
    const two = addRow(addRow({ ...form(), mosaic: true }));
    const saved = draftOf(pick(two, two.rows[1].key, 0, 'w-2'));
    expect(saved.targets.map(({ name, panel }) => [name, panel])).toEqual([['Field', 1], ['Field east', 2]]);
  });

  it('keeps the matches a person made when a rig is added', () => {
    const edited = pick(form(), 0, 0, 'w-2');
    const added = withRigs(edited, {
      draft: {
        ...proposal.draft,
        members: [wide.member, long.member, third.member],
        targets: [{ name: 'Field', members: [
          { catalog: 'wide', target: 'w-1' }, { catalog: 'long', target: 'l-1' }, { catalog: 'third', target: 't-1' },
        ] }],
      },
      members: [wide, long, third],
    });
    expect(added.rows).toEqual([expect.objectContaining({ id: 'target-1', picks: ['w-2', 'l-1', 't-1'] })]);
  });

  it('adds the targets no row has only when it is asked to', () => {
    const matched = (mosaic: boolean) => ({
      draft: {
        ...proposal.draft,
        mosaic,
        targets: [
          proposal.draft.targets[0],
          { name: 'Field east', members: [{ catalog: 'wide', target: 'w-2' }] },
        ],
      },
      members: [wide, long],
    });
    const picks = (mosaic: boolean, except?: ReadonlySet<string>) =>
      withRigs({ ...form(), mosaic }, matched(mosaic), except).rows.map((row) => row.picks);
    expect(picks(true)).toEqual([['w-1', 'l-1']]);
    expect(picks(true, new Set())).toEqual([['w-1', 'l-1'], ['w-2', null]]);
    expect(picks(true, new Set(['w-2']))).toEqual([['w-1', 'l-1']]);
    // One rig's target has nothing to be fused with outside a mosaic.
    expect(picks(false, new Set())).toEqual([['w-1', 'l-1']]);
  });

  it('drops the targets of a rig that is taken out', () => {
    const left = withRigs(form(), { draft: { ...proposal.draft, members: [long.member], targets: [] }, members: [long] });
    expect(left.rows.map((row) => row.picks)).toEqual([['l-1']]);
  });
});
