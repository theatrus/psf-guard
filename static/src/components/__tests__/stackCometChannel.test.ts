import { describe, expect, it } from 'vitest';
import { inputChannelKey } from '../stackCometChannel';

describe('inputChannelKey', () => {
  it('maps a comet stack to the frames of its star stack', () => {
    expect(inputChannelKey(JSON.stringify([1, 'R', 'exposure-71|comet'])))
      .toBe(JSON.stringify([1, 'R', 'exposure-71']));
    expect(inputChannelKey(JSON.stringify([1, 'R', 'comet']))).toBe('1:R');
  });

  it('keeps any other key', () => {
    expect(inputChannelKey('1:R')).toBe('1:R');
    const split = JSON.stringify([1, 'R', 'exposure-71']);
    expect(inputChannelKey(split)).toBe(split);
  });
});
