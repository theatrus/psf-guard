import { useEffect, useMemo, useRef, useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { apiClient } from '../../api/client';
import type { StackMaps } from '../../api/types';
import { shadeMap, type ShadedMap } from './stackMapShade';

interface StackMapsSectionProps {
  dbId: string;
  jobId: string;
  groupIndex: number;
  /** Changes when the stack is rebuilt, so the maps are read again. */
  revision: string;
  /** Names the maps for a screen reader. */
  label: string;
}

/** A count of frames or samples, with the digits that tell values apart. */
function formatCount(value: number) {
  if (value >= 100) return String(Math.round(value));
  if (value >= 0.1 || value === 0) return String(Number(value.toFixed(value >= 10 ? 1 : 2)));
  return String(Number(value.toPrecision(2)));
}

/** What the coverage map's range is, in words. */
function coverageRange(lowest: number, highest: number, frames: number) {
  const [low, high] = [formatCount(lowest), formatCount(highest)];
  if (highest <= 0) return 'No frame reached the stack.';
  if (low !== high) return `${low} to ${high} of ${frames} frames reached each part. White is the most.`;
  return high === String(frames)
    ? `All ${frames} frames reached every part.`
    : `${high} of ${frames} frames reached every part.`;
}

function MapCanvas({ map, label }: { map: ShadedMap; label: string }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    const context = canvas.current?.getContext('2d');
    if (!context) return;
    const image = context.createImageData(map.width, map.height);
    for (let cell = 0; cell < map.values.length; cell += 1) {
      const gray = map.white > 0 ? Math.round(Math.min(1, map.values[cell] / map.white) * 255) : 0;
      image.data[4 * cell] = gray;
      image.data[4 * cell + 1] = gray;
      image.data[4 * cell + 2] = gray;
      image.data[4 * cell + 3] = 255;
    }
    context.putImageData(image, 0, 0);
  }, [map]);
  return <canvas ref={canvas} width={map.width} height={map.height} role="img" aria-label={label} />;
}

function MapsFigures({ maps, label }: { maps: StackMaps; label: string }) {
  const coverage = useMemo(
    () => shadeMap(maps.coverage, maps.width, maps.height, maps.channels),
    [maps]
  );
  // A few star cores reject far more than the sky around them. White at
  // the 99th percentile keeps the rest of the map readable.
  const rejected = useMemo(
    () => (maps.rejected ? shadeMap(maps.rejected, maps.width, maps.height, maps.channels, 0.99) : null),
    [maps]
  );
  const shape = { aspectRatio: `${maps.stack_width} / ${maps.stack_height}` };
  return (
    <div className="stack-maps-figures">
      <figure>
        <div className="stack-maps-frame" style={shape}>
          <MapCanvas map={coverage} label={`${label}: coverage map`} />
        </div>
        <figcaption>
          <strong>Coverage</strong>
          <span>
            {coverageRange(coverage.lowest, coverage.highest, maps.accepted_frames)}
          </span>
        </figcaption>
      </figure>
      {rejected && (
        <figure>
          <div className="stack-maps-frame" style={shape}>
            <MapCanvas map={rejected} label={`${label}: rejected samples map`} />
          </div>
          <figcaption>
            <strong>Rejected samples</strong>
            <span>
              {rejected.highest > 0
                ? `Up to ${formatCount(rejected.highest)} samples left out per pixel. White is ${formatCount(rejected.white)} or more.`
                : 'The stack left out no samples.'}
            </span>
          </figcaption>
        </figure>
      )}
    </div>
  );
}

/**
 * A stack's coverage and rejection maps: how many frames reached each part
 * of the stack, and how many samples the stack left out there. The maps
 * are read when the section is first opened.
 */
export default function StackMapsSection({ dbId, jobId, groupIndex, revision, label }: StackMapsSectionProps) {
  const [open, setOpen] = useState(false);
  const maps = useQuery({
    queryKey: ['db', dbId, 'stack-maps', jobId, groupIndex, revision],
    queryFn: () => apiClient.getStackPreviewMaps(dbId, jobId, groupIndex),
    enabled: open,
    staleTime: Infinity,
  });
  return (
    <details
      className="stack-maps"
      aria-label={`${label} coverage and rejection maps`}
      open={open}
      onToggle={(event) => setOpen(event.currentTarget.open)}
    >
      <summary className="stack-maps-head">
        <strong>Coverage and rejection maps</strong>
      </summary>
      {open && maps.isPending && <p className="stack-maps-note" role="status">Loading the maps…</p>}
      {open && maps.isError && (
        <p className="stack-maps-note" role="alert">
          The maps could not be loaded: {maps.error instanceof Error ? maps.error.message : 'unknown error'}
        </p>
      )}
      {open && maps.isSuccess && maps.data === null && (
        <p className="stack-maps-note">
          PSF Guard has no maps for this stack. Rebuild the stack to get them.
        </p>
      )}
      {open && maps.data && <MapsFigures maps={maps.data} label={label} />}
    </details>
  );
}
