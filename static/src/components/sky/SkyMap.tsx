import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties, type MouseEvent, type PointerEvent } from 'react';
import { Minus, Plus, RotateCcw } from 'lucide-react';
import type { SkyFrame, SkyMode, SkyView } from '../../utils/skyProjection';
import {
  celestialEquatorPoints,
  defaultView,
  eclipticPoints,
  footprintOutline,
  formatDecShort,
  formatRaShort,
  galacticBandQuads,
  galacticEquatorPoints,
  galacticToEquatorial,
  graticule,
  projectedPath,
  projectedPoint,
  toFrame,
  wrap360,
  type LonLat,
  type PathScale,
} from '../../utils/skyProjection';
import { blendFilterColors, filterColor } from '../../utils/filterColors';
import { BRIGHT_STARS, CONSTELLATION_LINES, CONSTELLATION_NAMES } from '../../data/skyBackdrop';
import { withServerUrl } from '../../api/http';
import { formatHours, formatNight, type ShownTarget } from './skyModel';
import { matrixOf, onMap, outlinePath, pictureParts, previewCorners, type ToMap } from './skyImages';
import { dayAdded, showsProjectOf, type PlacedPicture } from './skyPictures';
import type { PlacedRig } from './liveRigs';
import { RIG_LABEL_FONT, boxOf, placeRigLabels } from './rigLabels';
import { inDrawingOrder, overlappingStacks, raiseStack } from './skyStacks';
import './SkyMap.css';

export const MAP_WIDTH = 1000;
export const MAP_HEIGHT = 540;
const AT: PathScale = { cx: MAP_WIDTH / 2, cy: MAP_HEIGHT / 2, scale: 236 };
const MAX_ZOOM = 60;
/** Stack previews are drawn once a field is big enough to show one. */
const STACKS_FROM_ZOOM = 3;

const NO_PICTURES: PlacedPicture[] = [];
const NONE_RAISED: string[] = [];

interface Props {
  targets: ShownTarget[];
  frame: SkyFrame;
  mode: SkyMode;
  showBackdrop: boolean;
  showStacks: boolean;
  /** Finished pictures to draw over the stacks, the topmost last. */
  pictures?: PlacedPicture[];
  /** Keys of the targets whose stacks were put on top, the topmost last. */
  raisedStacks?: string[];
  onRaiseStacks?: (raised: string[]) => void;
  /** Where to start: the zoom and turn remembered from the last visit. */
  initialZoom?: number;
  initialCenter?: { lon: number; lat: number };
  /** Called whenever the zoom or turn changes, so the page can remember it. */
  onViewChange?: (zoom: number, center: { lon: number; lat: number }) => void;
  onOpen: (target: ShownTarget) => void;
  /** Rigs drawn where they point now; those without a place are skipped. */
  rigs?: PlacedRig[];
  /** Turn the sky to put this place in the middle; a new `nonce` asks again. */
  focus?: { ra: number; dec: number; nonce: number } | null;
}

interface View {
  x: number;
  y: number;
  k: number;
}

const HOME: View = { x: 0, y: 0, k: 1 };

function opacityFor(seconds: number, maxSeconds: number): number {
  if (!(maxSeconds > 0)) return 0.6;
  const scaled = Math.log10(1 + seconds / 3600) / Math.log10(1 + maxSeconds / 3600);
  return 0.3 + 0.6 * Math.min(1, Math.max(0, scaled));
}

/** The view at zoom `k`, always centred: the viewer turns the sky to look
 * elsewhere rather than sliding a picture of it. */
function centredView(k: number): View {
  const zoom = Math.min(MAX_ZOOM, Math.max(1, k));
  return { k: zoom, x: (MAP_WIDTH - MAP_WIDTH / zoom) / 2, y: (MAP_HEIGHT - MAP_HEIGHT / zoom) / 2 };
}

/** An image or a part of one wider than this would stretch across the map's seam. */
const WIDEST_IMAGE = MAP_WIDTH / 3;

