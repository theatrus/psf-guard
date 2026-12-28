import { useMemo, useRef, useState, type KeyboardEvent, type PointerEvent } from 'react';
import { useMutation, useQueries, useQueryClient } from '@tanstack/react-query';
import { apiClient } from '../../api/client';
import { withServerUrl } from '../../api/http';
import type { FinishedPictureView, SkyTarget } from '../../api/types';
import { footprintOutline, type LonLat } from '../../utils/skyProjection';
import Dialog from '../shared/Dialog';
import { matrixOf, onMap, outlinePath, pictureParts, previewCorners, type MapPoint } from '../sky/skyImages';
import { refreshFinishedPictures } from './pictureQueries';
import { placementOf, skyToTan, tanToSky, wcsOf, type Placement } from './placement';

const VIEW = 1000;
/** Sky shown around the fields and the picture, as a share of their size. */
const ROOM = 1.5;

interface Field {
  target: SkyTarget;
  outline: LonLat[];
}

const fieldOf = (target: SkyTarget): Field[] =>
  target.ra_deg != null && target.dec_deg != null && target.footprint
    ? [{ target, outline: footprintOutline(target.ra_deg, target.dec_deg, target.footprint, 1) }]
    : [];

/** The middle of the fields and how far they reach from it, in degrees. */
function around(places: LonLat[]): { center: LonLat; reach: number } | null {
  if (places.length === 0) return null;
  const first = places[0];
  const points = places.flatMap((place) => {
    const point = skyToTan(first, place);
    return point ? [point] : [];
  });
  const middle = (axis: 0 | 1) => {
    const values = points.map((point) => point[axis]);
    return (Math.min(...values) + Math.max(...values)) / 2;
  };
  const center = tanToSky(first, middle(0), middle(1));
  const reach = Math.max(...places.map((place) => Math.hypot(...(skyToTan(center, place) ?? [0, 0]))));
  return { center, reach };
}

/**
 * Puts a finished picture on the sky by hand, against the fields and the
 * stacks of its project.
 */
export default function PlacePictureDialog({ picture, onClose }: { picture: FinishedPictureView; onClose: () => void }) {
  const catalogs = [...new Set(picture.projects.map((project) => project.catalog))];
  const coverage = useQueries({
    queries: catalogs.map((catalog) => ({
      queryKey: ['db', catalog, 'sky-coverage'],
      queryFn: () => apiClient.getSkyCoverage(catalog),
    })),
  });
  const loading = coverage.some((query) => query.isLoading);
  const failed = coverage.find((query) => query.error)?.error;
  const fields = coverage.flatMap((query, index) => (query.data?.targets ?? [])
    .filter((target) => picture.projects.some(
      (project) => project.catalog === catalogs[index] && project.project_id === target.project_id))
    .flatMap(fieldOf));
  const image = picture.image;
  const ready = !loading && !!image;
  return (
    <Dialog open title={`Place ${picture.name}`} onClose={onClose} className="place-picture-dialog">
      {!ready ? <p>Reading the project&apos;s fields…</p> : (
        <PlaceForm picture={picture} image={image} fields={fields} problem={failed?.message} onClose={onClose} />
      )}
    </Dialog>
  );
}

