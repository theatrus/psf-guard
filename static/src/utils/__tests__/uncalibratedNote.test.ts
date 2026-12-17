import { describe, expect, it } from 'vitest';
import { describeExportProgress } from '../../hooks/useExportJob';
import type { ExportSummary } from '../../api/types';
import { flatWarningNote, uncalibratedNote, withoutFlatsNote } from '../uncalibratedNote';

const summary: ExportSummary = {
  planned: 4,
  stopped: false,
  copied: 4,
  linked: 0,
  reflinked: 0,
  symlinked: 0,
  referenced: 0,
  skipped_existing: 0,
  missing: 0,
  errors: 0,
  bytes: 0,
  uncalibrated: 0,
  uncalibrated_example: null,
  without_flats: 0,
  without_flats_example: null,
  flat_warnings: 0,
  flat_warning_example: null,
};

describe('uncalibratedNote', () => {
  it('says nothing when no light was left out', () => {
    expect(uncalibratedNote(summary)).toBeNull();
    expect(uncalibratedNote({ ...summary, uncalibrated: 0 })).toBeNull();
  });

  it('counts the lights left out and gives one reason', () => {
    expect(
      uncalibratedNote({ ...summary, uncalibrated: 1, uncalibrated_example: 'a.fits: No matching flat' })
    ).toBe("1 light that can't be calibrated left out (a.fits: No matching flat)");
    expect(uncalibratedNote({ ...summary, uncalibrated: 3 })).toBe(
      "3 lights that can't be calibrated left out"
    );
  });

  it('is part of a finished server export', () => {
    const message = describeExportProgress({
      running: false,
      stage: 'complete',
      destination: '/exports/m42',
      scope: 'project M42',
      total_files: 4,
      placed_files: 4,
      outcome: { ...summary, uncalibrated: 2, uncalibrated_example: 'b.fits: No matching flat' },
      started_at: 1,
      finished_at: 2,
      error: null,
    });
    expect(message).toBe(
      "Exported project M42: 4 file(s) placed, 2 lights that can't be calibrated left out " +
        '(b.fits: No matching flat) → /exports/m42'
    );
  });
});

describe('flatWarningNote', () => {
  it('says nothing when every light has flats from its own side', () => {
    expect(flatWarningNote(summary)).toBeNull();
  });

  it('counts the lights with flats from across a change and gives one reason', () => {
    expect(
      flatWarningNote({ ...summary, flat_warnings: 2, flat_warning_example: 'r.fits: shot during a change' })
    ).toBe('2 lights with flats from across a measured change (r.fits: shot during a change)');
  });
});

describe('withoutFlatsNote', () => {
  it('says nothing when every light has flats', () => {
    expect(withoutFlatsNote(summary)).toBeNull();
    expect(withoutFlatsNote({ ...summary, without_flats: 0 })).toBeNull();
  });

  it('counts the lights exported without flats and gives one reason', () => {
    expect(
      withoutFlatsNote({ ...summary, without_flats: 1, without_flats_example: 'r.fits: Flat files not found' })
    ).toBe('1 light exported without flats (r.fits: Flat files not found)');
    expect(withoutFlatsNote({ ...summary, without_flats: 120 })).toBe('120 lights exported without flats');
  });

  it('is part of a finished server export, beside the files missing on disk', () => {
    const message = describeExportProgress({
      running: false,
      stage: 'complete',
      destination: '/exports/snr',
      scope: 'project SNR G132',
      total_files: 4,
      placed_files: 4,
      outcome: {
        ...summary,
        missing: 1,
        without_flats: 120,
        without_flats_example: 'r_0001.fits: Flat files not found',
      },
      started_at: 1,
      finished_at: 2,
      error: null,
    });
    expect(message).toBe(
      'Exported project SNR G132: 4 file(s) placed, 1 missing on disk, 120 lights exported ' +
        'without flats (r_0001.fits: Flat files not found) → /exports/snr'
    );
  });
});
