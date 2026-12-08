import {
  setDisplayPreferences,
  useDisplayPreferences,
} from '../hooks/useDisplayPreferences';

/** The help text for Simplify small cards, in the View panel's tooltip and
 *  under the Settings › Review checkbox. */
export const SIMPLIFY_SMALL_CARDS_HELP =
  'A card narrower than 240 pixels shows only its preview and one line of facts, '
  + 'with a thinner border: its score, chips, overlays and status line are hidden. '
  + 'The border colour still shows the grade.';

/**
 * The View panel's switch for Simplify small cards. One preference with
 * Settings › Review, so Images, Sequence and mosaics change together.
 */
export default function SmallCardsChoice() {
  const preferences = useDisplayPreferences();
  return (
    <div className="toolbar-field">
      <span className="toolbar-caption">Small cards</span>
      <label className="toolbar-check" title={SIMPLIFY_SMALL_CARDS_HELP}>
        <input
          type="checkbox"
          checked={preferences.simplifySmallCards ?? true}
          onChange={(event) => setDisplayPreferences({
            ...preferences,
            simplifySmallCards: event.target.checked,
          })}
        />
        Simplify
      </label>
    </div>
  );
}
