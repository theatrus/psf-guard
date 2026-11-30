import { describe, expect, it } from 'vitest';
import type { StudioEditCommand } from '../../../api/types';
import { replacedBy, withCommand, withCommands } from '../edits';

const exposure = (value: number): StudioEditCommand =>
  ({ command: 'set_step_setting', step: 's', path: 'exposure', value });

describe('picture edits', () => {
  it('keeps one command for a setting that was set several times in a row', () => {
    const commands = [exposure(0.1), exposure(0.2), exposure(0.3)].reduce(withCommand, [] as StudioEditCommand[]);
    expect(commands).toEqual([exposure(0.3)]);
  });

  it('keeps an earlier command that another command follows', () => {
    const kind: StudioEditCommand = { command: 'set_step_setting', step: 's', path: 'model/type', value: 'ghs' };
    const commands = withCommands([], [exposure(0.1), kind, exposure(0.2)]);
    expect(commands).toEqual([exposure(0.1), kind, exposure(0.2)]);
  });

  it('never replaces a command that adds, removes or chooses', () => {
    const add: StudioEditCommand = { command: 'add_picture_step', operation: 'Curves' };
    expect(replacedBy(add)).toBeNull();
    expect(withCommands([], [add, add])).toHaveLength(2);
    expect(replacedBy({ command: 'choose_palette', name: 'SHO' })).toBeNull();
  });

  it('replaces a mask number only by the same number', () => {
    const from: StudioEditCommand = { command: 'set_range_mask', of: 'm', from: 0.2 };
    const to: StudioEditCommand = { command: 'set_range_mask', of: 'm', to: 0.8 };
    expect(withCommands([], [from, to, { ...to, to: 0.9 }])).toEqual([from, { ...to, to: 0.9 }]);
  });
});
