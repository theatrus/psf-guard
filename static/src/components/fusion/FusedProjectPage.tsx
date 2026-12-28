import { useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Link, Navigate, useNavigate, useSearchParams } from 'react-router-dom';
import { apiClient } from '../../api/client';
import type { FusedMemberView, FusedProjectView } from '../../api/types';
import { useAccess } from '../../auth/access';
import { httpStatus } from '../../utils/httpStatus';
import Dialog from '../shared/Dialog';
import StackColorPreviewPanel from '../stacks/StackColorPreviewPanel';
import StudioDocuments from '../stacks/StudioDocuments';
import FinishedPictures from '../finishedPictures/FinishedPictures';
import FusedProjectDialog from './FusedProjectDialog';
import FusedStackCard from './FusedStackCard';
import { fusedProjectHref, fusedProjectKey, fusedProjectsKey, FUSION_DB, refreshFusion } from './fusionKeys';
import { jobText } from './fusionText';
import './fusion.css';

const WORKING_MS = 2_000;
const IDLE_MS = 30_000;

function Rig({ rig }: { rig: FusedMemberView }) {
  const { member, project_id: projectId } = rig;
  const name = `${member.catalog_name}: ${member.project_name}`;
  return (
    <li>
      {projectId !== undefined
        ? <Link to={`/stacks?${new URLSearchParams({ db: member.catalog, project: String(projectId) })}`}>{name}</Link>
        : <span>{name}</span>}
      {rig.problem && <small className="fusion-error">{rig.problem}</small>}
    </li>
  );
}

/** The stacks, under a heading for each target when there are several. */
function Stacks({ view }: { view: FusedProjectView }) {
  if (view.channels.length === 0) {
    return <p className="fusion-hint">The rigs have no stacks to fuse yet. Build them on each rig&apos;s Stacks page first.</p>;
  }
  const targets = [...new Set(view.channels.map((channel) => channel.target))];
  return targets.map((target) => {
    const channels = view.channels.filter((channel) => channel.target === target);
    return (
      <section key={target ?? 'all'} aria-label={channels[0].target_name}>
        {targets.length > 1 && <h2>{channels[0].target_name}</h2>}
        <div className="fused-grid">
          {channels.map((channel) => <FusedStackCard key={channel.filter} channel={channel} />)}
        </div>
      </section>
    );
  });
}

/** The project's PSF Studio pictures stay on the server when it is deleted,
 *  where no page lists them. */
function PicturesLeft({ project }: { project: number }) {
  const pictures = useQuery({
    queryKey: ['studioDocuments', FUSION_DB, project],
    queryFn: () => apiClient.getStudioDocuments(FUSION_DB, project),
  });
  const count = pictures.data?.length ?? 0;
  if (count === 0) return null;
  return (
    <p>
      Its {count === 1 ? 'PSF Studio picture stays' : `${count} PSF Studio pictures stay`} on the server, but
      PSF Guard no longer lists {count === 1 ? 'it' : 'them'}. Export or delete {count === 1 ? 'it' : 'them'} first if you want to.
    </p>
  );
}

/** No rig's newer stack makes a color picture out of date here: a changed
 *  fused stack does, which the server knows. */
const NONE_OUTDATED: ReadonlySet<string> = new Set();

/** The project's color previews and PSF Studio pictures, made of its fused
 *  stacks as a rig's project's are made of its own. */
function Pictures({ view }: { view: FusedProjectView }) {
  const { canCompute, canWrite } = useAccess();
  const { project } = view;
  const stacks = view.channels.flatMap((channel) => channel.stack?.id ?? []);
  return (
    <div className="fused-pictures">
      <StudioDocuments
        dbId={FUSION_DB}
        projectId={project.number}
        canWrite={canWrite}
        targets={project.targets.map((target) => ({ id: target.number, name: target.name }))}
      />
      <FinishedPictures dbId={FUSION_DB} projectId={project.number} />
      <StackColorPreviewPanel
        dbId={FUSION_DB}
        projectId={project.number}
        sourceRevision={stacks.join(',')}
        channelBuildRunning={!!view.job}
        outdatedSourceKeys={NONE_OUTDATED}
        canCompute={canCompute}
      />
    </div>
  );
}

function NotFound() {
  return (
    <div className="fused-page">
      <h1>Fused project not found</h1>
      <p className="fusion-hint">It may have been deleted. <Link to="/">Open the Library</Link> to see the fused projects.</p>
    </div>
  );
}

/** Opens the page of the fused project a link identifies by its number. */
function ByNumber({ number }: { number: number }) {
  const projects = useQuery({ queryKey: fusedProjectsKey, queryFn: () => apiClient.getFusedProjects() });
  if (projects.error) {
    return <div className="fused-page"><p className="fusion-error" role="alert">{projects.error.message}</p></div>;
  }
  if (!projects.data) return <div className="loading">Loading the fused project...</div>;
  const found = projects.data.find(({ project }) => project.number === number);
  return found ? <Navigate replace to={fusedProjectHref(found.project.id)} /> : <NotFound />;
}

