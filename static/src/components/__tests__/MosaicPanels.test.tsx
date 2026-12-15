import { cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import type { DirectorLayout } from '../../api/directorTypes';
import MosaicPanels, { type MosaicPanelsProps } from '../director/MosaicPanels';
import { NUMBERED_PATTERN, gridLayout, nameByPattern, panelLabel, renamePanel } from '../director/mosaicLayout';

const grid = () => gridLayout({ rows: 1, columns: 2, overlap_percent: 20 });

function show(layout: DirectorLayout, over: Partial<MosaicPanelsProps> = {}) {
  const onEdit = vi.fn<MosaicPanelsProps['onEdit']>();
  const props: MosaicPanelsProps = {
    layout, issues: [], selected: null, onSelect: vi.fn(), frames: () => 0, isLocked: () => false, canWrite: true, onEdit,
    onExtend: vi.fn(), onRing: vi.fn(), onFill: vi.fn(), scope: 'mosaic', onScope: vi.fn(), overlap: 20, onOverlap: vi.fn(),
    undo: { can: false, run: vi.fn() }, redo: { can: false, run: vi.fn() }, invalid: false, notice: '', gridBlocked: null, ...over,
  };
  render(<MosaicPanels {...props} />);
  return onEdit;
}

describe('panel names in the panel list', () => {
  it('numbers every panel when Numbered is chosen, and keeps the pattern for later panels', () => {
    const onEdit = show(grid());
    const names = screen.getByRole('combobox', { name: 'Panel names' });
    expect(names).toHaveValue('id');
    fireEvent.change(names, { target: { value: 'number' } });
    expect(onEdit).toHaveBeenCalledTimes(1);
    const [next, what] = onEdit.mock.calls[0];
    expect(next.name_pattern).toBe(NUMBERED_PATTERN);
    expect(next.panels.map(panelLabel)).toEqual(['Panel 1', 'Panel 2']);
    expect(what).toBe('Numbered the panels.');
  });

  it('lists panels by their names and goes back to ids', () => {
    const onEdit = show(nameByPattern(grid(), NUMBERED_PATTERN));
    const list = screen.getByRole('list', { name: 'Panels' });
    expect(within(list).getAllByRole('button').map(button => button.textContent)).toEqual(['Panel 1', 'Panel 2']);
    expect(screen.getByRole('combobox', { name: 'Panel names' })).toHaveValue('number');
    // Asking for a pattern of one's own starts from the one in use and renames nothing.
    fireEvent.change(screen.getByRole('combobox', { name: 'Panel names' }), { target: { value: 'custom' } });
    expect(screen.getByRole('textbox', { name: 'Panel name pattern' })).toHaveValue(NUMBERED_PATTERN);
    expect(onEdit).not.toHaveBeenCalled();
    fireEvent.change(screen.getByRole('combobox', { name: 'Panel names' }), { target: { value: 'id' } });
    const [next] = onEdit.mock.calls[0];
    expect(next.name_pattern).toBeUndefined();
    expect(next.panels.map(panelLabel)).toEqual(['r1c1', 'r1c2']);
  });

  it('takes a pattern someone types once it can name panels', () => {
    const onEdit = show(grid());
    // Panels called by their ids start from a short pattern to change.
    fireEvent.change(screen.getByRole('combobox', { name: 'Panel names' }), { target: { value: 'custom' } });
    expect(onEdit.mock.calls[0][0].panels.map(panelLabel)).toEqual(['P1', 'P2']);
    const pattern = screen.getByRole('textbox', { name: 'Panel name pattern' });
    expect(pattern).toHaveValue('P{n}');
    fireEvent.change(pattern, { target: { value: 'Tile' } });
    fireEvent.keyDown(pattern, { key: 'Enter' });
    expect(screen.getByRole('alert')).toHaveTextContent("Pattern: add {n} for the panel's number or {a} for its letter.");
    expect(pattern).toHaveAttribute('aria-invalid', 'true');
    expect(onEdit).toHaveBeenCalledTimes(1);
    fireEvent.change(pattern, { target: { value: 'Tile {a}' } });
    // What the pattern makes is shown before it is applied.
    expect(screen.getByTestId('framing-panel-names-makes')).toHaveTextContent('Makes Tile A, Tile B, Tile C. Press Enter to rename the panels.');
    fireEvent.keyDown(pattern, { key: 'Enter' });
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    const [next] = onEdit.mock.calls[1];
    expect(next.name_pattern).toBe('Tile {a}');
    expect(next.panels.map(panelLabel)).toEqual(['Tile A', 'Tile B']);
  });

  it('renames the chosen panel and refuses a name another panel has', () => {
    const onEdit = show(renamePanel(grid(), 'r1c1', 'Core'), { selected: 'r1c2' });
    const name = screen.getByRole('textbox', { name: 'Name of panel r1c2' });
    expect(name).toHaveValue('');
    expect(name).toHaveAttribute('placeholder', 'r1c2');
    fireEvent.change(name, { target: { value: 'core' } });
    fireEvent.blur(name);
    expect(screen.getByRole('alert')).toHaveTextContent('Name: another panel is called Core.');
    fireEvent.change(name, { target: { value: 'a/b' } });
    fireEvent.keyDown(name, { key: 'Enter' });
    expect(screen.getByRole('alert')).toHaveTextContent('Name: none of');
    expect(onEdit).not.toHaveBeenCalled();
    fireEvent.change(name, { target: { value: '  West wing ' } });
    fireEvent.keyDown(name, { key: 'Enter' });
    const [next, what] = onEdit.mock.calls[0];
    expect(next.panels.map(panelLabel)).toEqual(['Core', 'West wing']);
    expect(what).toBe('Renamed r1c2 to West wing.');
  });

  it('takes a name away when the field is emptied, and says what a rename does to a shot panel', () => {
    const onEdit = show(renamePanel(grid(), 'r1c1', 'Core'), { selected: 'r1c1', frames: id => id === 'r1c1' ? 12 : 0 });
    expect(within(screen.getByTestId('framing-chosen')).getByText('Activation renames its target. Frames already shot keep their file names.')).toBeInTheDocument();
    const name = screen.getByRole('textbox', { name: 'Name of panel r1c1' });
    expect(name).toHaveValue('Core');
    fireEvent.change(name, { target: { value: '' } });
    fireEvent.blur(name);
    const [next, what] = onEdit.mock.calls[0];
    expect(next.panels.map(panelLabel)).toEqual(['r1c1', 'r1c2']);
    expect(what).toBe('Core is called r1c1 again.');
  });

  it('offers to rename the panels in order when their numbers no longer run from the top left', () => {
    const numbered = nameByPattern(grid(), NUMBERED_PATTERN);
    show(numbered);
    expect(screen.queryByRole('button', { name: 'Rename in order' })).not.toBeInTheDocument();
    cleanup();
    const swapped = renamePanel(renamePanel(renamePanel(numbered, 'r1c1', 'Spare'), 'r1c2', 'Panel 1'), 'r1c1', 'Panel 2');
    const onEdit = show(swapped);
    fireEvent.click(screen.getByRole('button', { name: 'Rename in order' }));
    expect(onEdit.mock.calls[0][0].panels.map(panelLabel)).toEqual(['Panel 1', 'Panel 2']);
    expect(onEdit.mock.calls[0][1]).toBe('Renamed the panels in order.');
  });

  it('asks before a new way of naming replaces names someone typed', () => {
    const onEdit = show(renamePanel(nameByPattern(grid(), NUMBERED_PATTERN), 'r1c2', 'West wing'));
    const names = screen.getByRole('combobox', { name: 'Panel names' });
    fireEvent.change(names, { target: { value: 'letter' } });
    expect(onEdit).not.toHaveBeenCalled();
    const ask = screen.getByTestId('framing-panel-names-replace');
    expect(ask).toHaveTextContent('This replaces the name you typed (West wing).');
    fireEvent.click(within(ask).getByRole('button', { name: 'Keep the names' }));
    expect(screen.queryByTestId('framing-panel-names-replace')).not.toBeInTheDocument();
    expect(names).toHaveValue('number');
    expect(onEdit).not.toHaveBeenCalled();
    fireEvent.change(names, { target: { value: 'id' } });
    fireEvent.click(screen.getByRole('button', { name: 'Rename every panel' }));
    expect(onEdit.mock.calls[0][0].panels.map(panelLabel)).toEqual(['r1c1', 'r1c2']);
    expect(onEdit.mock.calls[0][1]).toBe('Named the panels by their ids.');
  });

  it('offers no naming to someone who cannot change the plan', () => {
    show(renamePanel(grid(), 'r1c1', 'Core'), { selected: 'r1c1', canWrite: false });
    expect(screen.queryByRole('combobox', { name: 'Panel names' })).not.toBeInTheDocument();
    expect(screen.queryByRole('textbox', { name: 'Name of panel r1c1' })).not.toBeInTheDocument();
    expect(within(screen.getByRole('list', { name: 'Panels' })).getAllByRole('button')[0]).toHaveTextContent('Core');
  });
});
