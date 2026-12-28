import { useRef, useState } from 'react';
import { useMutation, useQueryClient } from '@tanstack/react-query';
import { useNavigate } from 'react-router-dom';
import { apiClient } from '../../api/client';
import { withServerUrl } from '../../api/http';
import type { FinishedPictureView } from '../../api/types';
import { useAccess } from '../../auth/access';
import { rememberSkyView, recallSkyView } from '../sky/skyViewMemory';
import { useStudioDocuments } from '../stacks/studioDocumentsQuery';
import { toFrame } from '../../utils/skyProjection';
import PlacePictureDialog from './PlacePictureDialog';
import { PICTURE_FILES, picturesOfProject, placeText, refreshFinishedPictures, useFinishedPictures } from './pictureQueries';
import { placementOf } from './placement';
import './pictures.css';

/** Turns the Sky to a picture, close enough to see it, without the choices
 *  that could hide it. */
function lookAt(picture: FinishedPictureView) {
  if (!picture.place || !picture.image) return;
  const { ra, dec, width } = placementOf(picture.place.wcs, picture.image);
  const longest = width * Math.max(1, picture.image.height / picture.image.width);
  const [centerLon, centerLat] = toFrame(ra, dec, recallSkyView().frame ?? 'equatorial');
  rememberSkyView({
    centerLon,
    centerLat,
    // About half the map's height.
    zoom: Math.min(60, Math.max(4, 100 / longest)),
    showPictures: true,
    acceptedOnly: false,
    hiddenRigs: [],
    hiddenFilters: [],
    fromNight: null,
    asOfNight: null,
  });
}

/**
 * The finished pictures of a project: processed pictures that the Sky shows
 * over the project's stacks. A person can add, replace, place, rename and
 * remove them.
 */
export default function FinishedPictures({ dbId, projectId }: { dbId: string; projectId: number }) {
  const client = useQueryClient();
  const { canWrite } = useAccess();
  const query = useFinishedPictures();
  const chooser = useRef<HTMLInputElement>(null);
  const [percent, setPercent] = useState<number | null>(null);
  const add = useMutation({
    mutationFn: (file: File) => apiClient.addFinishedPicture({ catalog: dbId, project_id: projectId }, file, setPercent),
    onSettled: () => {
      setPercent(null);
      return refreshFinishedPictures(client);
    },
  });
  const pictures = picturesOfProject(query.data, dbId, projectId);
  if (!canWrite && pictures.length === 0) return null;
  return (
    <section className="finished-pictures" aria-labelledby="finished-pictures-title">
      <div className="finished-pictures-heading">
        <div>
          <h3 id="finished-pictures-title">Finished pictures</h3>
          <p>The Sky shows a finished picture over this project&apos;s stacks.</p>
        </div>
        {canWrite && (
          <>
            <button
              type="button"
              className="stack-preview-card-action"
              disabled={add.isPending}
              title="A JPEG, PNG or TIFF file"
              onClick={() => chooser.current?.click()}
            >
              {add.isPending ? `Adding…${percent === null ? '' : ` ${percent}%`}` : 'Add picture'}
            </button>
            <PictureFileInput ref={chooser} label="Picture file to add" onChoose={(file) => add.mutate(file)} />
          </>
        )}
      </div>
      {(add.error ?? query.error) && <p className="status-message error" role="alert">{(add.error ?? query.error)!.message}</p>}
      {pictures.length > 0 && (
        <ul>
          {pictures.map((picture) => <PictureRow key={picture.id} picture={picture} canWrite={canWrite} />)}
        </ul>
      )}
    </section>
  );
}

function PictureFileInput({ ref, label, onChoose }: {
  ref: React.Ref<HTMLInputElement>;
  label: string;
  onChoose: (file: File) => void;
}) {
  return (
    <input
      ref={ref}
      type="file"
      hidden
      accept={PICTURE_FILES}
      aria-label={label}
      onChange={(event) => {
        const file = event.target.files?.[0];
        // The same file can be chosen again after an error.
        event.target.value = '';
        if (file) onChoose(file);
      }}
    />
  );
}

