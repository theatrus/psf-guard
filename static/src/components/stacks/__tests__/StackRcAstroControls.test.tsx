import { describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import type { ReactNode } from 'react';
import { http, HttpResponse } from 'msw';
import { server } from '../../../test/msw-server';
import StackRcAstroControls from '../StackRcAstroControls';
import { OPEN_SETTINGS_EVENT } from '../../../utils/settingsIntent';
import type { RcAstroProcessing } from '../../../api/types';

function ok(data: unknown) {
  return HttpResponse.json({ success: true, data, error: null });
}

function wrapper() {
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false, gcTime: 0 } },
  });
  return function Wrapper({ children }: { children: ReactNode }) {
    return <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>;
  };
}

const capabilities = {
  available: true,
  executable: '/usr/local/bin/rc-astro',
  tools: [
    {
      schema_version: 6,
      cli_version: '2.6.6',
      key: 'bxt',
      name: 'RC-Astro BlurXTerminator',
      ml_version: 4,
      licensed: true,
      license_message: 'Permanently licensed',
      parameters: [
        {
          name: 'ss',
          flag: '--ss',
          label: 'Sharpen Stars',
          description: 'Amount of stellar sharpening',
          kind: { type: 'float', default: 0.5, min: 0, max: 0.7 },
        },
      ],
    },
    {
      schema_version: 6,
      cli_version: '2.6.6',
      key: 'sxt',
      name: 'RC-Astro StarXTerminator',
      ml_version: 11,
      licensed: true,
      license_message: 'Permanently licensed',
      parameters: [
        {
          name: 'stars',
          flag: '--stars',
          label: 'Generate Star Image',
          description: 'Also write a stars-only image',
          kind: { type: 'bool', default: false },
        },
        {
          name: 'unscreen',
          flag: '--unscreen',
          label: 'Unscreen Stars',
          description: 'Unscreen stars',
          kind: { type: 'bool', default: false },
        },
        {
          name: 'csep',
          flag: null,
          label: 'Color Separation',
          description: 'GUI only',
          kind: { type: 'bool', default: false },
        },
      ],
    },
  ],
};


const nxt = {
  schema_version: 6,
  cli_version: '2.6.6',
  key: 'nxt',
  name: 'RC-Astro NoiseXTerminator',
  ml_version: 3,
  licensed: true,
  license_message: 'Permanently licensed',
  parameters: [
    {
      name: 'dn', flag: '--dn', label: 'Denoise', description: 'Amount of denoising',
      kind: { type: 'float', default: 0.9, min: 0, max: 1 },
    },
  ],
};

const noiseVersion = 'noise-v1-d33 cpu f32, seiza-model 0.1.0, band scale 5';

const noiseSchema = {
  schema_version: 1,
  cli_version: `${noiseVersion}, card abc`,
  key: 'noise-model',
  name: 'Seiza noise model',
  ml_version: null,
  licensed: true,
  license_message: null,
  parameters: [
    { name: 'grain', flag: '--grain', label: 'Grain', description: 'Grain removed', kind: { type: 'float', default: 0.7, min: 0, max: 1 } },
    { name: 'mottle', flag: '--mottle', label: 'Mottle', description: 'Mottle removed', kind: { type: 'float', default: 0.9, min: 0, max: 1 } },
  ],
};

const [bxt, sxt] = capabilities.tools;

function provider(category: string, schema: { key: string; name: string; cli_version: string }, extra: object = {}) {
  return {
    category, provider: schema.key, name: schema.name, state: 'ready',
    version: schema.cli_version, schema, this_server: true, workers: [], ...extra,
  };
}

const noiseModelMissing = {
  category: 'denoise', provider: 'noise-model', name: 'Seiza noise model', state: 'not_installed',
  reason: 'The Seiza noise model is not downloaded.', remedy: 'download_noise_model',
  this_server: false, workers: [],
};

/** A server with the provider list: all three RC-Astro tools and the noise model. */
const listed = {
  available: true,
  tools: [bxt, nxt, sxt, noiseSchema],
  this_server: true, workers: [], tool_workers: {},
  providers: [
    provider('sharpen', bxt),
    provider('denoise', nxt),
    provider('denoise', noiseSchema, { version: noiseVersion }),
    provider('star_removal', sxt),
  ],
};

const options = (select: HTMLElement) =>
  within(select).getAllByRole('option').map((option) => option.textContent);