/** SVG matrix mapping preview pixels onto the map. */
function imageMatrix(corners: LonLat[], width: number, height: number, toMap: ToMap): string | null {
  const points = onMap(corners, toMap, WIDEST_IMAGE);
  return points && matrixOf(points, { left: 0, top: 0, right: width, bottom: height });
}

export default function SkyMap({
  targets,
  frame,
  mode,
  showBackdrop,
  showStacks,
  pictures = NO_PICTURES,
  raisedStacks = NONE_RAISED,
  onRaiseStacks,
  initialZoom,
  initialCenter,
  onViewChange,
  onOpen,
  rigs = [],
  focus = null,
}: Props) {
  const [hovered, setHovered] = useState<ShownTarget | null>(null);
  const [pointer, setPointer] = useState<{ x: number; y: number }>({ x: 0, y: 0 });
  const [view, setView] = useState<View>(() => (initialZoom && initialZoom > 1 ? centredView(initialZoom) : HOME));
  const [center, setCenter] = useState<{ lon: number; lat: number }>(() => {
    if (initialCenter && Number.isFinite(initialCenter.lon) && Number.isFinite(initialCenter.lat)) {
      return { lon: wrap360(initialCenter.lon), lat: Math.max(-90, Math.min(90, initialCenter.lat)) };
    }
    const initial = defaultView(frame, mode);
    return { lon: initial.centerLon, lat: initial.centerLat };
  });
  // The frame and shape this map was made for; a change to either starts
  // the view over, but the first render keeps what was remembered.
  const made = useRef({ frame, mode });
  const wrapper = useRef<HTMLDivElement>(null);
  const svgRef = useRef<SVGSVGElement>(null);
  const drag = useRef<{ x: number; y: number; view: View; center: { lon: number; lat: number }; moved: boolean } | null>(
    null
  );

  const sky: SkyView = useMemo(
    () => ({ frame, mode, centerLon: center.lon, centerLat: center.lat }),
    [frame, mode, center]
  );

  useEffect(() => {
    if (made.current.frame === frame && made.current.mode === mode) return;
    made.current = { frame, mode };
    setView(HOME);
    const initial = defaultView(frame, mode);
    setCenter({ lon: initial.centerLon, lat: initial.centerLat });
  }, [frame, mode]);

  useEffect(() => {
    onViewChange?.(view.k, center);
  }, [view.k, center, onViewChange]);

  // Asked to look at a rig: turn the sky to it and come in close enough to
  // tell it from its neighbours.
  const focusNonce = focus?.nonce;
  useEffect(() => {
    if (!focus) return;
    const [lon, lat] = toFrame(focus.ra, focus.dec, frame);
    setCenter({ lon: wrap360(lon), lat: Math.max(-90, Math.min(90, lat)) });
    setView((current) => centredView(Math.max(current.k, 4)));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [focusNonce]);

  const home = () => {
    setView(HOME);
    const initial = defaultView(frame, mode);
    setCenter({ lon: initial.centerLon, lat: initial.centerLat });
  };

  // React registers wheel listeners passively; zooming must swallow the scroll.
  // Zoom is always about the centre of the view: what the viewer looks at is
  // what the projection is centred on, and a drag turns the sky to bring
  // something else there.
  useEffect(() => {
    const svg = svgRef.current;
    if (!svg) return;
    const onWheel = (event: WheelEvent) => {
      event.preventDefault();
      setView((current) => centredView(current.k * Math.exp(-event.deltaY * 0.0016)));
    };
    svg.addEventListener('wheel', onWheel, { passive: false });
    return () => svg.removeEventListener('wheel', onWheel);
  }, []);

  const zoomBy = (factor: number) => setView((current) => centredView(current.k * factor));

  const onPointerDown = (event: PointerEvent<SVGSVGElement>) => {
    if (event.button !== 0) return;
    drag.current = { x: event.clientX, y: event.clientY, view, center, moved: false };
  };
  const onPointerMove = (event: PointerEvent<SVGSVGElement>) => {
    const start = drag.current;
    if (!start) return;
    const rect = event.currentTarget.getBoundingClientRect();
    const dx = event.clientX - start.x;
    const dy = event.clientY - start.y;
    if (!start.moved && Math.hypot(dx, dy) < 4) return;
    if (!start.moved) {
      // Capture only once this is a drag, so a plain click still reaches
      // the field under the pointer.
      event.currentTarget.setPointerCapture(event.pointerId);
    }
    start.moved = true;
    // A drag turns the sky, in both directions and at every zoom. The globe
    // is seen from outside and the flat map from inside, so the sky under
    // the pointer follows the pointer in both.
    const across = mode === 'globe' ? 200 : 360;
    const down = mode === 'globe' ? 120 : 180;
    setCenter({
      lon: wrap360(start.center.lon + (dx / rect.width) * (across / start.view.k)),
      lat: Math.max(-90, Math.min(90, start.center.lat + (dy / rect.height) * (down / start.view.k))),
    });
  };
  const onPointerUp = (event: PointerEvent<SVGSVGElement>) => {
    if (drag.current && event.currentTarget.hasPointerCapture(event.pointerId)) {
      event.currentTarget.releasePointerCapture(event.pointerId);
    }
    // Leave `moved` for the click that follows, then forget the drag.
    window.setTimeout(() => {
      drag.current = null;
    }, 0);
  };
  const open = (item: ShownTarget) => {
    if (drag.current?.moved) return;
    onOpen(item);
  };

  const scenery = useMemo(() => {
    const { frame, centerLon } = sky;
    const inFrame = (line: LonLat[]) => (frame === 'galactic' ? line.map(([l, b]) => galacticToEquatorial(l, b)) : line);
    const grid = graticule(centerLon);
    const meridians = grid.meridians.map((line) => projectedPath(inFrame(line), sky, AT));
    const parallels = grid.parallels.map((line) => projectedPath(inFrame(line), sky, AT));
    const band = galacticBandQuads(12).map((quad) => projectedPath(quad, sky, AT, true)).filter((path) => path && !path.includes('M', 1));
    const core = galacticBandQuads(5).map((quad) => projectedPath(quad, sky, AT, true)).filter((path) => path && !path.includes('M', 1));
    const ecliptic = projectedPath(eclipticPoints(), sky, AT);
    const otherEquator =
      frame === 'galactic' ? projectedPath(celestialEquatorPoints(), sky, AT) : projectedPath(galacticEquatorPoints(), sky, AT);
    const lonLabels: Array<{ x: number; y: number; text: string }> = [];
    for (let lon = 0; lon < 360; lon += 30) {
      if (sky.mode === 'aitoff' && Math.abs(wrap360(lon - centerLon) - 180) < 1) continue;
      const icrs = frame === 'galactic' ? galacticToEquatorial(lon, 0) : ([lon, 0] as LonLat);
      const at = projectedPoint(icrs[0], icrs[1], sky, AT);
      if (!at.visible) continue;
      lonLabels.push({ x: at.x, y: at.y, text: frame === 'galactic' ? `${lon}°` : `${lon / 15}h` });
    }
    const latLabels: Array<{ x: number; y: number; text: string }> = [];
    for (const lat of [-60, -30, 30, 60]) {
      const icrs = frame === 'galactic' ? galacticToEquatorial(centerLon, lat) : ([centerLon, lat] as LonLat);
      const at = projectedPoint(icrs[0], icrs[1], sky, AT);
      if (!at.visible) continue;
      latLabels.push({ x: at.x, y: at.y, text: `${lat > 0 ? '+' : '−'}${Math.abs(lat)}°` });
    }
    const constellations = Object.values(CONSTELLATION_LINES).map((figure) =>
      figure.map((polyline) => projectedPath(polyline, sky, AT)).join('')
    );
    const names = Object.entries(CONSTELLATION_NAMES)
      .map(([id, [name, ra, dec]]) => ({ id, name, ...projectedPoint(ra, dec, sky, AT) }))
      .filter((label) => label.visible);
    const stars = BRIGHT_STARS.map(([ra, dec, mag]) => ({ ...projectedPoint(ra, dec, sky, AT), mag })).filter(
      (star) => star.visible
    );
    return { meridians, parallels, band, core, ecliptic, otherEquator, lonLabels, latLabels, constellations, names, stars };
  }, [sky]);

  const maxSeconds = useMemo(() => targets.reduce((max, item) => Math.max(max, item.seconds), 0), [targets]);

  const toMap = useCallback<ToMap>(
    ([ra, dec]) => {
      const at = projectedPoint(ra, dec, sky, AT);
      return at.visible ? at : null;
    },
    [sky]
  );

  const drawn = useMemo(
    () =>
      targets
        .filter((item) => item.target.ra_deg != null && item.target.dec_deg != null)
        .map((item) => {
          const ra = item.target.ra_deg as number;
          const dec = item.target.dec_deg as number;
          const fill = blendFilterColors(item.byFilter.map(({ filter, seconds }) => ({ filter, weight: seconds })));
          const opacity = opacityFor(item.seconds, maxSeconds);
          const at = projectedPoint(ra, dec, sky, AT);
          if (!at.visible) return null;
          if (item.target.footprint) {
            const outline = footprintOutline(ra, dec, item.target.footprint);
            const path = projectedPath(outline, sky, AT, true);
            if (!path) return null;
            const corners = previewCorners(item.target);
            const matrix =
              corners && item.target.preview
                ? imageMatrix(corners, item.target.preview.width, item.target.preview.height, toMap)
                : null;
            const points = onMap(outline, toMap, WIDEST_IMAGE) ?? [];
            return { item, kind: 'field' as const, path, fill, opacity, at, matrix, outline: points, box: boxOf(points) };
          }
          return { item, kind: 'point' as const, path: '', fill, opacity, at, matrix: null, outline: [], box: null };
        })
        .filter((entry) => entry !== null),
    [targets, sky, toMap, maxSeconds]
  );

  const ordered = useMemo(() => inDrawingOrder(drawn, raisedStacks), [drawn, raisedStacks]);

  const placedPictures = useMemo(
    () =>
      pictures.flatMap((picture) => {
        const { width, height } = picture.image;
        const parts = pictureParts(picture.place.wcs, width, height, toMap, WIDEST_IMAGE);
        if (!parts) return [];
        const box = boxOf(parts.flatMap((part) => part.points));
        return box ? [{ picture, parts, box }] : [];
      }),
    [pictures, toMap]
  );

  const placedRigs = useMemo(
    () =>
      rigs
        .filter((rig) => rig.ra !== null && rig.dec !== null)
        .map((rig) => ({
          rig,
          at: projectedPoint(rig.ra as number, rig.dec as number, sky, AT),
          text: `${rig.name}${rig.source === 'target' ? ' · at target' : ''}${rig.staleReason ? ` (${rig.staleReason})` : ''}`,
        }))
        .filter((entry) => entry.at.visible),
    [rigs, sky]
  );

  // Which fields are inside the current view, for lazy stack previews.
  const visibleWidth = MAP_WIDTH / view.k;
  const visibleHeight = MAP_HEIGHT / view.k;
  const inView = (at: { x: number; y: number }) =>
    at.x >= view.x - visibleWidth * 0.2 &&
    at.x <= view.x + visibleWidth * 1.2 &&
    at.y >= view.y - visibleHeight * 0.2 &&
    at.y <= view.y + visibleHeight * 1.2;
  const stacksOn = showStacks && view.k >= STACKS_FROM_ZOOM;
  const picturesInView =
    view.k >= STACKS_FROM_ZOOM
      ? placedPictures.filter(
          ({ box }) =>
            box.right >= view.x && box.left <= view.x + visibleWidth && box.bottom >= view.y && box.top <= view.y + visibleHeight
        )
      : [];
  const rigLabels = placeRigLabels(
    placedRigs.map(({ rig, at, text }) => ({ id: rig.id, text, at })),
    [...drawn.flatMap(({ box }) => box ?? []), ...picturesInView.map(({ box }) => box)],
    { left: view.x, top: view.y, right: view.x + visibleWidth, bottom: view.y + visibleHeight },
    1 / view.k
  );
  /** The picture drawn over the middle of a target's field, which its stack
   *  is not drawn under. */
  const pictureOver = (item: ShownTarget, at: { x: number; y: number }) =>
    [...picturesInView].reverse().find(
      ({ picture, parts }) => showsProjectOf(picture, item) && parts.some((part) => isInside(part.points, at))
    )?.picture;

  const shownStacks = stacksOn
    ? ordered.filter((entry) => entry.kind === 'field' && entry.matrix && inView(entry.at) && !pictureOver(entry.item, entry.at))
    : [];
  const shownKeys = new Set(shownStacks.map(({ item }) => item.target.key));
  // Listed in the order of the targets, so that the rows stay where they are.
  const stackChoices = onRaiseStacks
    ? overlappingStacks(
        drawn.filter(({ item }) => shownKeys.has(item.target.key)),
        { x: view.x + visibleWidth / 2, y: view.y + visibleHeight / 2 }
      )
    : [];
  const topStack = inDrawingOrder(stackChoices, raisedStacks).at(-1)?.item.target.key;

  const hoveredAt = hovered && drawn.find(({ item }) => item.target.key === hovered.target.key)?.at;
  const hoveredPicture = hovered && hoveredAt ? pictureOver(hovered, hoveredAt) : undefined;

  const track = (event: MouseEvent) => {
    const box = wrapper.current?.getBoundingClientRect();
    if (!box) return;
    setPointer({ x: event.clientX - box.left, y: event.clientY - box.top });
  };

  const k = view.k;
  const textScale = 1 / k;

  return (
    <div className="sky-map-wrapper" ref={wrapper} onMouseMove={track}>
      <svg
        ref={svgRef}
        className={`sky-map${k > 1 ? ' is-zoomed' : ''}`}
        viewBox={`${view.x} ${view.y} ${visibleWidth} ${visibleHeight}`}
        role="img"
        aria-label={`Sky coverage map in ${frame} coordinates with ${drawn.length} targets`}
        data-zoom={k.toFixed(2)}
        style={{ '--sky-pixel': `${textScale}px` } as CSSProperties}
        data-center={`${center.lon.toFixed(1)},${center.lat.toFixed(1)}`}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={onPointerUp}
        onDoubleClick={home}
      >
        <defs>
          <radialGradient id="sky-ground" cx="50%" cy="50%" r="60%">
            <stop offset="0%" stopColor="#141c33" />
            <stop offset="100%" stopColor="#090c18" />
          </radialGradient>
          {drawn
            .filter((entry) => entry.kind === 'field' && entry.matrix)
            .map((entry) => (
              <clipPath key={`clip-${entry.item.target.key}`} id={`sky-clip-${entry.item.target.key}`}>
                <path d={entry.path} />
              </clipPath>
            ))}
        </defs>
        <ellipse
          className="sky-globe"
          cx={AT.cx}
          cy={AT.cy}
          rx={mode === 'globe' ? AT.scale : 2 * AT.scale}
          ry={AT.scale}
          fill="url(#sky-ground)"
        />
        <g className="sky-stars">
          {scenery.stars.map((star, index) => (
            <circle
              key={index}
              className="sky-bright-star"
              cx={star.x}
              cy={star.y}
              r={Math.max(0.3, 2.6 - 0.45 * star.mag) * textScale}
              fillOpacity={Math.min(1, 1.15 - 0.12 * star.mag)}
            />
          ))}
        </g>
        <g className="sky-milky-way">
          {scenery.band.map((path, index) => (
            <path key={`b${index}`} d={path} />
          ))}
          {scenery.core.map((path, index) => (
            <path key={`c${index}`} d={path} />
          ))}
        </g>
        <g className="sky-graticule">
          {scenery.meridians.map((path, index) => (
            <path key={`m${index}`} d={path} vectorEffect="non-scaling-stroke" />
          ))}
          {scenery.parallels.map((path, index) => (
            <path key={`p${index}`} d={path} vectorEffect="non-scaling-stroke" />
          ))}
        </g>
        {showBackdrop && (
          <g className="sky-constellations">
            {scenery.constellations.map((path, index) => (
              <path key={index} d={path} vectorEffect="non-scaling-stroke" />
            ))}
          </g>
        )}
        <path className="sky-ecliptic" d={scenery.ecliptic} vectorEffect="non-scaling-stroke" />
        <path className="sky-other-equator" d={scenery.otherEquator} vectorEffect="non-scaling-stroke" />
        <g className="sky-labels" style={{ fontSize: 11 * textScale }}>
          {scenery.lonLabels.map((label) => (
            <text key={label.text} x={label.x} y={label.y - 4 * textScale} textAnchor="middle">
              {label.text}
            </text>
          ))}
          {scenery.latLabels.map((label) => (
            <text key={label.text} x={label.x + 6 * textScale} y={label.y - 3 * textScale}>
              {label.text}
            </text>
          ))}
        </g>
        {showBackdrop && (
          <g className="sky-constellation-names" style={{ fontSize: 10 * textScale }}>
            {scenery.names.map((label) => (
              <text key={label.id} x={label.x} y={label.y} textAnchor="middle">
                {label.name}
              </text>
            ))}
          </g>
        )}
        <g className="sky-targets">
          {ordered.map(({ item, kind, path, fill, opacity, at, matrix }) => {
            const active = hovered?.target.key === item.target.key;
            const textured = (stacksOn && matrix != null && inView(at)) || !!pictureOver(item, at);
            const shared = {
              className: `sky-target${active ? ' is-active' : ''}${textured ? ' is-textured' : ''}`,
              'data-target': item.target.name,
              vectorEffect: 'non-scaling-stroke' as const,
              onMouseEnter: () => setHovered(item),
              onMouseLeave: () => setHovered((current) => (current?.target.key === item.target.key ? null : current)),
              onClick: () => open(item),
              tabIndex: 0,
              onFocus: () => setHovered(item),
              onBlur: () => setHovered(null),
              onKeyDown: (event: { key: string }) => {
                if (event.key === 'Enter') onOpen(item);
              },
            };
            if (kind === 'field') {
              return (
                <path key={item.target.key} d={path} fill={fill} fillOpacity={textured ? 0 : opacity} stroke={fill} {...shared} />
              );
            }
            return (
              <circle
                key={item.target.key}
                cx={at.x}
                cy={at.y}
                r={(active ? 5 : 3.5) * textScale}
                fill={fill}
                fillOpacity={Math.min(1, opacity + 0.2)}
                stroke={fill}
                {...shared}
              />
            );
          })}
        </g>
        {stacksOn && (
          <g className="sky-stacks" pointerEvents="none">
            {shownStacks.map((entry) => (
              <g key={`stack-${entry.item.target.key}`} clipPath={`url(#sky-clip-${entry.item.target.key})`}>
                <image
                  href={entry.item.target.preview?.url}
                  x={0}
                  y={0}
                  width={entry.item.target.preview?.width}
                  height={entry.item.target.preview?.height}
                  preserveAspectRatio="none"
                  transform={entry.matrix ?? undefined}
                />
              </g>
            ))}
          </g>
        )}
        {picturesInView.length > 0 && (
          <g className="sky-pictures" pointerEvents="none">
            {picturesInView.map(({ picture, parts }) => (
              <g key={picture.id} data-picture={picture.name}>
                <defs>
                  <image
                    id={`sky-picture-${picture.id}`}
                    href={withServerUrl(picture.image.url)}
                    width={picture.image.width}
                    height={picture.image.height}
                    preserveAspectRatio="none"
                  />
                  {parts.map((part, index) => (
                    <clipPath key={index} id={`sky-picture-${picture.id}-${index}`}>
                      <path d={outlinePath(part.points)} />
                    </clipPath>
                  ))}
                </defs>
                {parts.map((part, index) => (
                  <g key={index} clipPath={`url(#sky-picture-${picture.id}-${index})`}>
                    <use href={`#sky-picture-${picture.id}`} transform={part.matrix} />
                  </g>
                ))}
              </g>
            ))}
          </g>
        )}
        {placedRigs.length > 0 && (
          <g className="sky-rigs" pointerEvents="none">
            {placedRigs.map(({ rig, at, text }) => {
              const r = 8 * textScale;
              const label = rigLabels.get(rig.id);
              return (
                <g
                  key={rig.id}
                  className={`sky-rig${rig.stale ? ' is-stale' : ''}${rig.exposing ? ' is-exposing' : ''}${rig.source === 'target' ? ' is-inferred' : ''}`}
                  data-rig={rig.name}
                  data-source={rig.source ?? undefined}
                >
                  <title>{`${rig.name}: ${rig.now}${rig.staleReason ? ` (${rig.staleReason})` : ''}. ${rig.source === 'pointing' ? 'Reported mount position.' : `Centre of ${rig.targetName}, not a reported position.`}`}</title>
                  <circle cx={at.x} cy={at.y} r={r} vectorEffect="non-scaling-stroke" />
                  <path
                    d={`M${at.x - 1.8 * r} ${at.y}H${at.x - 1.1 * r}M${at.x + 1.1 * r} ${at.y}H${at.x + 1.8 * r}M${at.x} ${at.y - 1.8 * r}V${at.y - 1.1 * r}M${at.x} ${at.y + 1.1 * r}V${at.y + 1.8 * r}`}
                    vectorEffect="non-scaling-stroke"
                  />
                  {label && (
                    <text x={label.x} y={label.y} textAnchor="middle" style={{ fontSize: RIG_LABEL_FONT * textScale }}>
                      {text}
                    </text>
                  )}
                </g>
              );
            })}
          </g>
        )}
      </svg>
      <div className="sky-zoom" role="group" aria-label="Zoom">
        <button type="button" onClick={() => zoomBy(1.6)} aria-label="Zoom in">
          <Plus size={14} />
        </button>
        <button type="button" onClick={() => zoomBy(1 / 1.6)} aria-label="Zoom out" disabled={k <= 1}>
          <Minus size={14} />
        </button>
        <button
          type="button"
          onClick={home}
          aria-label="Whole sky"
          disabled={k <= 1 && center.lon === defaultView(frame, mode).centerLon && center.lat === defaultView(frame, mode).centerLat}
        >
          <RotateCcw size={14} />
        </button>
        <span className="sky-zoom-level">{k >= 10 ? `${Math.round(k)}×` : `${k.toFixed(1)}×`}</span>
      </div>
      {stackChoices.length > 0 && (
        <div className="sky-stack-choice" role="radiogroup" aria-label="Stack on top">
          <span className="sky-stack-choice-title">Stack on top</span>
          {stackChoices.map(({ item: { target } }) => (
            <button
              key={target.key}
              type="button"
              role="radio"
              aria-checked={target.key === topStack}
              className="sky-chip"
              onClick={() => onRaiseStacks?.(raiseStack(raisedStacks, target.key))}
            >
              {target.name} · {target.db_name} · {stackKind(target)}
            </button>
          ))}
        </div>
      )}
      {hovered && <TargetCard item={hovered} picture={hoveredPicture} x={pointer.x} y={pointer.y} width={wrapper.current?.clientWidth ?? 0} />}
    </div>
  );
}

/** Whether `at` is inside a four-sided shape whose corners go around it. */
function isInside(points: { x: number; y: number }[], at: { x: number; y: number }): boolean {
  const sides = points.map((from, index) => {
    const to = points[(index + 1) % points.length];
    return (to.x - from.x) * (at.y - from.y) - (to.y - from.y) * (at.x - from.x);
  });
  return sides.every((side) => side >= 0) || sides.every((side) => side <= 0);
}

/** What a target's stack preview shows: `Color`, or the filter. */
const stackKind = ({ preview }: ShownTarget['target']) => (preview?.kind === 'color' ? 'Color' : preview?.filter ?? 'Mono');

function Sparkline({ series }: { series: Array<[string, number]> }) {
  if (series.length < 2) return null;
  const width = 232;
  const height = 26;
  const max = series.reduce((m, [, s]) => Math.max(m, s), 0);
  if (!(max > 0)) return null;
  const step = width / series.length;
  return (
    <svg className="sky-card-spark" viewBox={`0 0 ${width} ${height}`} width={width} height={height} aria-hidden="true">
      {series.map(([night, seconds], index) => {
        const h = Math.max(1, (height - 2) * (seconds / max));
        return <rect key={night} x={index * step + 0.3} y={height - h} width={Math.max(step - 0.6, 0.8)} height={h} />;
      })}
    </svg>
  );
}

function TargetCard({ item, picture, x, y, width }: { item: ShownTarget; picture?: PlacedPicture; x: number; y: number; width: number }) {
  const { target } = item;
  const total = item.byFilter.reduce((sum, entry) => sum + entry.seconds, 0);
  const flip = width > 0 && x > width * 0.6;
  const style = flip ? { right: width - x + 14, top: y + 14 } : { left: x + 14, top: y + 14 };
  const where =
    target.ra_deg != null && target.dec_deg != null
      ? `${formatRaShort(target.ra_deg)}  ${formatDecShort(target.dec_deg)}`
      : 'no coordinates';
  const field = target.footprint
    ? `${target.footprint.width_deg.toFixed(2)}° × ${target.footprint.height_deg.toFixed(2)}° field, ${
        target.footprint.source === 'solved' ? 'from a plate solve' : 'from the frame header'
      }`
    : 'field size unknown';
  const stack = target.preview
    ? `${stackKind(target)} stack preview${
        target.preview.wcs ? ', placed by its plate solve' : ', placed by the planned rotation'
      }`
    : null;
  return (
    <div className="sky-card" style={style} role="tooltip">
      <div className="sky-card-title">{target.name}</div>
      <div className="sky-card-sub">
        {target.db_name} · {target.project_name}
      </div>
      <div className="sky-card-where">{where}</div>
      <div className="sky-card-total">
        <strong>{formatHours(item.seconds / 3600)}</strong> in {item.frames.toLocaleString()} frames over {item.nights}{' '}
        {item.nights === 1 ? 'night' : 'nights'}
      </div>
      <div className="sky-card-bars">
        {item.byFilter.map(({ filter, seconds }) => (
          <div className="sky-card-bar" key={filter}>
            <span className="sky-card-bar-name">{filter}</span>
            <span className="sky-card-bar-track">
              <span
                className="sky-card-bar-fill"
                style={{ width: `${total > 0 ? (100 * seconds) / total : 0}%`, background: filterColor(filter) }}
              />
            </span>
            <span className="sky-card-bar-value">{formatHours(seconds / 3600)}</span>
          </div>
        ))}
      </div>
      <Sparkline series={item.perNight} />
      <div className="sky-card-span">
        {formatNight(item.firstNight)}
        {item.firstNight !== item.lastNight ? ` → ${formatNight(item.lastNight)}` : ''}
      </div>
      <div className="sky-card-field">{field}</div>
      {picture ? (
        <div className="sky-card-field">
          Finished picture: {picture.name}, added {formatNight(dayAdded(picture))}
        </div>
      ) : (
        stack && <div className="sky-card-field">{stack}</div>
      )}
      <div className="sky-card-hint">Click to open in Images</div>
    </div>
  );
}
