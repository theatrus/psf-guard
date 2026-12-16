import type { ImportOutcome, WbppMasterPlan } from '../../api/types';

/** How the import found a master's target, in plain words. */
function matchedBy(how: string | null): string {
  switch (how) {
    case 'log':
      return 'its lights, listed in the WBPP log';
    case 'coordinates':
      return 'its position';
    default:
      return 'its object name';
  }
}

function result(plan: WbppMasterPlan, preview: boolean): string {
  if (!plan.target) return `Not added: ${plan.reason ?? 'no target matches it'}.`;
  if (plan.error) return `Not added: ${plan.error}`;
  if (plan.unchanged) return 'Already a WBPP stack.';
  if (plan.added) return 'Added as a WBPP stack.';
  return preview ? 'Will be added as a WBPP stack.' : 'Not added.';
}

/**
 * The WBPP master lights a folder import found. Each master whose target the
 * import finds becomes a WBPP stack of that target after the import; the
 * list shows the target, how it was found, and what happened.
 */
export default function WbppMasterList({ outcome }: { outcome: ImportOutcome }) {
  const masters = outcome.wbpp_masters ?? [];
  const others = outcome.wbpp_other_versions ?? 0;
  return (
    <div className="import-wbpp-masters">
      <div className="muted">
        {masters.length === 1 ? '1 WBPP master light' : `${masters.length} WBPP master lights`}{' '}
        found. A master with a matching target becomes a WBPP stack of that target, in the
        project&apos;s Stacks view.
        {others > 0 &&
          ` ${others} other ${others === 1 ? 'version' : 'versions'} (drizzled or uncropped) left out: PSF Guard keeps one master per filter and exposure.`}
      </div>
      <ul className="import-project-list" aria-label="WBPP master lights">
        {masters.map((plan) => (
          <li key={plan.path} title={plan.path}>
            {plan.filter || plan.file}
            {plan.target &&
              ` → ${plan.project ? `${plan.project} / ` : ''}${plan.target}, matched by ${matchedBy(plan.matched_by)}`}
            {plan.frames != null && ` · ${plan.frames} ${plan.frames === 1 ? 'light' : 'lights'}`}
            {' — '}
            {result(plan, outcome.dry_run)}
          </li>
        ))}
      </ul>
    </div>
  );
}