function PlaceForm({ picture, image, fields, problem, onClose }: {
  picture: FinishedPictureView;
  image: NonNullable<FinishedPictureView['image']>;
  fields: Field[];
  problem?: string;
  onClose: () => void;
}) {
  const client = useQueryClient();
  // The place to start from is read once: this form is made when the
  // fields are there.
  const [start] = useState(() => {
    const known = picture.place && placementOf(picture.place.wcs, image);
    const sky = around(fields.flatMap((field) => field.outline)) ?? (known && { center: [known.ra, known.dec] as LonLat, reach: 0 });
    if (!sky) return null;
    const place: Placement = known
      ?? { ra: sky.center[0], dec: sky.center[1], width: Math.max(0.05, sky.reach * 1.4), turn: 0, mirrored: false };
    const away = Math.hypot(...(skyToTan(sky.center, [place.ra, place.dec]) ?? [0, 0]));
    // A picture placed far from its project is shown where it is.
    const center = away > 10 * Math.max(sky.reach, 0.5) ? ([place.ra, place.dec] as LonLat) : sky.center;
    const half = Math.max(center === sky.center ? sky.reach : 0, (center === sky.center ? away : 0) + place.width / 2);
    return { place, center, span: 2 * ROOM * half };
  });
  const [place, setPlace] = useState(start?.place);
  const [opacity, setOpacity] = useState(60);
  const [zoom, setZoom] = useState(1);
  const drag = useRef<{ x: number; y: number; at: [number, number] } | null>(null);
  const save = useMutation({
    mutationFn: (to: Placement) => apiClient.placeFinishedPicture(picture.id, {
      wcs: wcsOf(to, image),
      width: image.width,
      height: image.height,
    }),
    onSuccess: () => {
      void refreshFinishedPictures(client);
      onClose();
    },
  });

  const span = (start?.span ?? 1) / zoom;
  const center = start?.center;
  const toMap = useMemo(() => (at: LonLat): MapPoint | null => {
    const point = center && skyToTan(center, at);
    // East is to the left, as on the sky.
    return point ? { x: VIEW / 2 - (point[0] / span) * VIEW, y: VIEW / 2 - (point[1] / span) * VIEW } : null;
  }, [center, span]);

  if (!start || !place || !center) {
    return (
      <p className="fusion-error" role="alert">
        {problem ?? "None of this project's targets has a position and a field size, so there is nothing to place the picture against."}
      </p>
    );
  }

  const change = (patch: Partial<Placement>) => setPlace({ ...place, ...patch });
  const middle = () => skyToTan(center, [place.ra, place.dec]) ?? ([0, 0] as [number, number]);
  const moveTo = (east: number, north: number) => {
    const [ra, dec] = tanToSky(center, east, north);
    change({ ra, dec });
  };
  const onPointerDown = (event: PointerEvent<SVGSVGElement>) => {
    if (event.button !== 0) return;
    event.currentTarget.setPointerCapture(event.pointerId);
    drag.current = { x: event.clientX, y: event.clientY, at: middle() };
  };
  const onPointerMove = (event: PointerEvent<SVGSVGElement>) => {
    const from = drag.current;
    if (!from) return;
    const degrees = span / event.currentTarget.getBoundingClientRect().width;
    moveTo(from.at[0] - (event.clientX - from.x) * degrees, from.at[1] - (event.clientY - from.y) * degrees);
  };
  const onKeyDown = (event: KeyboardEvent) => {
    const step = span / (event.shiftKey ? 20 : 200);
    const by: Record<string, [number, number]> = {
      ArrowLeft: [step, 0], ArrowRight: [-step, 0], ArrowUp: [0, step], ArrowDown: [0, -step],
    };
    const move = by[event.key];
    if (!move) return;
    event.preventDefault();
    const [east, north] = middle();
    moveTo(east + move[0], north + move[1]);
  };
  const parts = pictureParts(wcsOf(place, image), image.width, image.height, toMap, Infinity) ?? [];
  const valid = Number.isFinite(place.width) && place.width > 0 && place.width <= 120 && Number.isFinite(place.turn);

  return (
    <form onSubmit={(event) => { event.preventDefault(); if (valid) save.mutate(place); }}>
      <p className="place-picture-hint">
        Drag the picture onto its stacks, or move it with the arrow keys. North is up and east is left.
      </p>
      <svg
        className="place-picture-map"
        viewBox={`0 0 ${VIEW} ${VIEW}`}
        tabIndex={0}
        role="application"
        aria-label="The picture over the project's fields"
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={() => { drag.current = null; }}
        onPointerCancel={() => { drag.current = null; }}
        onKeyDown={onKeyDown}
      >
        {fields.map(({ target }) => {
          const corners = previewCorners(target);
          const points = corners && onMap(corners, toMap, Infinity);
          const matrix = target.preview && points
            && matrixOf(points, { left: 0, top: 0, right: target.preview.width, bottom: target.preview.height });
          return matrix && (
            <image
              key={target.id}
              href={target.preview!.url}
              width={target.preview!.width}
              height={target.preview!.height}
              preserveAspectRatio="none"
              transform={matrix}
            />
          );
        })}
        {fields.map(({ target, outline }, index) => {
          const points = onMap(outline, toMap, Infinity);
          return points && <path key={index} className="place-picture-field" d={outlinePath(points)}><title>{target.name}</title></path>;
        })}
        <defs>
          <image id="place-picture-image" href={withServerUrl(image.url)} width={image.width} height={image.height} preserveAspectRatio="none" />
          {parts.map((part, index) => (
            <clipPath key={index} id={`place-picture-${index}`}><path d={outlinePath(part.points)} /></clipPath>
          ))}
        </defs>
        <g className="place-picture-image" style={{ opacity: opacity / 100 }}>
          {parts.map((part, index) => (
            <g key={index} clipPath={`url(#place-picture-${index})`}><use href="#place-picture-image" transform={part.matrix} /></g>
          ))}
        </g>
      </svg>
      <div className="place-picture-controls">
        <Setting label="Width" unit="°" value={place.width} step={0.01} min={0.01} max={120} onChange={(width) => change({ width })} />
        <Setting label="Turn clockwise" unit="°" value={place.turn} step={0.1} min={-360} max={360} onChange={(turn) => change({ turn })} />
        <label className="place-picture-check">
          <input type="checkbox" checked={place.mirrored} onChange={(event) => change({ mirrored: event.target.checked })} />
          Mirrored
        </label>
        <label>
          Picture opacity
          <input type="range" min={10} max={100} value={opacity} onChange={(event) => setOpacity(Number(event.target.value))} />
        </label>
        <label>
          Map zoom
          <input type="range" min={0} max={4} step={0.1} value={Math.log2(zoom)} onChange={(event) => setZoom(2 ** Number(event.target.value))} />
        </label>
      </div>
      {save.error && <p className="fusion-error" role="alert">{save.error.message}</p>}
      <div className="place-picture-actions">
        <button type="button" className="header-button" onClick={onClose}>Cancel</button>
        <button type="submit" className="action-button accept" disabled={!valid || save.isPending}>
          {save.isPending ? 'Saving…' : 'Save place'}
        </button>
      </div>
    </form>
  );
}

/** A number a person types or steps. What is typed stays as typed until it
 *  is changed from outside. */
function Setting({ label, unit, value, step, min, max, onChange }: {
  label: string;
  unit: string;
  value: number;
  step: number;
  min: number;
  max: number;
  onChange: (value: number) => void;
}) {
  const digits = String(step).split('.')[1]?.length ?? 0;
  const [text, setText] = useState<string | null>(null);
  return (
    <label>
      {label}
      <span className="place-picture-number">
        <input
          type="number"
          step={step}
          min={min}
          max={max}
          value={text ?? value.toFixed(digits)}
          onChange={(event) => {
            setText(event.target.value);
            const next = event.target.valueAsNumber;
            if (Number.isFinite(next) && next >= min && next <= max) onChange(next);
          }}
          onBlur={() => setText(null)}
        />
        {unit}
      </span>
    </label>
  );
}