/** Projects of several databases as one: the fused stack of each filter,
 *  the rigs' stacks it comes from, and the pictures made of them. */
export default function FusedProjectPage() {
  const [params] = useSearchParams();
  const id = params.get('id');
  const number = Number(params.get('project'));
  return !id && number > 0 ? <ByNumber number={number} /> : <ProjectPage key={id} id={id} />;
}

function ProjectPage({ id }: { id: string | null }) {
  const client = useQueryClient();
  const navigate = useNavigate();
  const { canWrite } = useAccess();
  const [dialog, setDialog] = useState<'edit' | 'delete' | null>(null);
  const query = useQuery({
    queryKey: fusedProjectKey(id ?? ''),
    queryFn: () => apiClient.getFusedProject(id!),
    enabled: !!id,
    refetchInterval: ({ state }) => (state.data?.job ? WORKING_MS : IDLE_MS),
    retry: (failures, error) => httpStatus(error) !== 404 && failures < 2,
  });
  const run = useMutation({
    mutationFn: (action: 'fuse' | 'stop') => (action === 'fuse' ? apiClient.fuseProject(id!) : apiClient.stopFusing(id!)),
    onSettled: () => refreshFusion(client),
  });
  const remove = useMutation({
    mutationFn: () => apiClient.deleteFusedProject(id!),
    onSuccess: () => {
      client.removeQueries({ queryKey: fusedProjectKey(id!) });
      void navigate('/');
      void refreshFusion(client);
    },
  });

  if (!id || httpStatus(query.error) === 404) return <NotFound />;
  const view = query.data;
  if (!view) {
    return query.error
      ? <div className="fused-page"><p className="fusion-error" role="alert">{query.error.message}</p></div>
      : <div className="loading">Loading the fused project...</div>;
  }
  const { project, job } = view;
  const waiting = view.channels.some((channel) => channel.state === 'new' || channel.state === 'out_of_date');
  const missing = view.members.some((rig) => rig.problem);
  const failure = run.error?.message ?? view.error;

  return (
    <>
    <div className="fused-page">
      <header className="fused-header">
        <div>
          <p className="fused-eyebrow">{project.mosaic ? 'Fused mosaic' : 'Fused project'}</p>
          <h1>{project.name}</h1>
          <ul className="fused-rigs" aria-label="Rigs">
            {view.members.map((rig) => <Rig key={`${rig.member.catalog}:${rig.member.project}`} rig={rig} />)}
          </ul>
        </div>
        {canWrite && (
          <div className="fused-actions">
            {job ? (
              <button type="button" className="header-button" disabled={job.stopping || run.isPending} onClick={() => run.mutate('stop')}>
                {job.stopping ? 'Stopping…' : 'Stop'}
              </button>
            ) : (
              <button
                type="button"
                className="action-button accept"
                disabled={!waiting || run.isPending}
                title={waiting ? undefined : missing ? 'A rig cannot be read now' : 'Every fused stack is up to date'}
                onClick={() => run.mutate('fuse')}
              >
                Fuse
              </button>
            )}
            <button type="button" className="header-button" onClick={() => setDialog('edit')}>Edit</button>
            <button type="button" className="header-button" onClick={() => setDialog('delete')}>Delete</button>
          </div>
        )}
      </header>
      {job && <p className="fused-job" role="status">{jobText(job)}</p>}
      {!job && failure && <p className="fusion-error" role="alert">{failure}</p>}
      <Stacks view={view} />
      {dialog === 'edit' && <FusedProjectDialog of={{ fused: view }} onClose={() => setDialog(null)} />}
      <Dialog
        open={dialog === 'delete'}
        title="Delete fused project"
        onClose={() => { if (!remove.isPending) setDialog(null); }}
        footer={(
          <>
            <button type="button" className="header-button" disabled={remove.isPending} onClick={() => setDialog(null)}>Cancel</button>
            <button type="button" className="action-button reject" disabled={remove.isPending} onClick={() => remove.mutate()}>
              {remove.isPending ? 'Deleting…' : 'Delete'}
            </button>
          </>
        )}
      >
        <p>PSF Guard deletes <strong>{project.name}</strong>, its fused stacks and their color previews. The rigs&apos; projects, frames and stacks are kept.</p>
        {dialog === 'delete' && <PicturesLeft project={project.number} />}
        {remove.error && <p className="fusion-error" role="alert">{remove.error.message}</p>}
      </Dialog>
    </div>
    <Pictures view={view} />
    </>
  );
}
