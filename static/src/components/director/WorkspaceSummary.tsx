import { useId, useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { Link } from 'react-router-dom';
import { ArrowLeft, Check, ChevronDown, Send, TriangleAlert } from 'lucide-react';
import { apiClient } from '../../api/client';
import { useDirectorStatus } from '../../hooks/useDirectorStatus';
import type { DirectorObjective, DirectorRigProfileSummary } from '../../api/types';
import { useActivationState } from './activationState';
import { formatDec, formatRaHours } from './framingModel';
import { KNOWN_BANDPASSES, objectiveName } from './planModel';
import { retryWhenBusy } from './retry';

/** What a rig still lacks for planning: the parts of its profile the
 *  footprint, the visibility and the exposures are worked out from. */
function rigGaps(rig: DirectorRigProfileSummary | undefined): string[] {
  if (!rig?.profile) return ['no rig profile'];
  const gaps: string[] = [];
  if (!rig.profile.optics && !rig.field_of_view) gaps.push('no optics');
  // The rig's own location, else its planning site's.
  if (!(rig.site ? rig.site.location : rig.profile.site)) gaps.push('no site');
  return gaps;
}

const bandpassName = (id: string) => KNOWN_BANDPASSES.find(entry => entry.id === id)?.name ?? id;

// A count applies to each listed band, never to the group as a whole.
function groupedGoals(objectives: DirectorObjective[]) {
  const groups = new Map<string, { bands: string[]; unit: string }>();
  const seen = new Set<string>();
  const repeated = new Set<string>();
  for (const { bandpass_id } of objectives) {
    if (seen.has(bandpass_id)) repeated.add(bandpass_id);
    seen.add(bandpass_id);
  }
  for (const objective of objectives) {
    const { goal, bandpass_id } = objective;
    const amount = goal.kind === 'frames' ? `${goal.value} ${goal.value === 1 ? 'frame' : 'frames'}` : `${goal.value} h`;
    const group = groups.get(amount) ?? { bands: [], unit: goal.kind === 'frames' ? ' per rig' : '' };
    group.bands.push(repeated.has(bandpass_id) ? objectiveName(objective) : bandpassName(bandpass_id));
    groups.set(amount, group);
  }
  return Array.from(groups, ([amount, { bands, unit }]) =>
    <span key={amount} className="workspace-pill">{bands.join(', ')} · {amount}{bands.length > 1 && ' each'}{unit}</span>);
}

/** The workspace's summary, once at the top of every tab: the project,
 *  where it points, what it asks for, each rig and whether it is ready, and
 *  whether the rig databases have what is saved. Each fact lives here so
 *  the tabs need not repeat it. */
export default function WorkspaceSummary({ projectId, projectName, back, rigs, onActivation, hideActivation = false, fusion, children }: {
  children?: React.ReactNode;
  projectId: string;
  projectName: string;
  /** The Library address to go back to. */
  back: string;
  /** Rigs the plan names: a linked database, or a contribution. `off`: a
   *  linked rig that shoots none of it. */
  rigs: Array<{ id: string; name: string; off?: boolean }>;
  /** Open the activation preview; the summary offers it beside where the
   *  plan stands. */
  onActivation?: () => void;
  /** The activation bar is up and says it already. */
  hideActivation?: boolean;
  /** The plan's fused projects, shown after its rigs. */
  fusion?: React.ReactNode;
}) {
  const { last, savedPlan, savedFraming, behind, notSynced, unsent, matches, checking, unchecked, notReady } = useActivationState(projectId);
  const status = useDirectorStatus();
  const profiles = useQuery({ queryKey: ['directorRigProfiles'], queryFn: apiClient.getDirectorRigProfiles, retry: retryWhenBusy, retryDelay: 700, refetchOnWindowFocus: false });
  const [expanded, setExpanded] = useState(false);
  const detailId = useId();
  const rigDetails = rigs.map(rig => ({ ...rig, gaps: profiles.data ? rigGaps(profiles.data.find(entry => entry.rig.id === rig.id)) : [] }));
  const missing = rigDetails.filter(rig => rig.gaps.length > 0).length;
  const framing = savedFraming.data?.draft;
  const objectives = savedPlan.data?.plan?.objectives ?? [];
  // Rows that already match count as activated, recorded or not. Not "Active":
  // that is a Target Scheduler project state, which the project in each
  // database keeps whatever this says. The pill stays short; why is in its
  // tooltip. A current record answers at once; where it cannot, the rows
  // are read first, rather than say one thing and then another. A remote
  // site that lacks the last activation still needs it, whatever the rows
  // here hold. Not "Synced" either: that is the catalog Sync.
  const synced = { tone: 'ok', text: 'Activated', title: 'The rig databases match the saved plan' } as const;
  // A plan the server cannot activate yet says what to do instead of
  // offering an activation it would refuse.
  const activation: { tone?: 'ok' | 'behind'; text: string; title?: string } | null = checking ? { text: 'Checking the rigs…' }
    : notReady ? { tone: 'behind', text: "Can't activate yet", title: notReady }
    : matches && unsent.length === 0 ? synced
    : last.data
      ? behind.length > 0 || unsent.length > 0 ? { tone: 'behind', text: 'Activation needed', title: notSynced }
        : unchecked ? { tone: 'behind', ...unchecked }
        : synced
      : last.isSuccess ? { tone: 'behind', text: 'Activation needed', title: notSynced } : null;
  return <div className="workspace-summary" aria-label="Plan summary" role="region">
    <div className="workspace-summary-head">
      <Link className="workspace-pill workspace-back" to={`/?${back}`}><ArrowLeft size={14} />Library</Link>
      <h2 className="workspace-summary-name" title={projectName}>{projectName}</h2>
      {status.data && !status.data.database_management && <span className="workspace-pill" title="This server does not write to rig databases" data-testid="summary-drafts-only">Drafts only</span>}
      <button type="button" className="workspace-details" aria-controls={detailId} aria-expanded={expanded} onClick={() => setExpanded(!expanded)}>
        Details
        {missing > 0 && <span><TriangleAlert size={13} aria-hidden="true" />{missing}<span className="workspace-tab-edited-text">{missing === 1 ? ' rig needs setup' : ' rigs need setup'}</span></span>}
        <ChevronDown size={14} />
      </button>
      {children}
      {/* Where the plan stands is a pill; the action beside it is a button. */}
      {activation && !hideActivation && <span className="workspace-activation">
        <span className={`workspace-pill${activation.tone ? ` is-${activation.tone}` : ''}`} data-testid="summary-activation" title={activation.title}>
          {activation.tone === 'ok' && <Check size={14} aria-hidden="true" />}
          {activation.tone === 'behind' && <TriangleAlert size={14} aria-hidden="true" />}
          {activation.text}
        </span>
        {notReady
          ? <span className="workspace-activation-reason" data-testid="summary-not-ready">{notReady}</span>
          : onActivation && <button type="button" className="workspace-activate" title="Review changes before applying them to the rigs" onClick={onActivation}><Send size={14} aria-hidden="true" />Preview activation…</button>}
      </span>}
    </div>
    <div id={detailId} className={`workspace-summary-line${expanded ? ' is-expanded' : ''}`}>
      {framing
        ? <span className="workspace-pill is-strong" data-testid="summary-target">{framing.target_name !== projectName && framing.target_name} <small>{formatRaHours(framing.center.ra_degrees)} {formatDec(framing.center.dec_degrees)}</small></span>
        : savedFraming.isSuccess && <span className="workspace-pill">No framing saved yet</span>}
      {objectives.length > 0
        ? <span className="workspace-pills" data-testid="summary-goals">{groupedGoals(objectives)}</span>
        : savedPlan.isSuccess && <span className="workspace-pill">No objectives yet</span>}
      {rigDetails.map(rig => {
        const { gaps } = rig;
        return <span key={rig.id} className={`workspace-pill workspace-rig${gaps.length ? ' is-missing' : ' is-ok'}`}
          title={gaps.length ? `${rig.name}: ${gaps.join(', ')}. Open the database under Settings → Databases & rigs → Overview, then choose Rig setup.` : `${rig.name} is set up`}>
          {gaps.length ? <TriangleAlert size={14} aria-hidden="true" /> : <Check size={14} aria-hidden="true" />}
          {rig.name}{gaps.length > 0 && <small> · {gaps.join(', ')}</small>}{rig.off && <small> · off</small>}
        </span>;
      })}
      {rigs.length === 0 && <span className="workspace-pill">No rigs assigned</span>}
      {fusion}
    </div>
  </div>;
}
