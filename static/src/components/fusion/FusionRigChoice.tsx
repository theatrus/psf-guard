import type { FusionCandidate } from '../../api/types';
import { choiceKey } from './fusionKeys';

function whyListed(candidate: FusionCandidate): string {
  if (candidate.same_project) return 'The same project on another rig';
  if (candidate.apart_degrees === undefined) return 'Has a target in common';
  if (candidate.apart_degrees < 1 / 60) return 'Points at the same place';
  return `Points ${Math.round(candidate.apart_degrees * 60)}′ away`;
}

/** The projects of the same sky, to choose the rigs to fuse. */
export default function FusionRigChoice({ candidates, chosen, onToggle, disabled }: {
  candidates: FusionCandidate[];
  chosen: Set<string>;
  onToggle: (key: string) => void;
  disabled: boolean;
}) {
  return (
    <ul className="fusion-candidates">
      {candidates.map((candidate) => {
        const key = choiceKey(candidate);
        return (
          <li key={key}>
            <label className="fusion-check">
              <input
                type="checkbox"
                checked={chosen.has(key)}
                disabled={disabled || !candidate.project}
                onChange={() => onToggle(key)}
              />
              <span>
                {candidate.catalog_name}: {candidate.project_name}
                <small>
                  {candidate.project
                    ? `${whyListed(candidate)} · ${candidate.frames} ${candidate.frames === 1 ? 'frame' : 'frames'}`
                    : 'This project has no GUID, so it cannot be fused. Open this database in Settings and click Fill in GUIDs.'}
                </small>
              </span>
            </label>
          </li>
        );
      })}
    </ul>
  );
}
