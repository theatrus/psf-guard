import { useMemo, useState } from 'react';
import { FrameQuery, FrameQueryToggle } from '../images/FrameQuery';
import type { useFrameQuery } from '../../hooks/useFrameQuery';
import { useNavigate } from 'react-router-dom';
import type { Image, ProjectMosaic } from '../../api/types';
import ImageCard from '../images/ImageCard';
import { imageDetailPath } from '../../utils/imageDetailRoutes';
import { mosaicLabel } from '../../hooks/useProjectMosaic';
import { useCalibrationMarks } from '../../hooks/useCalibrationMarks';
import { DEFAULT_SIMPLIFY_CARDS, useDisplayPreferences } from '../../hooks/useDisplayPreferences';
import { useImageOrder, useLatestSearchParams } from '../../hooks/useUrlState';
import { useNewFrameIds } from '../../hooks/useNewFrames';
import { useNavigateNow } from '../../hooks/useNavigateNow';
import { mosaicPanelLabel } from '../../utils/mosaicPanelLabel';

interface MosaicSequenceProps {
  dbId: string;
  mosaic: ProjectMosaic;
  images: Image[];
  selection: ReturnType<typeof useFrameQuery>;
  filterName?: string;
}

/** A mosaic's frames in capture order, or newest first, every panel's
 *  interleaved and each card named by its panel. Scoring stays per panel:
 *  each panel's own sequence is one click away. */
export default function MosaicSequence({ dbId, mosaic, images, selection, filterName }: MosaicSequenceProps) {
  const navigate = useNavigate();
  const navigateNow = useNavigateNow();
  // Moves start from the URL as it stands; see useLatestSearchParams.
  const latestParams = useLatestSearchParams();
  const [selectedId, setSelectedId] = useState<number | null>(null);
  const {
    showCalibrationChip,
    sequenceSimplifyCards: simplifyCards = DEFAULT_SIMPLIFY_CARDS,
  } = useDisplayPreferences();
  const calibration = useCalibrationMarks(dbId, mosaic.project_id, showCalibrationChip);
  const { order } = useImageOrder();
  const newImageIds = useNewFrameIds(dbId, images);

  const panelOf = useMemo(
    () => new Map(mosaic.panels.map(panel => [panel.target_id, panel])),
    [mosaic],
  );
  const filters = useMemo(
    () => [...new Set(images.filter(image => panelOf.has(image.target_id)).flatMap(image => image.filter_name ? [image.filter_name] : []))].sort(),
    [images, panelOf],
  );
  const frames = useMemo(
    () => selection.matches
      .filter(image => panelOf.has(image.target_id))
      .sort((a, b) => ((a.acquired_date ?? 0) - (b.acquired_date ?? 0) || a.id - b.id) * (order === 'newest' ? -1 : 1)),
    [selection.matches, panelOf, order],
  );

  const withParams = (change: (params: URLSearchParams) => void) => {
    const params = latestParams();
    change(params);
    navigate(`/sequence?${params}`);
  };
  const openPanel = (targetId: number) => withParams(params => {
    params.set('target', String(targetId));
    params.delete('mosaic');
  });

  return (
    <div className="sequence-view mosaic-sequence">
      <div className="sequence-header">
        <div className="mosaic-sequence-heading">
          <h2>{mosaicLabel(mosaic)}</h2>
          <FrameQueryToggle selection={selection} />
        </div>
        <p className="mosaic-sequence-note">
          Every panel's frames {order === 'newest' ? 'newest first' : 'in capture order'}. Scores come from each panel's sequence.
        </p>
        <div className="mosaic-sequence-controls">
          {filters.length > 1 && (
            <label className="filter-input-group">
              Filter:
              <select
                value={filterName ?? 'all'}
                onChange={event => withParams(params => {
                  params.delete('filterName');
                  if (event.target.value === 'all') params.delete('filter');
                  else params.set('filter', encodeURIComponent(event.target.value));
                })}
              >
                <option value="all">All</option>
                {filters.map(filter => <option key={filter} value={filter}>{filter}</option>)}
              </select>
            </label>
          )}
          <div className="mosaic-sequence-panels" role="group" aria-label="Open a panel's sequence">
            {mosaic.panels.map(panel => (
              <button key={panel.target_id} type="button" className="target-card-btn" title={panel.target_name}
                onClick={() => openPanel(panel.target_id)}>
                <span className="target-card-name">{mosaicPanelLabel(panel)}</span>
                <span className="target-card-count">{panel.target_name}</span>
              </button>
            ))}
          </div>
        </div>
      </div>
      <FrameQuery selection={selection} count={frames.length} />
      {frames.length === 0 && !selection.pending ? (
        <div className="empty-state">{selection.active ? 'No frames match the query.' : 'No frames for this mosaic yet.'}</div>
      ) : (
        <ol className="mosaic-sequence-frames" aria-label={order === 'newest' ? 'Frames, newest first' : 'Frames in capture order'}>
          {frames.map(image => {
            const panel = panelOf.get(image.target_id)!;
            return (
              <li key={image.id} data-image-id={image.id} className="mosaic-sequence-frame card-slot">
                <span className="mosaic-sequence-panel" title={panel.target_name}>{mosaicPanelLabel(panel)}</span>
                <ImageCard
                  dbId={dbId}
                  image={image}
                  calibration={calibration.marks.get(image.id)}
                  onCalibrationClick={(mark) =>
                    navigateNow(imageDetailPath(image.id, latestParams(), 'sequence', mark.codes[0]))}
                  isSelected={image.id === selectedId}
                  isNew={newImageIds.has(image.id)}
                  simplify={simplifyCards}
                  qualityPresentation="compact"
                  lazyPreview
                  onClick={() => setSelectedId(image.id)}
                  onDoubleClick={() => navigateNow(imageDetailPath(image.id, latestParams(), 'sequence'))}
                />
              </li>
            );
          })}
        </ol>
      )}
    </div>
  );
}
