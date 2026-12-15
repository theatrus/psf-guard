import { fireEvent, render, screen } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { PICTURE_STEPS, PIXEL_MATH_HELP, stepControls } from '../../../api/stepControls';
import type { StudioEditCommand, StudioTreeRow } from '../../../api/types';
import StudioPictureControls from '../StudioPictureControls';

const STEP = '11111111-1111-4111-8111-111111111111';
const OTHER_STEP = '33333333-3333-4333-8333-333333333333';
const LAYER = '22222222-2222-4222-8222-222222222222';

/** A Pixel math layer's row, as the server lists it. */
function mathRow(change: { step?: string; mode?: 'rgb' | 'split'; rgb?: string; blue?: string } = {}): StudioTreeRow {
  const mode = change.mode ?? 'rgb';
  const expressions = mode === 'rgb'
    ? [{ id: 'rgb', value: change.rgb ?? 't' }]
    : [{ id: 'red', value: 'r' }, { id: 'green', value: 'g' }, { id: 'blue', value: change.blue ?? 'b' }];
  return {
    key: JSON.stringify({ layer: LAYER }),
    section: 'layers',
    row: { layer: LAYER },
    place: { layer: { layer: LAYER, alone: false } },
    name: 'Pixel math',
    words: 'every layer beneath',
    depth: 0,
    on: true,
    notes: [],
    edit: {
      step: change.step ?? STEP,
      layer: LAYER,
      operation: 'Pixel math',
      controls: [{ id: 'mode', value: mode }, ...expressions, { id: 'result', value: 'computed' }],
      opacity: 1,
      removable: true,
      pixel_math_templates: [
        { name: 'Invert', does: 'Each channel turned over: 1 less the channel.' },
        { name: 'Saturation', does: 'Each channel moved away from the luminance.' },
      ],
      in_studio: [],
    },
  };
}

/** What the page knows besides the row: an edit on its way, or refused. */
interface PageState {
  busy?: boolean;
  refusal?: string;
}

function show(row: StudioTreeRow, canWrite = true) {
  const send = vi.fn<(command: StudioEditCommand, moving?: boolean) => void>();
  const page = (shown: StudioTreeRow, state: PageState = {}) => (
    <StudioPictureControls
      row={shown}
      canWrite={canWrite}
      locked={false}
      busy={state.busy ?? false}
      refusal={state.refusal}
      send={send}
      openInStudio={null}
    />
  );
  const view = render(page(row));
  return { send, show: (next: StudioTreeRow, state?: PageState) => view.rerender(page(next, state)) };
}

const field = (name: string) => screen.getByRole('textbox', { name }) as HTMLTextAreaElement;