describe('StackRcAstroControls', () => {
  it('renders nothing when the server lists no provider', async () => {
    server.use(http.get('/api/tools/rc-astro', () => ok({ available: false, tools: [] })));
    const { container } = render(
      <StackRcAstroControls label="Sh2 157 R" config={null} disabled={false} onChange={() => {}} />,
      { wrapper: wrapper() }
    );
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(container).toBeEmptyDOMElement();
  });

  it('shows a checkbox where one provider is ready and a picker where two are, in run order', async () => {
    server.use(http.get('/api/tools/rc-astro', () => ok(listed)));
    render(
      <StackRcAstroControls label="Sh2 157 R" config={null} disabled={false} onChange={() => {}} />,
      { wrapper: wrapper() }
    );
    const card = await screen.findByRole('region', { name: 'Sh2 157 R processing tools' });
    expect(within(card).getByText('Processing tools')).toBeInTheDocument();
    // Each category is a group a test or a screen reader can find.
    expect(within(card).getAllByRole('group').map((group) => group.getAttribute('aria-label')))
      .toEqual(['Sharpening', 'Noise reduction', 'Star removal']);
    const sharpening = within(card).getByRole('group', { name: 'Sharpening' });
    expect(within(sharpening).getByRole('checkbox', { name: 'RC-Astro BlurXTerminator' })).not.toBeChecked();
    expect(within(sharpening).queryByRole('combobox')).toBeNull();
    // Noise reduction has two providers.
    const denoise = within(card).getByRole('group', { name: 'Noise reduction' });
    expect(options(within(denoise).getByRole('combobox', { name: 'Noise reduction' })))
      .toEqual(['Off', 'NoiseXTerminator', 'Seiza noise model']);
    expect(within(denoise).queryByRole('checkbox')).toBeNull();
    const starRemoval = within(card).getByRole('group', { name: 'Star removal' });
    expect(within(starRemoval).getByRole('checkbox', { name: 'RC-Astro StarXTerminator' })).not.toBeChecked();
    expect(within(card).getAllByRole('combobox')).toHaveLength(1);
  });

  it('offers GraXpert as the background extraction, first in the chain, with its settings', async () => {
    const graxpertSchema = {
      schema_version: 6,
      cli_version: '3.1.0 bge-ai 1.0.1',
      key: 'graxpert',
      name: 'GraXpert',
      ml_version: null,
      licensed: true,
      license_message: null,
      parameters: [
        { name: 'smoothing', flag: '-smoothing', label: 'Smoothing', description: 'How smooth the background model is',
          kind: { type: 'float', default: 0, min: 0, max: 1 } },
        { name: 'division', flag: '-correction', label: 'Correct by division', description: 'Divide by the model',
          kind: { type: 'bool', default: false } },
      ],
    };
    server.use(http.get('/api/tools/rc-astro', () => ok({
      ...listed,
      tools: [...listed.tools, graxpertSchema],
      // After the others, as a server may list them in any order.
      providers: [...listed.providers, provider('background', graxpertSchema)],
    })));
    const onChange = vi.fn();
    const props = { label: 'R', disabled: false, onChange };
    const { rerender } = render(<StackRcAstroControls {...props} config={null} />,
      { wrapper: wrapper() });
    const card = await screen.findByRole('region', { name: 'R processing tools' });
    expect(within(card).getAllByRole('group').map((group) => group.getAttribute('aria-label')))
      .toEqual(['Background extraction', 'Sharpening', 'Noise reduction', 'Star removal']);
    const background = within(card).getByRole('group', { name: 'Background extraction' });
    fireEvent.click(within(background).getByRole('checkbox', { name: 'GraXpert' }));
    expect(onChange).toHaveBeenLastCalledWith({ steps: [{ tool: 'graxpert', parameters: {} }] });

    // With sharpening chosen first, the stored chain still starts with
    // the background extraction.
    rerender(<StackRcAstroControls {...props} config={{ steps: [{ tool: 'bxt', parameters: {} }] }} />);
    fireEvent.click(within(background).getByRole('checkbox', { name: 'GraXpert' }));
    expect(onChange).toHaveBeenLastCalledWith({
      steps: [{ tool: 'graxpert', parameters: {} }, { tool: 'bxt', parameters: {} }],
    });

    rerender(<StackRcAstroControls {...props} config={{ steps: [{ tool: 'graxpert', parameters: {} }] }} />);
    const smoothing = within(background).getByRole('spinbutton', { name: 'Smoothing' });
    expect(smoothing).toHaveValue(0);
    fireEvent.change(smoothing, { target: { value: '0.4' } });
    expect(onChange).toHaveBeenLastCalledWith({
      steps: [{ tool: 'graxpert', parameters: { smoothing: 0.4 } }],
    });
    expect(within(background).getByRole('checkbox', { name: 'Correct by division' })).not.toBeChecked();
  });

  it('adds and removes a step with the checkbox of a single provider', async () => {
    server.use(http.get('/api/tools/rc-astro', () => ok(listed)));
    const onChange = vi.fn();
    const props = { label: 'R', disabled: false, onChange };
    const { rerender } = render(<StackRcAstroControls {...props} config={null} />,
      { wrapper: wrapper() });
    const sharpen = await screen.findByRole('checkbox', { name: 'RC-Astro BlurXTerminator' });
    expect(screen.queryByRole('spinbutton', { name: 'Sharpen Stars' })).toBeNull();
    fireEvent.click(sharpen);
    expect(onChange).toHaveBeenLastCalledWith({ steps: [{ tool: 'bxt', parameters: {} }] });

    rerender(<StackRcAstroControls {...props} config={{ steps: [{ tool: 'bxt', parameters: {} }] }} />);
    expect(sharpen).toBeChecked();
    // The provider's controls show under its checkbox.
    expect(within(screen.getByRole('group', { name: 'Sharpening' }))
      .getByRole('spinbutton', { name: 'Sharpen Stars' })).toHaveValue(0.5);
    fireEvent.click(sharpen);
    expect(onChange).toHaveBeenLastCalledWith(null);
  });

  it('shows a checkbox for the Seiza noise model where no other noise reduction is listed', async () => {
    server.use(http.get('/api/tools/rc-astro', () => ok({
      ...listed, tools: [noiseSchema],
      providers: [provider('denoise', noiseSchema, { version: noiseVersion })],
    })));
    const onChange = vi.fn();
    render(<StackRcAstroControls label="M31 L" config={null} disabled={false} onChange={onChange} />,
      { wrapper: wrapper() });
    fireEvent.click(await screen.findByRole('checkbox', { name: 'Seiza noise model' }));
    expect(screen.queryByRole('combobox')).toBeNull();
    expect(onChange).toHaveBeenLastCalledWith({ steps: [{ tool: 'noise-model', parameters: {} }] });
  });

  it('replaces one noise reduction provider with the other, never both', async () => {
    server.use(http.get('/api/tools/rc-astro', () => ok(listed)));
    const onChange = vi.fn();
    const sharpen = { tool: 'bxt', parameters: {} };
    const starless = { tool: 'sxt', parameters: { stars: true } };
    const props = { label: 'R', disabled: false, onChange };
    const { rerender } = render(
      <StackRcAstroControls {...props} config={{ steps: [sharpen, starless] }} />,
      { wrapper: wrapper() }
    );
    const denoise = await screen.findByRole('combobox', { name: 'Noise reduction' });
    fireEvent.change(denoise, { target: { value: 'nxt' } });
    // The step lands between sharpening and star removal.
    expect(onChange).toHaveBeenLastCalledWith({
      steps: [sharpen, { tool: 'nxt', parameters: {} }, starless],
    });

    rerender(<StackRcAstroControls {...props}
      config={{ steps: [sharpen, { tool: 'nxt', parameters: { dn: 0.5 } }, starless] }} />);
    expect(screen.getByRole('spinbutton', { name: 'Denoise' })).toHaveValue(0.5);
    fireEvent.change(denoise, { target: { value: 'noise-model' } });
    expect(onChange).toHaveBeenLastCalledWith({
      steps: [sharpen, { tool: 'noise-model', parameters: {} }, starless],
    });

    rerender(<StackRcAstroControls {...props}
      config={{ steps: [sharpen, { tool: 'noise-model', parameters: { grain: 0.5 } }, starless] }} />);
    // The picked provider's controls replace the other's.
    expect(screen.queryByRole('spinbutton', { name: 'Denoise' })).toBeNull();
    expect(screen.getByRole('spinbutton', { name: 'Grain' })).toHaveValue(0.5);
    const mottle = screen.getByRole('spinbutton', { name: 'Mottle' });
    expect(mottle).toHaveValue(0.9);
    fireEvent.change(mottle, { target: { value: '0.6' } });
    expect(onChange).toHaveBeenLastCalledWith({
      steps: [sharpen, { tool: 'noise-model', parameters: { grain: 0.5, mottle: 0.6 } }, starless],
    });
  });

  it('removes a step when its category is set to Off', async () => {
    server.use(http.get('/api/tools/rc-astro', () => ok(listed)));
    const onChange = vi.fn();
    const sharpen = { tool: 'bxt', parameters: {} };
    const { rerender } = render(
      <StackRcAstroControls label="R" disabled={false} onChange={onChange}
        config={{ steps: [sharpen, { tool: 'noise-model', parameters: {} }] }} />,
      { wrapper: wrapper() }
    );
    fireEvent.change(await screen.findByRole('combobox', { name: 'Noise reduction' }),
      { target: { value: '' } });
    expect(onChange).toHaveBeenLastCalledWith({ steps: [sharpen] });
    rerender(<StackRcAstroControls label="R" disabled={false} onChange={onChange}
      config={{ steps: [sharpen] }} />);
    fireEvent.click(screen.getByRole('checkbox', { name: 'RC-Astro BlurXTerminator' }));
    expect(onChange).toHaveBeenLastCalledWith(null);
  });

  it('shows a provider that is not installed under the checkbox, with its reason and the way to Settings', async () => {
    server.use(http.get('/api/tools/rc-astro', () => ok({
      ...listed,
      tools: [bxt, nxt, sxt],
      providers: [listed.providers[0], listed.providers[1], noiseModelMissing, listed.providers[3]],
    })));
    const opened = vi.fn();
    window.addEventListener(OPEN_SETTINGS_EVENT, opened);
    const { rerender } = render(
      <StackRcAstroControls label="M31 L" config={null} disabled={false} onChange={() => {}} />,
      { wrapper: wrapper() }
    );
    // NoiseXTerminator is the one provider to pick, so it has a checkbox.
    const denoise = await screen.findByRole('group', { name: 'Noise reduction' });
    expect(within(denoise).getByRole('checkbox', { name: 'RC-Astro NoiseXTerminator' })).not.toBeChecked();
    expect(within(denoise).queryByRole('combobox')).toBeNull();
    expect(within(denoise).getByText(/Seiza noise model: The Seiza noise model is not downloaded\./)).toBeInTheDocument();
    // The note stays while NoiseXTerminator is on.
    rerender(<StackRcAstroControls label="M31 L" disabled={false} onChange={() => {}}
      config={{ steps: [{ tool: 'nxt', parameters: {} }] }} />);
    expect(within(denoise).getByRole('checkbox', { name: 'RC-Astro NoiseXTerminator' })).toBeChecked();
    expect(within(denoise).getByText(/Seiza noise model: The Seiza noise model is not downloaded\./)).toBeInTheDocument();
    fireEvent.click(within(denoise).getByRole('button', { name: 'Download in Settings' }));
    window.removeEventListener(OPEN_SETTINGS_EVENT, opened);
    expect((opened.mock.calls[0][0] as CustomEvent).detail)
      .toEqual({ intent: 'processing-tools' });
  });

  it('keeps a saved step of a provider that is not installed, with its reason', async () => {
    server.use(http.get('/api/tools/rc-astro', () => ok({
      ...listed, tools: [bxt, nxt, sxt],
      providers: [listed.providers[1], noiseModelMissing],
    })));
    const onChange = vi.fn();
    render(
      <StackRcAstroControls label="M31 L" disabled={false} onChange={onChange}
        config={{ steps: [{ tool: 'noise-model', parameters: { grain: 0.4 } }] }} />,
      { wrapper: wrapper() }
    );
    const denoise = await screen.findByRole('combobox', { name: 'Noise reduction' });
    expect(denoise).toHaveValue('noise-model');
    expect(await screen.findByText(/^The Seiza noise model is not downloaded\./)).toBeInTheDocument();
    expect(screen.getByText('grain: 0.4')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Download in Settings' })).toBeInTheDocument();
    fireEvent.change(denoise, { target: { value: '' } });
    expect(onChange).toHaveBeenCalledWith(null);
  });

  it('keeps a checkbox for a saved step whose provider is the only one and is not installed', async () => {
    server.use(http.get('/api/tools/rc-astro', () => ok({
      ...listed, tools: [], providers: [noiseModelMissing],
    })));
    const onChange = vi.fn();
    render(
      <StackRcAstroControls label="M31 L" disabled={false} onChange={onChange}
        config={{ steps: [{ tool: 'noise-model', parameters: { grain: 0.4 } }] }} />,
      { wrapper: wrapper() }
    );
    const saved = await screen.findByRole('checkbox', { name: 'Seiza noise model' });
    expect(saved).toBeChecked();
    expect(saved).toBeEnabled();
    expect(screen.getByText(/^The Seiza noise model is not downloaded\./)).toBeInTheDocument();
    expect(screen.getByText('grain: 0.4')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Download in Settings' })).toBeInTheDocument();
    fireEvent.click(saved);
    expect(onChange).toHaveBeenCalledWith(null);
  });

  it('offers the Seiza sharpen model beside BlurXTerminator, one of the two at a time', async () => {
    const sharpenVersion = 'sharpen-v1-s102 cpu f32, seiza-model 0.1.0';
    const sharpenSchema = {
      schema_version: 1,
      cli_version: `${sharpenVersion}, card abc`,
      key: 'sharpen-model',
      name: 'Seiza sharpen model',
      ml_version: null,
      licensed: true,
      license_message: null,
      parameters: [
        { name: 'stars', flag: '--stars', label: 'Stars', description: 'The share of its width each star is brought to', kind: { type: 'float', default: 0.46, min: 0.25, max: 1 } },
        { name: 'rest', flag: '--rest', label: 'Detail', description: 'The share everything else is brought to', kind: { type: 'float', default: 0.35, min: 0.25, max: 1 } },
      ],
    };
    server.use(http.get('/api/tools/rc-astro', () => ok({
      ...listed,
      tools: [...listed.tools, sharpenSchema],
      providers: [
        listed.providers[0],
        provider('sharpen', sharpenSchema, { version: sharpenVersion }),
        ...listed.providers.slice(1),
      ],
    })));
    const onChange = vi.fn();
    const denoise = { tool: 'noise-model', parameters: {} };
    const props = { label: 'R', disabled: false, onChange };
    const { rerender } = render(
      <StackRcAstroControls {...props} config={{ steps: [denoise] }} />,
      { wrapper: wrapper() }
    );
    // Two sharpening providers make a picker, in the server's order.
    const sharpening = await screen.findByRole('combobox', { name: 'Sharpening' });
    expect(options(sharpening)).toEqual(['Off', 'BlurXTerminator', 'Seiza sharpen model']);
    fireEvent.change(sharpening, { target: { value: 'sharpen-model' } });
    // Sharpening runs before noise reduction.
    expect(onChange).toHaveBeenLastCalledWith({
      steps: [{ tool: 'sharpen-model', parameters: {} }, denoise],
    });

    rerender(<StackRcAstroControls {...props}
      config={{ steps: [{ tool: 'sharpen-model', parameters: {} }, denoise] }} />);
    // The model's own settings show, with its card's defaults.
    const group = screen.getByRole('group', { name: 'Sharpening' });
    expect(within(group).getByRole('spinbutton', { name: 'Stars' })).toHaveValue(0.46);
    const detail = within(group).getByRole('spinbutton', { name: 'Detail' });
    expect(detail).toHaveValue(0.35);
    expect(within(group).queryByRole('spinbutton', { name: 'Sharpen Stars' })).toBeNull();
    fireEvent.change(detail, { target: { value: '0.5' } });
    expect(onChange).toHaveBeenLastCalledWith({
      steps: [{ tool: 'sharpen-model', parameters: { rest: 0.5 } }, denoise],
    });
    // BlurXTerminator takes the model's place, never a second step.
    fireEvent.change(sharpening, { target: { value: 'bxt' } });
    expect(onChange).toHaveBeenLastCalledWith({ steps: [{ tool: 'bxt', parameters: {} }, denoise] });
  });

  it('leads to Settings when the Seiza sharpen model is not downloaded', async () => {
    server.use(http.get('/api/tools/rc-astro', () => ok({
      ...listed, tools: [],
      providers: [{
        category: 'sharpen', provider: 'sharpen-model', name: 'Seiza sharpen model',
        state: 'not_installed', reason: 'The sharpen model is not installed.',
        remedy: 'download_sharpen_model', this_server: false, workers: [],
      }],
    })));
    const opened = vi.fn();
    window.addEventListener(OPEN_SETTINGS_EVENT, opened);
    render(<StackRcAstroControls label="M31 L" config={null} disabled={false} onChange={() => {}} />,
      { wrapper: wrapper() });
    const sharpening = await screen.findByRole('group', { name: 'Sharpening' });
    expect(within(sharpening).getByText(/Seiza sharpen model: The sharpen model is not installed\./))
      .toBeInTheDocument();
    expect(within(sharpening).queryByRole('checkbox')).toBeNull();
    fireEvent.click(within(sharpening).getByRole('button', { name: 'Download in Settings' }));
    window.removeEventListener(OPEN_SETTINGS_EVENT, opened);
    expect((opened.mock.calls[0][0] as CustomEvent).detail).toEqual({ intent: 'processing-tools' });
  });

  it('shows no checkbox for a provider that is not installed and not in use', async () => {
    server.use(http.get('/api/tools/rc-astro', () => ok({
      ...listed, tools: [], providers: [noiseModelMissing],
    })));
    render(<StackRcAstroControls label="M31 L" config={null} disabled={false} onChange={() => {}} />,
      { wrapper: wrapper() });
    const denoise = await screen.findByRole('group', { name: 'Noise reduction' });
    expect(within(denoise).getByText('Noise reduction')).toBeInTheDocument();
    expect(within(denoise).getByText(/Seiza noise model: The Seiza noise model is not downloaded\./)).toBeInTheDocument();
    expect(within(denoise).getByRole('button', { name: 'Download in Settings' })).toBeInTheDocument();
    expect(within(denoise).queryByRole('checkbox')).toBeNull();
    expect(within(denoise).queryByRole('combobox')).toBeNull();
  });

  it('disables the checkbox of an RC-Astro tool that is not licensed, with the reason', async () => {
    server.use(http.get('/api/tools/rc-astro', () => ok({
      ...listed,
      providers: [provider('sharpen', bxt, {
        state: 'not_licensed', remedy: 'install_rc_astro',
        reason: 'RC-Astro BlurXTerminator is not licensed on this server (Trial expired)',
      })],
    })));
    render(
      <StackRcAstroControls label="R" config={null} disabled={false} onChange={() => {}} />,
      { wrapper: wrapper() }
    );
    const sharpen = await screen.findByRole('checkbox', { name: 'RC-Astro BlurXTerminator' });
    expect(sharpen).not.toBeChecked();
    expect(sharpen).toBeDisabled();
    expect(screen.getByText(/^RC-Astro BlurXTerminator is not licensed on this server \(Trial expired\)/)).toBeInTheDocument();
    expect(screen.queryByRole('button')).toBeNull();
  });

  it('builds the checkboxes from the tools of a server that sends no provider list', async () => {
    server.use(http.get('/api/tools/rc-astro', () => ok(capabilities)));
    const onChange = vi.fn();
    render(
      <StackRcAstroControls label="Sh2 157 R" config={null} disabled={false} onChange={onChange} />,
      { wrapper: wrapper() }
    );

    const starRemoval = await screen.findByRole('checkbox', { name: 'RC-Astro StarXTerminator' });
    expect(screen.getByRole('checkbox', { name: 'RC-Astro BlurXTerminator' })).not.toBeChecked();
    // No tool for noise reduction, so nothing shows for it.
    expect(screen.queryByRole('group', { name: 'Noise reduction' })).toBeNull();
    fireEvent.click(starRemoval);
    // Turning star removal on keeps the stars image so both halves can be
    // stretched independently.
    expect(onChange).toHaveBeenCalledWith({
      steps: [{ tool: 'sxt', parameters: { stars: true } }],
    } satisfies RcAstroProcessing);
  });

  it('shows flagged parameters only, seeded from schema defaults', async () => {
    server.use(http.get('/api/tools/rc-astro', () => ok(capabilities)));
    const config: RcAstroProcessing = {
      steps: [{ tool: 'sxt', parameters: { stars: true } }],
    };
    render(
      <StackRcAstroControls label="Sh2 157 R" config={config} disabled={false} onChange={() => {}} />,
      { wrapper: wrapper() }
    );

    expect(await screen.findByRole('checkbox', { name: 'Generate Star Image' })).toBeChecked();
    expect(screen.getByRole('checkbox', { name: 'Unscreen Stars' })).not.toBeChecked();
    // A parameter with no CLI flag cannot be set and is not offered.
    expect(screen.queryByText('Color Separation')).toBeNull();
  });

  it('threads a float edit through onChange', async () => {
    server.use(http.get('/api/tools/rc-astro', () => ok(capabilities)));
    const onChange = vi.fn();
    const config: RcAstroProcessing = { steps: [{ tool: 'bxt', parameters: {} }] };
    render(
      <StackRcAstroControls label="Sh2 157 R" config={config} disabled={false} onChange={onChange} />,
      { wrapper: wrapper() }
    );

    const field = await screen.findByRole('spinbutton', { name: 'Sharpen Stars' });
    expect(field).toHaveValue(0.5);
    fireEvent.change(field, { target: { value: '0.3' } });
    expect(onChange).toHaveBeenCalledWith({
      steps: [{ tool: 'bxt', parameters: { ss: 0.3 } }],
    } satisfies RcAstroProcessing);
  });

  it('does not reorder the processing chain when editing a parameter', async () => {
    server.use(http.get('/api/tools/rc-astro', () => ok(capabilities)));
    const onChange = vi.fn();
    const config: RcAstroProcessing = { steps: [
      { tool: 'sxt', parameters: { stars: true } },
      { tool: 'bxt', parameters: {} },
    ] };
    render(<StackRcAstroControls label="R" config={config} disabled={false} onChange={onChange} />,
      { wrapper: wrapper() });
    fireEvent.change(await screen.findByRole('spinbutton', { name: 'Sharpen Stars' }),
      { target: { value: '0.3' } });
    expect(onChange).toHaveBeenCalledWith({ steps: [
      config.steps[0], { tool: 'bxt', parameters: { ss: 0.3 } },
    ] });
  });

  it('stores the steps in run order regardless of the order they are picked', async () => {
    server.use(http.get('/api/tools/rc-astro', () => ok(capabilities)));
    const onChange = vi.fn();
    const props = { label: 'R', disabled: false, onChange };
    const { rerender } = render(<StackRcAstroControls {...props} config={null} />,
      { wrapper: wrapper() });
    fireEvent.click(await screen.findByRole('checkbox', { name: 'RC-Astro StarXTerminator' }));
    const starless = { tool: 'sxt', parameters: { stars: true } };
    expect(onChange).toHaveBeenLastCalledWith({ steps: [starless] });
    rerender(<StackRcAstroControls {...props} config={{ steps: [starless] }} />);
    fireEvent.click(screen.getByRole('checkbox', { name: 'RC-Astro BlurXTerminator' }));
    expect(onChange).toHaveBeenLastCalledWith({ steps: [
      { tool: 'bxt', parameters: {} }, starless,
    ] });
    expect(screen.getByRole('region', { name: 'R processing tools' }))
      .toHaveTextContent('1 step(s) · linear, before stretch');
  });

  it('keeps a saved step visible and removable when the server lists no provider for it', async () => {
    server.use(http.get('/api/tools/rc-astro', () => ok({ available: false, tools: [] })));
    const onChange = vi.fn();
    const custom = { tool: 'gradient-x', parameters: { amount: 2 } };
    render(<StackRcAstroControls label="R" disabled={false} onChange={onChange}
      config={{ steps: [{ tool: 'sxt', parameters: { stars: true } }, custom] }} />,
      { wrapper: wrapper() });
    // A step of a known category keeps its checkbox, in its category.
    const starRemoval = await within(screen.getByRole('group', { name: 'Star removal' }))
      .findByRole('checkbox', { name: 'sxt (unavailable)' });
    expect(starRemoval).toBeChecked();
    expect(await screen.findByText(/Your saved step is unchanged\./)).toHaveTextContent('stars: true');
    fireEvent.click(starRemoval);
    expect(onChange).toHaveBeenLastCalledWith({ steps: [custom] });
    // A step PSF Guard cannot place has a Remove button.
    expect(screen.getByText(/gradient-x \(unavailable\) amount: 2/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Remove gradient-x' }));
    expect(onChange).toHaveBeenLastCalledWith({ steps: [{ tool: 'sxt', parameters: { stars: true } }] });
  });

  it('offers to remove a second step saved in one category', async () => {
    server.use(http.get('/api/tools/rc-astro', () => ok(listed)));
    const onChange = vi.fn();
    const both = [{ tool: 'nxt', parameters: {} }, { tool: 'noise-model', parameters: {} }];
    render(<StackRcAstroControls label="R" disabled={false} onChange={onChange}
      config={{ steps: both }} />, { wrapper: wrapper() });
    expect(await screen.findByText(/This chain also runs Seiza noise model\./)).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Remove Seiza noise model' }));
    expect(onChange).toHaveBeenCalledWith({ steps: [both[0]] });
  });

  it('shows what ran an RC-Astro step', async () => {
    server.use(http.get('/api/tools/rc-astro', () => ok({ available: false, tools: [] })));
    render(<StackRcAstroControls label="R" config={{ steps: [{ tool: 'sxt', parameters: { stars: true } }] }}
      result={{ cli_version: '2.6.6', has_stars: true, steps: [{ tool: 'sxt',
        name: 'StarXTerminator', ml_version: 11, device: 'CUDA', warnings: ['Ran on the CPU'] }] }}
      disabled={false} onChange={() => {}} />, { wrapper: wrapper() });
    expect(await screen.findByText('Made with RC-Astro 2.6.6')).toBeInTheDocument();
    expect(screen.getByText(/StarXTerminator · model 11 · CUDA/)).toBeInTheDocument();
    expect(screen.getByText('Ran on the CPU')).toBeInTheDocument();
  });

  it('shows what ran a noise model step, with no RC-Astro version', async () => {
    server.use(http.get('/api/tools/rc-astro', () => ok({
      ...listed,
      providers: listed.providers.map((entry) =>
        entry.provider === 'noise-model' ? { ...entry, workers: ['studio'] } : entry),
    })));
    render(<StackRcAstroControls label="M31 L" disabled={false} onChange={() => {}}
      config={{ steps: [{ tool: 'noise-model', parameters: {} }] }}
      result={{ cli_version: '', has_stars: false, steps: [
        { tool: 'noise-model', name: 'Seiza noise model', ml_version: null, version: noiseVersion, device: 'cpu', warnings: [] },
      ] }} />, { wrapper: wrapper() });

    const card = await screen.findByRole('region', { name: 'M31 L processing tools' });
    await screen.findByRole('spinbutton', { name: 'Grain' });
    expect(card).toHaveTextContent(`Seiza noise model · ${noiseVersion} · cpu`);
    expect(card).not.toHaveTextContent(/RC-Astro\s*$/);
    // The result line gives no RC-Astro version; the checkboxes carry the tool names.
    const made = card.querySelector<HTMLElement>('.stack-rc-astro-diagnostics')!;
    expect(within(made).queryByText(/^(Made with )?RC-Astro/)).toBeNull();
    // Where each provider runs.
    expect(card).toHaveTextContent(
      'BlurXTerminator on this server · NoiseXTerminator on this server · Seiza noise model on studio · ' +
      'StarXTerminator on this server. This server runs a tool while no worker that takes it is connected.'
    );
  });

  it('allows removing a configured tool whose license is unavailable', async () => {
    server.use(http.get('/api/tools/rc-astro', () => ok({ ...capabilities,
      tools: capabilities.tools.map((tool) => ({ ...tool, licensed: false })),
    })));
    const onChange = vi.fn();
    render(<StackRcAstroControls label="R" config={{ steps: [{ tool: 'bxt', parameters: {} }] }}
      disabled={false} onChange={onChange} />, { wrapper: wrapper() });
    const sharpen = await screen.findByRole('checkbox', { name: 'RC-Astro BlurXTerminator' });
    expect(sharpen).toBeEnabled();
    expect(sharpen).toBeChecked();
    // Its fields are locked, and an unlicensed tool cannot be turned on.
    expect(await screen.findByRole('spinbutton', { name: 'Sharpen Stars' })).toBeDisabled();
    expect(screen.getByRole('checkbox', { name: 'RC-Astro StarXTerminator' })).toBeDisabled();
    fireEvent.click(sharpen);
    expect(onChange).toHaveBeenCalledWith(null);
  });

  it('checks and disables the checkbox of the configured provider where the step is required', async () => {
    server.use(http.get('/api/tools/rc-astro', () => ok(listed)));
    render(<StackRcAstroControls label="M31 separation" heading="Star separation" required
      categories={['star_removal']} excludedParameters={['stars']}
      config={{ steps: [{ tool: 'sxt', parameters: {} }] }} disabled={false} onChange={() => {}} />,
      { wrapper: wrapper() });
    const card = await screen.findByRole('region', { name: 'M31 separation processing tools' });
    expect(within(card).getByText('Star separation')).toBeInTheDocument();
    const step = await within(card).findByRole('checkbox', { name: 'RC-Astro StarXTerminator' });
    expect(step).toBeDisabled();
    expect(step).toBeChecked();
    expect(step.closest('label')).toHaveAttribute('title', 'The Stars choice controls whether star separation runs');
    // Only the offered provider's category shows, and its fields stay editable.
    expect(within(card).getAllByRole('group').map((group) => group.getAttribute('aria-label')))
      .toEqual(['Star removal']);
    expect(within(card).getByRole('checkbox', { name: 'Unscreen Stars' })).toBeEnabled();
    expect(within(card).queryByRole('checkbox', { name: 'Generate Star Image' })).toBeNull();
  });

  it('sets the pinned values for Correct only and locks those fields', async () => {
    const float = (name: string, label: string, max: number, fallback: number) => ({
      name, flag: `--${name}`, label, description: label,
      kind: { type: 'float' as const, default: fallback, min: name === 'ash' ? -0.5 : 0, max },
    });
    const flag = (name: string, label: string, fallback: boolean) => ({
      name, flag: `--${name}`, label, description: label,
      kind: { type: 'bool' as const, default: fallback },
    });
    server.use(http.get('/api/tools/rc-astro', () => ok({
      ...capabilities,
      tools: [{
        ...capabilities.tools[0],
        parameters: [
          float('ss', 'Sharpen Stars', 0.7, 0.5),
          float('ash', 'Adjust Star Halos', 0.5, 0),
          float('nsd', 'Nonstellar PSF Diameter', 8, 0),
          flag('ansp', 'Auto Nonstellar PSF', true),
          float('sn', 'Sharpen Nonstellar', 1, 0.5),
          flag('lp', 'Lunar/Planetary', false),
          float('overlap', 'Tile Overlap', 0.5, 0.2),
        ],
      }, capabilities.tools[1]],
    })));
    const onChange = vi.fn();
    const config: RcAstroProcessing = { steps: [{ tool: 'bxt', parameters: { overlap: 0.3 } }] };
    const { rerender } = render(
      <StackRcAstroControls label="Color channels" config={config} disabled={false}
        categories={['sharpen', 'denoise']} onChange={onChange} />,
      { wrapper: wrapper() }
    );

    // Star removal is not offered where the caller leaves it out.
    expect(await screen.findByRole('checkbox', { name: 'RC-Astro BlurXTerminator' })).toBeChecked();
    expect(screen.queryByRole('group', { name: 'Star removal' })).toBeNull();

    const correctOnly = await screen.findByRole('checkbox', { name: 'Correct only' });
    expect(correctOnly).not.toBeChecked();
    fireEvent.click(correctOnly);
    const pinned = { ss: 0, sn: 0, ash: 0, nsd: 0, ansp: true, lp: false };
    expect(onChange).toHaveBeenLastCalledWith({
      steps: [{ tool: 'bxt', parameters: { overlap: 0.3, ...pinned } }],
    } satisfies RcAstroProcessing);

    rerender(
      <StackRcAstroControls label="Color channels"
        config={{ steps: [{ tool: 'bxt', parameters: { overlap: 0.3, ...pinned } }] }}
        disabled={false} categories={['sharpen', 'denoise']} onChange={onChange} />
    );
    expect(screen.getByRole('checkbox', { name: 'Correct only' })).toBeChecked();
    expect(await screen.findByRole('spinbutton', { name: 'Sharpen Stars' })).toBeDisabled();
    expect(screen.getByRole('spinbutton', { name: 'Tile Overlap' })).toBeEnabled();

    // Turning it off returns the pinned fields to the tool's defaults.
    fireEvent.click(screen.getByRole('checkbox', { name: 'Correct only' }));
    expect(onChange).toHaveBeenLastCalledWith({
      steps: [{ tool: 'bxt', parameters: { overlap: 0.3 } }],
    } satisfies RcAstroProcessing);
  });

  it('offers no Correct only when the schema lacks a pinned parameter', async () => {
    server.use(http.get('/api/tools/rc-astro', () => ok(capabilities)));
    render(
      <StackRcAstroControls label="Sh2 157 R" config={{ steps: [{ tool: 'bxt', parameters: {} }] }}
        disabled={false} onChange={() => {}} />,
      { wrapper: wrapper() }
    );
    await screen.findByRole('spinbutton', { name: 'Sharpen Stars' });
    expect(screen.queryByRole('checkbox', { name: 'Correct only' })).toBeNull();
  });
});
