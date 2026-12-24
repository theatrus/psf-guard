import { useState } from 'react';
import { Link } from 'react-router-dom';
import { apiClient } from '../../api/client';
import type { FusedChannelView, FusedSourceView } from '../../api/types';
import StackPreviewInspector from '../stacks/StackPreviewInspector';
import { formatIntegration } from '../stacks/integrationTime';
import { sourceHref, sourceName, sourceText, STATE_LABELS } from './fusionText';

function Source({ source }: { source: FusedSourceView }) {
  const stacks = sourceHref(source, 'stacks');
  const lights = sourceHref(source, 'grid');
  const name = sourceName(source);
  return (
    <li>
      <span>
        {stacks ? <Link to={stacks} title={`Open ${name}'s stacks`}>{name}</Link> : <strong>{name}</strong>}
        <small>{sourceText(source)}</small>
      </span>
      {lights && <Link to={lights} aria-label={`${source.filter} lights of ${name}`}>Lights</Link>}
    </li>
  );
}

/** One filter of a fused project: its fused stack, whether it is up to
 *  date, and the rigs' stacks it comes from. */
export default function FusedStackCard({ channel }: { channel: FusedChannelView }) {
  const [inspecting, setInspecting] = useState(false);
  const { stack } = channel;
  const title = `${channel.target_name}, ${channel.filter}`;
  const fitsUrl = stack ? apiClient.fusedStackFitsUrl(stack.id) : null;
  const total = stack && `${stack.frames} frames · ${formatIntegration(stack.exposure_seconds)}`;
  const sources = stack?.sources ?? channel.sources;
  return (
    <article className="fused-card" aria-label={title}>
      {stack ? (
        <button type="button" className="fused-card-picture" onClick={() => setInspecting(true)} title="Open the stack">
          <img src={apiClient.fusedStackImageUrl(stack.id)} alt={`Fused ${channel.filter} stack of ${channel.target_name}`} loading="lazy" />
        </button>
      ) : (
        <div className="fused-card-picture is-empty">No stack yet</div>
      )}
      <div className="fused-card-body">
        <header>
          <h3>{channel.filter}</h3>
          <span className="fused-state" data-state={channel.state}>{STATE_LABELS[channel.state]}</span>
          {fitsUrl && (
            <a className="fused-download" href={fitsUrl} download aria-label={`Download the linear FITS of ${title}`} title="Download the linear FITS">
              FITS
            </a>
          )}
        </header>
        {stack && <p title={stack.summary}>{total}</p>}
        {channel.changes.map((change) => <p key={change} className="fused-change">{change}</p>)}
        {channel.error && <p className="fusion-error" role="alert">{channel.error}</p>}
        <h4>{stack ? 'Fused from' : 'To fuse'}</h4>
        <ul className="fused-sources">
          {sources.map((source, at) => <Source key={at} source={source} />)}
        </ul>
        {stack?.notes.map((note) => <p key={note} className="fusion-hint">{note}</p>)}
      </div>
      {inspecting && stack && fitsUrl && total && (
        <StackPreviewInspector
          eyebrow="Fused stack"
          title={title}
          label={channel.filter}
          summary={[total, stack.summary]}
          imageUrl={apiClient.fusedStackImageUrl(stack.id, 'original')}
          fitsUrl={fitsUrl}
          imageAlt={`Fused ${channel.filter} stack of ${channel.target_name}`}
          downloads={[{ label: 'Download linear FITS', href: fitsUrl }]}
          onClose={() => setInspecting(false)}
        />
      )}
    </article>
  );
}
