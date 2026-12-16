import { describe, expect, it } from 'vitest';
import { render, screen } from '@testing-library/react';
import WbppMasterList from '../WbppMasterList';
import { importButtonLabel, wbppMastersToAdd } from '../../../utils/importNotes';
import type { ImportOutcome, WbppMasterPlan } from '../../../api/types';

function plan(overrides: Partial<WbppMasterPlan>): WbppMasterPlan {
  return {
    path: '/runs/m31/master/masterLight_FILTER-L_mono_autocrop.xisf',
    file: 'masterLight_FILTER-L_mono_autocrop.xisf',
    filter: 'L',
    exposure_seconds: 60,
    output_dir: '/runs/m31',
    log: '/runs/m31/logs/20260101000000.log',
    frames: 12,
    project_id: null,
    target_id: null,
    project: 'M31',
    target: 'M31',
    matched_by: 'log',
    reason: null,
    added: false,
    unchanged: false,
    error: null,
    ...overrides,
  };
}

function outcome(masters: WbppMasterPlan[], dryRun: boolean, others = 0): ImportOutcome {
  return { dry_run: dryRun, wbpp_masters: masters, wbpp_other_versions: others } as ImportOutcome;
}

describe('WbppMasterList', () => {
  it('lists each master with its target and what the import will do', () => {
    render(
      <WbppMasterList
        outcome={outcome(
          [
            plan({}),
            plan({
              path: '/x/R.xisf',
              filter: 'R',
              project: null,
              target: null,
              matched_by: null,
              frames: null,
              reason: 'its lights belong to 2 targets, and WBPP integrated them together',
            }),
          ],
          true,
          2
        )}
      />
    );
    const items = screen.getAllByRole('listitem');
    expect(items[0]).toHaveTextContent(
      'L → M31 / M31, matched by its lights, listed in the WBPP log · 12 lights — Will be added as a WBPP stack.'
    );
    expect(items[1]).toHaveTextContent(
      'R — Not added: its lights belong to 2 targets, and WBPP integrated them together.'
    );
    expect(screen.getByText(/2 WBPP master lights found/)).toHaveTextContent(
      '2 other versions (drizzled or uncropped) left out'
    );
  });

  it('reports what the import did', () => {
    render(
      <WbppMasterList
        outcome={outcome(
          [
            plan({ added: true }),
            plan({ path: '/b', filter: 'R', unchanged: true }),
            plan({ path: '/c', filter: 'G', error: 'the file could not be read' }),
          ],
          false
        )}
      />
    );
    const items = screen.getAllByRole('listitem');
    expect(items[0]).toHaveTextContent('Added as a WBPP stack.');
    expect(items[1]).toHaveTextContent('Already a WBPP stack.');
    expect(items[2]).toHaveTextContent('Not added: the file could not be read');
  });

  it('counts masters with a target and labels the Import button', () => {
    expect(wbppMastersToAdd(outcome([plan({}), plan({ target: null })], true))).toBe(1);
    expect(importButtonLabel(0, 4)).toBe('Add 4 WBPP masters');
    expect(importButtonLabel(12, 1)).toBe('Import 12 frame(s) and 1 WBPP master');
    expect(importButtonLabel(12, 0)).toBe('Import 12 frame(s)');
  });
});