function PictureRow({ picture, canWrite }: { picture: FinishedPictureView; canWrite: boolean }) {
  const client = useQueryClient();
  const navigate = useNavigate();
  const chooser = useRef<HTMLInputElement>(null);
  const [placing, setPlacing] = useState(false);
  const [name, setName] = useState<string | null>(null);
  const [percent, setPercent] = useState<number | null>(null);
  const onSettled = () => refreshFinishedPictures(client);
  const run = useMutation({ mutationFn: (work: () => Promise<unknown>) => work(), onSettled });
  const replace = useMutation({
    mutationFn: (file: File) => apiClient.replaceFinishedPicture(picture.id, file, setPercent),
    onSettled: () => {
      setPercent(null);
      return onSettled();
    },
  });
  const { image, place, job, studio } = picture;
  const documents = useStudioDocuments(picture.catalog, picture.project_id, !!studio);
  const newest = documents.data?.find((document) => document.id === studio?.document_id)?.revision;
  const placed = place?.placed;
  const busy = run.isPending || replace.isPending;
  const error = run.error ?? replace.error;
  const remove = () => {
    const question = `Remove the finished picture “${picture.name}”? PSF Guard deletes its copy of the file. This cannot be undone.`
      + (studio ? ' The PSF Studio picture stays.' : '');
    if (window.confirm(question)) run.mutate(() => apiClient.removeFinishedPicture(picture.id));
  };
  return (
    <li className="finished-picture">
      {image
        ? <img src={withServerUrl(image.url)} alt="" loading="lazy" />
        : <div className="finished-picture-empty" aria-hidden="true" />}
      <div className="finished-picture-main">
        {name === null ? <strong>{picture.name}</strong> : (
          <form
            onSubmit={(event) => {
              event.preventDefault();
              if (!name.trim()) return;
              run.mutate(() => apiClient.renameFinishedPicture(picture.id, name.trim()), { onSuccess: () => setName(null) });
            }}
          >
            <label>
              Name{' '}
              <input value={name} maxLength={120} autoFocus onChange={(event) => setName(event.target.value)} />
            </label>
            <button type="submit" className="save-button" disabled={busy || !name.trim()}>Rename</button>
            <button type="button" className="cancel-button" onClick={() => setName(null)}>Cancel</button>
          </form>
        )}
        <span className="muted">
          {studio ? 'From PSF Studio, added' : 'Added'} by {picture.added_by} on{' '}
          {new Date(picture.added_at * 1000).toLocaleDateString(undefined, { dateStyle: 'medium' })}
          {image && `, ${image.full_width} × ${image.full_height} pixels`}
        </span>
        {replace.isPending
          ? <span role="status">Replacing…{percent !== null && ` ${percent}%`}</span>
          : job
            ? <span role="status">{job.stopping ? 'Stopping' : job.doing}…</span>
            : <span className="muted">{placeText(picture)}</span>}
        {!job && placed?.by === 'stars' && placed.away_deg !== undefined && (
          <span className="finished-picture-note">
            Its place is {placed.away_deg.toFixed(1)}° from this project&apos;s nearest target. Check that it is a picture of this project.
          </span>
        )}
        {!job && picture.problem && <span className="finished-picture-note">{picture.problem}</span>}
        {!job && studio?.revision !== undefined && newest !== undefined && newest > studio.revision && (
          <span className="finished-picture-note">
            This is a copy of revision {studio.revision}. Revision {newest} is newer.
            {canWrite && ' Click Update to copy it.'}
          </span>
        )}
        {studio && studio.left_out.length > 0 && (
          <span className="finished-picture-note">Not drawn on the server: {studio.left_out.join(', ')}</span>
        )}
        {error && <span className="status-message error" role="alert">{error.message}</span>}
      </div>
      <div className="finished-picture-actions">
        {place && image && (
          <button type="button" className="stack-preview-card-action" onClick={() => { lookAt(picture); void navigate('/sky'); }}>
            Show on Sky
          </button>
        )}
        {picture.file && <a className="stack-preview-card-action" href={withServerUrl(picture.file.url)} download={picture.file.name}>Download</a>}
        {canWrite && job && (
          <button
            type="button"
            className="stack-preview-card-action"
            disabled={busy || job.stopping}
            onClick={() => run.mutate(() => apiClient.stopFinishedPicture(picture.id))}
          >
            Stop
          </button>
        )}
        {canWrite && !job && (
          <>
            {image && (
              <button type="button" className="stack-preview-card-action" disabled={busy} onClick={() => setPlacing(true)}>
                {place ? 'Adjust place' : 'Place by hand'}
              </button>
            )}
            {placed?.by !== 'stars' && (
              <button
                type="button"
                className="stack-preview-card-action"
                disabled={busy}
                title="Match the picture's stars to the star catalog"
                onClick={() => run.mutate(() => apiClient.solveFinishedPicture(picture.id))}
              >
                Place by stars
              </button>
            )}
            {studio && (
              <button
                type="button"
                className="stack-preview-card-action"
                disabled={busy}
                title="Copy the newest revision from PSF Studio"
                onClick={() => run.mutate(() => apiClient.addStudioFinishedPicture({
                  catalog: picture.catalog,
                  project_id: picture.project_id,
                  document_id: studio.document_id,
                  replaces: picture.id,
                }))}
              >
                Update
              </button>
            )}
            <button type="button" className="stack-preview-card-action" disabled={busy} title="Choose another file" onClick={() => chooser.current?.click()}>
              Replace
            </button>
            <PictureFileInput ref={chooser} label={`File to replace ${picture.name} with`} onChoose={(file) => replace.mutate(file)} />
            <button type="button" className="stack-preview-card-action" disabled={busy} onClick={() => setName(picture.name)}>Rename</button>
          </>
        )}
        {canWrite && (
          <button type="button" className="stack-preview-card-action remove-button" disabled={busy} onClick={remove}>Remove</button>
        )}
      </div>
      {placing && <PlacePictureDialog picture={picture} onClose={() => setPlacing(false)} />}
    </li>
  );
}
