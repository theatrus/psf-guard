import {
  setDisplayPreferences,
  SIMPLIFY_CARDS_CHOICES,
  SIMPLIFY_CARDS_KEY,
  SIMPLIFY_CARDS_LABELS,
  simplifyCardsChoice,
  useDisplayPreferences,
} from '../../hooks/useDisplayPreferences';

/** What Simplify cards does, in the View panel's tooltip and under the
 *  Settings › Review choices. */
export const SIMPLIFY_CARDS_HELP =
  'A simplified card shows only its preview and one line of facts, with a thinner border: '
  + 'its score, chips, overlays and status line are hidden, and a dot before the filter shows its grade. '
  + 'Small cards are narrower than 240 pixels; medium cards are narrower than 400 pixels.';

/**
 * The View panel's choice of which cards to simplify, for Images or for
 * Sequence. Settings › Review shows the same two choices. A mosaic's
 * sequence follows Sequence.
 */
export default function SimplifyCardsChoice({ id, view }: { id: string; view: 'grid' | 'sequence' }) {
  const preferences = useDisplayPreferences();
  const key = SIMPLIFY_CARDS_KEY[view];
  return (
    <div className="toolbar-field">
      <label className="toolbar-caption" htmlFor={id}>Simplify</label>
      <select
        id={id}
        value={simplifyCardsChoice(preferences[key])}
        title={SIMPLIFY_CARDS_HELP}
        onChange={(event) => setDisplayPreferences({
          ...preferences,
          [key]: simplifyCardsChoice(event.target.value),
        })}
      >
        {SIMPLIFY_CARDS_CHOICES.map((choice) => (
          <option key={choice} value={choice}>{SIMPLIFY_CARDS_LABELS[choice]}</option>
        ))}
      </select>
    </div>
  );
}
