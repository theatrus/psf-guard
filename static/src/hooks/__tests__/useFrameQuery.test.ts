import { describe, expect, it } from 'vitest';
import { filterScope } from '../useFrameQuery';

const filters: Parameters<typeof filterScope>[0] = {
  status: 'all', expression: '', scope: '', filterNames: [], dateRange: { start: null, end: null },
  searchTerm: '', flags: [], calibration: [], flatGroup: null,
};

describe('opening a filter in Advanced', () => {
  it('quotes literal values and keeps a multi-grade scope separate from Match', () => {
    expect(filterScope({
      ...filters,
      status: 'accepted,pending',
      searchTerm: "Barnard's _%",
      filterNames: ['R', "O'III"],
      expression: 'hfr < median(hfr)',
    }, 'main')).toBe(
      "status in ('accepted', 'pending') and filter in ('R', 'O''III') and includes(target, 'Barnard''s _%')",
    );
  });

  it('groups alternatives when a regular filter narrows an edited scope', () => {
    expect(filterScope({
      ...filters,
      flags: ['possible_obstruction', 'tracking_error'],
      scope: 'accepted or missing(hfr)',
    }, 'main')).toBe(
      "(has('possible_obstruction') or has('tracking_error')) and (accepted or missing(hfr))",
    );
  });

  it('keeps a flat group local to its database', () => {
    const selected = { ...filters, flatGroup: 'main:g1:flagged' };
    expect(filterScope(selected, 'other')).toBe('');
    expect(filterScope(selected, 'main')).toBe("flat_group == 'g1' and flat_flagged");
  });
});
