import {
  setDisplayPreferences,
  SIMPLIFY_CARDS_CHOICES,
  SIMPLIFY_CARDS_LABELS,
  simplifyCardsChoice,
  useDisplayPreferences,
} from '../hooks/useDisplayPreferences';

/** What Simplify cards does, in the View panel's tooltip and under the
 *  Settings › Review choice. */
export const SIMPLIFY_CARDS_HELP =
  'A simplified card shows only its preview and one line of facts, with a thinner border: '
  + 'its score, chips, overlays and status line are hidden. The border colour still shows the grade. '
  + 'Small cards are narrower than 240 pixels; medium cards are narrower than 400 pixels.';

/**
 * The View panel's choice of which cards to simplify. One preference with
 * Settings › Review, so Images, Sequence and mosaics change together.
 */
export default function SimplifyCardsChoice({ id }: { id: string }) {
  const preferences = useDisplayPreferences();
  return (
    <div className="toolbar-field">
      <label className="toolbar-caption" htmlFor={id}>Simplify</label>
      <select
        id={id}
        value={simplifyCardsChoice(preferences.simplifyCards)}
        title={SIMPLIFY_CARDS_HELP}
        onChange={(event) => setDisplayPreferences({
          ...preferences,
          simplifyCards: simplifyCardsChoice(event.target.value),
        })}
      >
        {SIMPLIFY_CARDS_CHOICES.map((choice) => (
          <option key={choice} value={choice}>{SIMPLIFY_CARDS_LABELS[choice]}</option>
        ))}
      </select>
    </div>
  );
}
