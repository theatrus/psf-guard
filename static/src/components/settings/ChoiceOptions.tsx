import type { ChoiceGroup } from '../../api/types';
import { applies, applySettings, holds } from '../../utils/choices';

/**
 * A group of options, one of which `value` has. `name` keeps the radio
 * buttons apart from another list's on the same page.
 */
export default function ChoiceOptions<T>({
  name,
  group,
  value,
  onChange,
}: {
  name: string;
  group: ChoiceGroup;
  value: T;
  onChange: (next: T) => void;
}) {
  if (group.control.kind !== 'options') return null;
  return (
    <fieldset
      className="calibration-settings-group stack-method-group"
      disabled={!applies(group, value)}
    >
      <legend>{group.legend}</legend>
      {group.help && <p className="muted stack-method-help">{group.help}</p>}
      {group.control.options.map((option) => (
        <label key={option.label} className="review-preference">
          <input
            type="radio"
            name={`${name}-${group.key}`}
            checked={holds(value, option.sets)}
            onChange={() => onChange(applySettings(value, option.sets))}
          />
          <span>
            <span className="stack-method-label">
              {option.label}
              {option.recommended && <> <em className="stack-method-default">recommended</em></>}
            </span>
            <small>{option.help}</small>
          </span>
        </label>
      ))}
    </fieldset>
  );
}
