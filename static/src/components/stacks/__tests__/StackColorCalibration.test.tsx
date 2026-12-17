import { openProcessingFlow } from './processingFlowTestUtils';
import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import type { ReactElement } from 'react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import StackColorProcessingControls from '../StackColorProcessingControls';
import StackStretchControls from '../StackStretchControls';
import { calibrationOutdated } from '../stackCalibrationStale';
import StackColorCalibrationLine from '../StackColorCalibrationLine';
import ColorCalibrationSwitch from '../ColorCalibrationSwitch';
import { defaultColorProcessing } from '../stackColorProcessing';
import { colorSetupForRoles } from '../processingSetups';
import { OPEN_SETTINGS_EVENT, type OpenSettingsDetail } from '../../../utils/settingsIntent';
import type { StackColorCalibrationOutcome } from '../../../api/types';

function renderWithQueries(element: ReactElement) {
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false, gcTime: 0 } },
  });
  return render(<QueryClientProvider client={queryClient}>{element}</QueryClientProvider>);
}

const rgb = ['red', 'green', 'blue'] as const;

describe('color calibration defaults', () => {
  it('calibrates RGB and LRGB by default and never a narrowband palette', () => {
    expect(defaultColorProcessing([...rgb]).color_calibration).toEqual({
      enabled: true, neutralize_background: true, white_reference: 'solar',
    });
    expect(defaultColorProcessing(['luminance', ...rgb]).color_calibration?.enabled).toBe(true);
    expect(defaultColorProcessing(['ha', 'oiii', 'sii'])).not.toHaveProperty('color_calibration');
  });

  it('keeps a setup’s choice on RGB cards and drops it on narrowband ones', () => {
    const off = {
      ...defaultColorProcessing([...rgb]),
      color_calibration: { enabled: false, neutralize_background: true, white_reference: 'solar' as const },
    };
    expect(colorSetupForRoles(off, [...rgb]).color_calibration?.enabled).toBe(false);
    expect(colorSetupForRoles(off, ['ha', 'oiii'])).not.toHaveProperty('color_calibration');
    expect(colorSetupForRoles(off, ['ha', 'oiii'], true).color_calibration?.enabled).toBe(false);
    const narrowband = defaultColorProcessing(['ha', 'oiii']);
    expect(colorSetupForRoles(narrowband, [...rgb]).color_calibration?.enabled).toBe(true);
  });
});