describe('StudioPictureControls for a Pixel math step', () => {
  it('lists Pixel math among the steps to add, with its controls in the schema', () => {
    expect(PICTURE_STEPS).toContain('Pixel math');
    expect(stepControls('Pixel math').map((control) => control.kind))
      .toEqual(['choice', 'expression', 'expression', 'expression', 'expression', 'choice']);
  });

  it('shows the one expression, the choices and the folded syntax help', () => {
    show(mathRow());
    expect((screen.getByRole('combobox', { name: 'Expressions' }) as HTMLSelectElement).value).toBe('rgb');
    expect(field('Red, green and blue').value).toBe('t');
    expect(screen.queryByRole('textbox', { name: 'Red' })).toBeNull();
    expect((screen.getByRole('combobox', { name: 'Result' }) as HTMLSelectElement).value).toBe('computed');
    // The syntax help is collapsed until it is opened.
    const help = screen.getByText('What you can write in an expression').closest('details')!;
    expect(help.open).toBe(false);
    expect(help.textContent).toContain(PIXEL_MATH_HELP);
    expect(screen.queryByText(/^Not applied/)).toBeNull();
  });

  it('shows an expression for each channel when the step is split', () => {
    show(mathRow({ mode: 'split', blue: 'OIII' }));
    expect(field('Red').value).toBe('r');
    expect(field('Green').value).toBe('g');
    expect(field('Blue').value).toBe('OIII');
    expect(screen.queryByRole('textbox', { name: 'Red, green and blue' })).toBeNull();
  });

  it('sends an expression when its field is left, and not again until it changes', () => {
    const { send, show: showRow } = show(mathRow());
    const rgb = field('Red, green and blue');
    // Leaving the field as it is sends nothing.
    fireEvent.blur(rgb);
    expect(send).not.toHaveBeenCalled();

    fireEvent.change(rgb, { target: { value: 'min(t,' } });
    expect(send).not.toHaveBeenCalled();
    // What is typed is not the picture's until the field is left.
    expect(rgb).toHaveAccessibleDescription('Not applied yet');
    expect(rgb).not.toHaveAttribute('aria-invalid');
    showRow(mathRow(), { busy: true });
    fireEvent.blur(rgb);
    expect(send).toHaveBeenCalledTimes(1);
    expect(send).toHaveBeenLastCalledWith(
      { command: 'set_step_setting', step: STEP, path: 'rgb', value: 'min(t,' },
      false,
    );
    // While the edit is on its way the field says nothing.
    expect(screen.queryByText(/^Not applied/)).toBeNull();
    // The server refused it: the field says why and keeps the text, which
    // is not sent again as it is.
    showRow(mathRow(), { refusal: 'Pixel math could not be applied: the expression ends early.' });
    expect(rgb.value).toBe('min(t,');
    expect(rgb).toHaveAttribute('aria-invalid', 'true');
    expect(rgb).toHaveAccessibleDescription(
      'Not applied Pixel math could not be applied: the expression ends early.',
    );
    fireEvent.blur(rgb);
    expect(send).toHaveBeenCalledTimes(1);

    fireEvent.change(rgb, { target: { value: 'min(t, 0.8)' } });
    fireEvent.keyDown(rgb, { key: 'Enter', ctrlKey: true });
    expect(send).toHaveBeenCalledTimes(2);
    expect(send.mock.calls[1][0]).toEqual(
      { command: 'set_step_setting', step: STEP, path: 'rgb', value: 'min(t, 0.8)' },
    );
    // Enter alone starts a new line and sends nothing.
    fireEvent.change(rgb, { target: { value: 'm = ~t' } });
    fireEvent.keyDown(rgb, { key: 'Enter' });
    expect(send).toHaveBeenCalledTimes(2);
  });

  it('shows the expression the server holds once it answers, and each step its own', () => {
    const { show: showRow } = show(mathRow());
    fireEvent.change(field('Red, green and blue'), { target: { value: ' ~t ' } });
    showRow(mathRow({ rgb: '~t' }));
    expect(field('Red, green and blue').value).toBe('~t');
    // What is typed for one step is not shown for another.
    fireEvent.change(field('Red, green and blue'), { target: { value: 'half typed' } });
    showRow(mathRow({ step: OTHER_STEP, rgb: '~t' }));
    expect(field('Red, green and blue').value).toBe('~t');
  });

  it('sets one expression or three, and the result, as choices', () => {
    const { send } = show(mathRow());
    fireEvent.change(screen.getByRole('combobox', { name: 'Expressions' }), { target: { value: 'split' } });
    expect(send).toHaveBeenLastCalledWith(
      { command: 'set_step_setting', step: STEP, path: 'mode', value: 'split' },
      false,
    );
    fireEvent.change(screen.getByRole('combobox', { name: 'Result' }), { target: { value: 'rescale' } });
    expect(send).toHaveBeenLastCalledWith(
      { command: 'set_step_setting', step: STEP, path: 'result', value: 'rescale' },
      false,
    );
  });

  it('writes the chosen template into the step', () => {
    const { send } = show(mathRow());
    const template = screen.getByRole('combobox', { name: 'Template' }) as HTMLSelectElement;
    expect(template.value).toBe('Invert');
    expect(screen.getByText('Each channel turned over: 1 less the channel.')).toBeInTheDocument();
    fireEvent.change(template, { target: { value: 'Saturation' } });
    expect(screen.getByText('Each channel moved away from the luminance.')).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Use template' }));
    expect(send).toHaveBeenLastCalledWith({ command: 'use_pixel_math_template', step: STEP, name: 'Saturation' });
  });

  it('shows a read-only account the expression with no way to change it', () => {
    const { send } = show(mathRow(), false);
    expect(field('Red, green and blue')).toBeDisabled();
    expect(screen.queryByRole('combobox', { name: 'Template' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Use template' })).toBeNull();
    expect(send).not.toHaveBeenCalled();
  });
});
