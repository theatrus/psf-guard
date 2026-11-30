import { useMemo } from 'react';
import type { StudioPictureTree, StudioTreeRow, StudioTreeSection } from '../../api/types';
import { isInputHead, isLayerRow } from './rows';

/** Each part of the tree's heading, as PSF Studio's tree has it. */
const SECTION_HEADINGS: Record<StudioTreeSection, string> = {
  picture: 'Picture',
  layers: 'Layers',
  masks: 'Masks',
  stars: 'Stars and lines',
  inputs: 'Inputs',
};

interface StudioPictureTreeProps {
  tree: StudioPictureTree;
  selected: string;
  /** The inputs whose steps and stack are listed. */
  openInputs: ReadonlySet<string>;
  canWrite: boolean;
  /** The keys of the rows the last edit changed. */
  changed: ReadonlySet<string>;
  onSelect: (row: StudioTreeRow) => void;
  onToggleInput: (input: string) => void;
  /** Turns a row's step on or off, or shows or hides its layer. */
  onSwitch: (row: StudioTreeRow, on: boolean) => void;
}

/**
 * A picture's tree, in the order the server lists its rows, which is the
 * order PSF Studio lists them in: the final picture on top, then the
 * layers, the masks, the stars and lines, and the inputs. A row uses
 * everything below it. An input's steps are folded until its row is opened
 * or one of them is selected.
 */
export default function StudioPictureTreeView({
  tree, selected, openInputs, canWrite, changed, onSelect, onToggleInput, onSwitch,
}: StudioPictureTreeProps) {
  const selectedInput = useMemo(
    () => tree.rows.find((row) => row.key === selected)?.input,
    [tree.rows, selected],
  );
  // The server's order is kept: rows are only grouped under their part's
  // heading and left out while their input is folded.
  const parts = useMemo(() => {
    const listed: { section: StudioTreeSection; rows: StudioTreeRow[] }[] = [];
    for (const row of tree.rows) {
      const last = listed[listed.length - 1];
      if (last && last.section === row.section) last.rows.push(row);
      else listed.push({ section: row.section, rows: [row] });
    }
    return listed;
  }, [tree.rows]);

  const isOpen = (input: string) => openInputs.has(input) || selectedInput === input;

  return (
    <nav className="studio-picture-tree" aria-label="Picture tree" data-testid="studio-picture-tree">
      {parts.map((part) => (
        <section key={part.section} aria-label={SECTION_HEADINGS[part.section]}>
          <h3>{SECTION_HEADINGS[part.section]}</h3>
          <ul>
            {part.rows
              .filter((row) => !row.input || isInputHead(row) || isOpen(row.input))
              .map((row) => {
                const head = isInputHead(row);
                const open = head && row.input ? isOpen(row.input) : false;
                return (
                  <li
                    key={row.key}
                    className="studio-picture-tree-row"
                    data-depth={Math.min(row.depth, 4)}
                    data-changed={changed.has(row.key) ? 'true' : undefined}
                    data-testid="studio-picture-tree-row"
                  >
                    {head && row.input ? (
                      <button
                        type="button"
                        className="studio-picture-tree-fold"
                        aria-expanded={open}
                        aria-label={open ? `Hide the steps of ${row.name}` : `Show the steps of ${row.name}`}
                        onClick={() => onToggleInput(row.input!)}
                      >
                        {open ? '▾' : '▸'}
                      </button>
                    ) : (
                      <span className="studio-picture-tree-fold" aria-hidden="true" />
                    )}
                    <button
                      type="button"
                      className="studio-picture-tree-name"
                      aria-current={row.key === selected ? 'true' : undefined}
                      onClick={() => onSelect(row)}
                    >
                      <strong>{row.name}</strong>
                      <span className="muted">{row.words}</span>
                      {row.notes.map((note) => (
                        <span key={note} className="studio-picture-note">{note}</span>
                      ))}
                    </button>
                    {row.on !== undefined && (
                      <button
                        type="button"
                        role="switch"
                        className="studio-picture-switch"
                        aria-checked={row.on}
                        aria-label={isLayerRow(row) ? `Show ${row.name}` : `${row.name} on`}
                        disabled={!canWrite}
                        onClick={() => onSwitch(row, !row.on)}
                      >
                        {row.on ? 'on' : 'off'}
                      </button>
                    )}
                  </li>
                );
              })}
          </ul>
        </section>
      ))}
    </nav>
  );
}