describe('Color calibration switch', () => {
  it('is on for RGB and turning it off applies with calibration off', async () => {
    const user = userEvent.setup();
    const onApply = vi.fn();
    renderWithQueries(<StackColorProcessingControls label="RGB" roles={[...rgb]}
      applied={defaultColorProcessing([...rgb])}
      backgrounds={{}} protections={{}} fallbacks={{}} deconvolutions={{}}
      disabled={false} onApply={onApply} />);
    await openProcessingFlow();
    const toggle = screen.getByRole('switch', { name: 'Color calibration' });
    expect(toggle).toBeChecked();
    expect(screen.getByText('Gaia star colors')).toBeInTheDocument();

    await user.click(toggle);
    expect(toggle).not.toBeChecked();
    await user.click(screen.getByRole('button', { name: 'Apply processing stack' }));
    expect(onApply).toHaveBeenCalledWith(expect.objectContaining({
      color_calibration: expect.objectContaining({
        enabled: false, neutralize_background: true, white_reference: 'solar',
      }),
    }));
  });

  it('predicts star colors through the chosen filters and sensor', async () => {
    const user = userEvent.setup();
    const onApply = vi.fn();
    renderWithQueries(<StackColorProcessingControls label="RGB" roles={[...rgb]}
      applied={defaultColorProcessing([...rgb])}
      backgrounds={{}} protections={{}} fallbacks={{}} deconvolutions={{}}
      disabled={false} onApply={onApply} />);
    await openProcessingFlow();
    const filters = screen.getByRole('combobox', { name: 'LRGB filters' });
    expect(filters).toHaveValue('none');
    expect(screen.queryByRole('combobox', { name: 'Sensor' })).not.toBeInTheDocument();

    await user.selectOptions(filters, 'chroma');
    const sensor = screen.getByRole('combobox', { name: 'Sensor' });
    expect(sensor).toHaveValue('auto');
    expect(screen.getByRole('option', { name: 'Baader LRGB CMOS' }))
      .toBeInTheDocument();
    await user.selectOptions(sensor, 'sony_imx455');
    await user.click(screen.getByRole('button', { name: 'Apply processing stack' }));
    expect(onApply).toHaveBeenCalledWith(expect.objectContaining({
      color_calibration: expect.objectContaining({
        enabled: true, filters: 'chroma', sensor: 'sony_imx455',
      }),
    }));
  });

  it('reads an older RGB preview without settings as calibrated', async () => {
    const applied = defaultColorProcessing([...rgb]);
    delete applied.color_calibration;
    renderWithQueries(<StackColorProcessingControls label="RGB" roles={[...rgb]}
      applied={applied}
      backgrounds={{}} protections={{}} fallbacks={{}} deconvolutions={{}}
      disabled={false} onApply={vi.fn()} />);
    await openProcessingFlow();
    expect(screen.getByRole('switch', { name: 'Color calibration' })).toBeChecked();
  });

  it('is absent for narrowband palettes', async () => {
    renderWithQueries(<StackColorProcessingControls label="SHO" roles={['ha', 'oiii', 'sii']}
      applied={defaultColorProcessing(['ha', 'oiii', 'sii'])}
      backgrounds={{}} protections={{}} fallbacks={{}} deconvolutions={{}}
      disabled={false} onApply={vi.fn()} />);
    await openProcessingFlow();
    expect(screen.queryByRole('switch', { name: 'Color calibration' })).not.toBeInTheDocument();
  });
});

describe('Color calibration switch of a mono camera’s channels', () => {
  it('says the colors stay the camera’s until LRGB filters are chosen', () => {
    const hint = /Without LRGB filters, the colors stay as the camera recorded them/;
    const { rerender } = render(
      <ColorCalibrationSwitch calibration={null} disabled={false} onChange={vi.fn()} />,
    );
    expect(screen.getByText(hint)).toBeInTheDocument();
    rerender(<ColorCalibrationSwitch
      calibration={{ enabled: true, neutralize_background: true, white_reference: 'solar', filters: 'chroma' }}
      disabled={false}
      onChange={vi.fn()}
    />);
    expect(screen.queryByText(hint)).not.toBeInTheDocument();
  });
});

describe('Color calibration switch of a one-shot-color stack', () => {
  it('offers the color sensors and no filters', async () => {
    const onChange = vi.fn();
    render(<ColorCalibrationSwitch oneShotColor calibration={null} disabled={false} onChange={onChange} />);
    expect(screen.queryByLabelText('LRGB filters')).not.toBeInTheDocument();
    expect(screen.queryByText(/Without LRGB filters/)).not.toBeInTheDocument();
    const sensor = screen.getByLabelText('Sensor');
    expect(sensor).toHaveValue('auto');
    expect(screen.getByRole('option', { name: 'IMX571 color' })).toBeInTheDocument();
    expect(screen.queryByRole('option', { name: 'IMX571 mono' })).not.toBeInTheDocument();
    await userEvent.selectOptions(sensor, 'sony_imx294_color');
    expect(onChange).toHaveBeenLastCalledWith(expect.objectContaining({ sensor: 'sony_imx294_color' }));
  });

  it('shows a mono sensor saved on a color stack as from the camera', () => {
    render(<ColorCalibrationSwitch
      oneShotColor
      calibration={{ enabled: true, neutralize_background: true, white_reference: 'solar', sensor: 'sony_imx571' }}
      disabled={false}
      onChange={vi.fn()}
    />);
    expect(screen.getByLabelText('Sensor')).toHaveValue('auto');
  });
});

describe('StackColorCalibrationLine', () => {
  const fit = { intercept: 0, slope: 0, scatter: 0.02, stars: 143 };
  const calibrated: StackColorCalibrationOutcome = {
    status: 'calibrated',
    gains: [1.1234, 1, 0.871],
    offsets: [0, 0, 0],
    background: [0.1, 0.1, 0.1],
    white_bp_rp: 0.82,
    red_fit: fit,
    blue_fit: { ...fit, stars: 150 },
    aperture_radius: 6,
    stars_offered: 400,
    stars_measured: 180,
    stars_used: 143,
  };

  afterEach(() => vi.restoreAllMocks());

  it('gives the stars and the red and blue gains', () => {
    render(<StackColorCalibrationLine outcome={calibrated} />);
    expect(screen.getByText('Calibrated on 143 stars · R ×1.12, B ×0.87')).toBeInTheDocument();
  });

  it('says when the curves predicted the colors and the stacks were measured before star removal', () => {
    render(<StackColorCalibrationLine outcome={{
      ...calibrated, model: 'spectral', measured_before_star_removal: true,
    }} />);
    expect(screen.getByText(
      'Calibrated on 143 stars · R ×1.12, B ×0.87 · through the filter and sensor curves · measured before star removal',
    )).toBeInTheDocument();
  });

  it('says when the stars were measured against a Gaia DR4 catalog', () => {
    render(<StackColorCalibrationLine outcome={{
      ...calibrated, model: 'spectral', stars_with_spectra: 120, gaia_release: 'dr4',
    }} />);
    expect(screen.getByText(
      'Calibrated on 143 Gaia DR4 stars · R ×1.12, B ×0.87 · through the filter and sensor curves · 120 stars from their Gaia spectra',
    )).toBeInTheDocument();
  });

  it('says how many stars their Gaia spectra predicted', () => {
    render(<StackColorCalibrationLine outcome={{
      ...calibrated, model: 'spectral', stars_with_spectra: 120,
    }} />);
    expect(screen.getByText(
      'Calibrated on 143 stars · R ×1.12, B ×0.87 · through the filter and sensor curves · 120 stars from their Gaia spectra',
    )).toBeInTheDocument();
  });

  it('says when the chosen filters\u2019 curves could not be used', () => {
    render(<StackColorCalibrationLine outcome={{
      ...calibrated, without_curves: 'the camera\u2019s sensor is not known; choose it under Sensor',
    }} />);
    expect(screen.getByText(
      /colors kept as the camera recorded them: the camera’s sensor is not known/,
    )).toBeInTheDocument();
  });

  it('says when channels stretched one by one undid the balance', () => {
    render(<StackColorCalibrationLine outcome={{ ...calibrated, stretched_separately: true }} />);
    expect(screen.getByText(
      'Calibrated on 143 stars · R ×1.12, B ×0.87 · channels stretched separately'
    )).toHaveAttribute('data-calibration', 'separate');
  });

  it('says why it skipped in a few words', () => {
    const { rerender } = render(<StackColorCalibrationLine outcome={{
      status: 'skipped', reason: 'no_plate_solve', detail: 'The reference frame has no plate solve',
    }} />);
    expect(screen.getByText('Not color calibrated: reference frame not plate solved')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Install' })).not.toBeInTheDocument();

    rerender(<StackColorCalibrationLine outcome={{
      status: 'skipped', reason: 'no_mosaic_solve', detail: 'The mosaic canvas could not be plate solved: no match',
    }} />);
    expect(screen.getByText('Not color calibrated: mosaic not plate solved')).toBeInTheDocument();
    expect(screen.queryByText('Not color calibrated: reference frame not plate solved')).not.toBeInTheDocument();

    rerender(<StackColorCalibrationLine outcome={{
      status: 'skipped', reason: 'too_few_stars', detail: 'only 12 stars survived the red colour fit',
    }} />);
    expect(screen.getByText('Not color calibrated: too few Gaia stars')).toBeInTheDocument();

    rerender(<StackColorCalibrationLine outcome={{
      status: 'skipped', reason: 'failed', detail: 'The reference stack records no sky layout; rebuild it',
    }} />);
    expect(screen.getByText(
      'Not color calibrated: The reference stack records no sky layout; rebuild it'
    )).toBeInTheDocument();
  });

  it('offers to install Gaia colors when they are missing', async () => {
    const user = userEvent.setup();
    const opened: OpenSettingsDetail[] = [];
    const listener = (event: Event) => opened.push((event as CustomEvent<OpenSettingsDetail>).detail);
    window.addEventListener(OPEN_SETTINGS_EVENT, listener);
    render(<StackColorCalibrationLine outcome={{
      status: 'skipped', reason: 'no_gaia_catalog', detail: 'Gaia colors are not installed',
    }} />);
    expect(screen.getByText('Not color calibrated: Gaia colors not installed')).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Install' }));
    window.removeEventListener(OPEN_SETTINGS_EVENT, listener);
    expect(opened).toEqual([{ intent: 'catalogs', field: 'gaia_photometry' }]);
  });

  it('gives a viewer the reason without an Install button', () => {
    render(<StackColorCalibrationLine canInstall={false} outcome={{
      status: 'skipped', reason: 'no_gaia_catalog', detail: 'Gaia colors are not installed',
    }} />);
    expect(screen.getByText('Not color calibrated: Gaia colors not installed')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Install' })).not.toBeInTheDocument();
  });
});

describe('Color calibration of a one-shot-color stack', () => {
  const props = {
    apply: vi.fn(),
    onApplied: vi.fn(),
    onRevert: vi.fn().mockResolvedValue(undefined),
  };

  it('is on by default in a color stack\'s view processing, and turning it off applies with it off', async () => {
    const user = userEvent.setup();
    const apply = vi.fn().mockRejectedValue(new Error('not now'));
    renderWithQueries(<StackStretchControls label="Caldwell 23 L" channels={3} {...props} apply={apply} />);
    await user.click(screen.getByText('View processing'));
    const toggle = screen.getByRole('switch', { name: 'Color calibration' });
    expect(toggle).toBeChecked();
    await user.click(toggle);
    await user.click(screen.getByRole('button', { name: 'Apply processing' }));
    expect(apply).toHaveBeenCalledWith(
      expect.objectContaining({
        color_calibration: expect.objectContaining({
          enabled: false, neutralize_background: true, white_reference: 'solar',
        }),
      }),
      expect.any(Function),
      expect.anything()
    );
  });

  it('offers no filter curves for a color camera\u2019s stack', async () => {
    const user = userEvent.setup();
    renderWithQueries(<StackStretchControls label="Caldwell 23 L" channels={3} {...props} />);
    await user.click(screen.getByText('View processing'));
    expect(screen.getByRole('switch', { name: 'Color calibration' })).toBeChecked();
    expect(screen.queryByRole('combobox', { name: 'LRGB filters' })).not.toBeInTheDocument();
  });

  it('is absent for a mono stack', async () => {
    const user = userEvent.setup();
    renderWithQueries(<StackStretchControls label="Ha" channels={1} {...props} />);
    await user.click(screen.getByText('View processing'));
    expect(screen.queryByRole('switch', { name: 'Color calibration' })).not.toBeInTheDocument();
  });
});

describe('an out-of-date color stack calibration', () => {
  const stale = 'Out of date — Gaia colors were installed; click Build current set to render the preview again';
  const reapply = 'Out of date — Gaia colors were installed; apply the processing again';

  it('comes from applied processing when there is some, else from the build preview', () => {
    const group = { output_channels: 3, color_calibration_outdated: stale };
    expect(calibrationOutdated(group, undefined)).toBe(stale);
    expect(calibrationOutdated(group, { color_calibration_outdated: reapply })).toBe(reapply);
    // Fresh processing hides a stale build preview: the card shows the
    // processing.
    expect(calibrationOutdated(group, { color_calibration_outdated: undefined })).toBeNull();
  });

  it('never applies to a mono stack', () => {
    expect(calibrationOutdated({ output_channels: 1, color_calibration_outdated: stale }, undefined))
      .toBeNull();
  });
});
