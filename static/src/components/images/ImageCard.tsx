import { useCallback, useEffect, type CSSProperties } from 'react';
import { useInView } from 'react-intersection-observer';
import type { CalibrationLightMark, Image, ImageCopy, ImageQualityResult } from '../../api/types';
import { formatReading, starReadings, usedReading } from '../../utils/starReadings';
import { StarSourceMark } from '../shared/StarSourceMark';

/** How far a skewed frame turned, against what, and the badge's label. A
 *  rotator slip is measured against the angle the rotator reported, and a
 *  frame off plan against the planned rotation; in both cases its own run
 *  agrees with itself, so the segment skew would read near zero. */
function rotationSkew(
  pointing: ImageQualityResult['pointing']
): { degrees: number; against: string; label: string } | null {
  if (pointing?.rotator_skew_deg != null) {
    return {
      degrees: pointing.rotator_skew_deg,
      against: 'from the angle the rotator reported',
      label: 'rotation',
    };
  }
  if (pointing?.rotation_off_plan && pointing.planned_rotation_offset_deg != null) {
    return {
      degrees: pointing.planned_rotation_offset_deg,
      against: `from the ${pointing.planned_rotation_deg?.toFixed(1) ?? '?'}° planned for the target`,
      label: 'off plan',
    };
  }
  if (pointing?.rotation_skew_deg != null) {
    return {
      degrees: pointing.rotation_skew_deg,
      against: 'from the rest of the framing segment',
      label: 'rotation',
    };
  }
  return null;
}
import { GradingStatus } from '../../api/types';
import { apiClient } from '../../api/client';
import PreviewImage from './PreviewImage';
import { useColorPreview } from '../../hooks/useColorPreview';
import { useDisplayPreferences, type SimplifyCardsChoice } from '../../hooks/useDisplayPreferences';
import { ensurePreviewReady } from '../../hooks/previewPoll';
import {
  type BasisScores,
  basisChipDescription,
  qualityScoreBasis,
  qualityScoreDescription,
  type QualityScoreScope,
} from '../../utils/qualityScore';
import QualityReasonPopover from '../shared/QualityReasonPopover';
import { formatCategory } from '../../utils/issueCategory';
import { CalibrationIcon, LayersIcon, MoonIcon } from '../shared/ScoreChipIcons';
import { calibrationMarkTitle } from '../../utils/calibrationFilter';

export interface ImageCardProps {
  dbId: string;
  image: Image;
  isSelected: boolean;
  onClick: (event: React.MouseEvent) => void;
  onDoubleClick: () => void;
  quality?: ImageQualityResult;
  qualityScoreScope?: QualityScoreScope;
  /** Every basis score the frame has. Both chips render whenever their
   * score exists and their toggle is on — never hidden for matching the
   * badge, so the same frame keeps the same chips in every view. */
  basisScores?: BasisScores;
  /** The light's calibration health mark, when it has one. Its chip shows
   *  whenever the toggle is on, in every view. */
  calibration?: CalibrationLightMark;
  /** Open the light's calibration account; the chip is a button then. */
  onCalibrationClick?: (mark: CalibrationLightMark) => void;
  qualityPresentation?: 'full' | 'compact';
  lazyPreview?: boolean;
  selectionEffects?: boolean;
  className?: string;
  /** Name the target on the card. A grid of one target's frames says it
   *  once in its header, not on every card. */
  showTarget?: boolean;
  /** Captured since the last visit from the Library (see isNewFrame): a
   *  small dot before the date. */
  isNew?: boolean;
  /** Which cards of this view show only their preview and one line of
   *  facts: the view's Simplify cards choice. The stylesheet measures the
   *  card's slot (`.card-slot` in styles/images.css). Off unless the view says. */
  simplify?: SimplifyCardsChoice;
}

/** The preview's shape: the frame's own, so a square or 4:3 sensor fills
 *  its card as a 3:2 one does, held between a portrait 3:5 and a 5:2 strip
 *  so an odd ROI cannot make a card absurd. Without a size, the 3:2 in
 *  styles/images.css. */
function previewShape(image: Image): CSSProperties | undefined {
  const size = image.frame_size;
  if (!size || size.width <= 0 || size.height <= 0) return undefined;
  const visible = cardVisibleArea(image);
  const shown = visible ?? size;
  const ratio = Math.min(2.5, Math.max(0.6, shown.width / shown.height));
  return visible ? { aspectRatio: String(ratio), overflow: 'hidden' } : { aspectRatio: String(ratio) };
}

/** The preview's shape for the room an off-screen card holds
 *  (`--card-preview-ratio` in styles/images.css): the same ratio previewShape draws. */
function previewRatio(image: Image): CSSProperties | undefined {
  const shape = previewShape(image);
  return shape?.aspectRatio
    ? { ['--card-preview-ratio' as string]: shape.aspectRatio }
    : undefined;
}

/** The part of the frame a card draws when its rig hides overscan: the
 *  optical area, when the card can take its shape. */
function cardVisibleArea(image: Image) {
  const size = image.frame_size;
  const visible = size?.visible;
  if (!size || !visible || visible.width <= 0 || visible.height <= 0) return null;
  const ratio = visible.width / visible.height;
  return ratio >= 0.6 && ratio <= 2.5 ? visible : null;
}

/** The thumbnail placed so only the optical area shows in the card. */
function croppedPreview(image: Image): CSSProperties | undefined {
  const size = image.frame_size;
  const visible = cardVisibleArea(image);
  if (!size || !visible) return undefined;
  return {
    position: 'absolute',
    left: `${(-visible.x / visible.width) * 100}%`,
    top: `${(-visible.y / visible.height) * 100}%`,
    width: `${(size.width / visible.width) * 100}%`,
    height: `${(size.height / visible.height) * 100}%`,
    maxWidth: 'none',
    objectFit: 'fill',
  };
}

export default function ImageCard({
  dbId,
  image,
  isSelected,
  onClick,
  onDoubleClick,
  quality,
  qualityScoreScope = 'capture_sequence',
  basisScores,
  calibration,
  onCalibrationClick,
  qualityPresentation = 'full',
  lazyPreview = false,
  selectionEffects = true,
  className = '',
  showTarget = true,
  isNew = false,
  simplify = 'off',
}: ImageCardProps) {
  const color = useColorPreview();
  const { showNightChip, showAllChip, showCalibrationChip } = useDisplayPreferences();
  const scoreChips = quality && basisScores && (showNightChip || showAllChip) ? basisScores : null;
  const calibrationChip = showCalibrationChip ? calibration : undefined;
  const shouldDeferPreview = lazyPreview && typeof IntersectionObserver !== 'undefined';
  const { ref: inViewRef, inView } = useInView({
    threshold: 0,
    rootMargin: '600px 0px',
    triggerOnce: true,
    initialInView: !shouldDeferPreview,
    skip: !shouldDeferPreview,
  });
  const setCardRef = useCallback((node: HTMLDivElement | null) => {
    inViewRef(node);
  }, [inViewRef]);

  // Preload the full-size image for quick detail-view opening. Callers must
  // enable this only for the keyboard-cursor card: preloading every card in
  // a multi-selection would enqueue a large-preview generation per selected
  // image (select-all on a big grid meant thousands of queued jobs).
  useEffect(() => {
    if (selectionEffects && isSelected && image.id) {
      void ensurePreviewReady(
        dbId,
        apiClient.getPreviewUrl(dbId, image.id, { size: 'large', color }),
        { imageId: image.id, kind: 'preview', size: 'large', color }
      );
    }
  }, [isSelected, image.id, dbId, selectionEffects, color]);

  const getStatusClass = () => {
    switch (image.grading_status) {
      case GradingStatus.Accepted:
        return 'status-accepted';
      case GradingStatus.Rejected:
        return 'status-rejected';
      default:
        return 'status-pending';
    }
  };

  const getStatusText = () => {
    switch (image.grading_status) {
      case GradingStatus.Accepted:
        return 'Accepted';
      case GradingStatus.Rejected:
        return 'Rejected';
      default:
        return 'Pending';
    }
  };

  const formatDate = (timestamp: number | null) => {
    if (!timestamp) return 'Unknown';
    return new Date(timestamp * 1000).toLocaleString();
  };
  // The date with its year, a shorter one, the year alone, the time and its
  // seconds, as separate pieces so a narrower card shows fewer: last of all
  // a frame from this year keeps its time and one from another year its
  // year. The full date is the cell's title.
  const shortDate = (timestamp: number | null) => {
    if (!timestamp) return null;
    const date = new Date(timestamp * 1000);
    return {
      day: date.toLocaleDateString(undefined, { year: 'numeric', month: 'numeric', day: 'numeric' }),
      dayShort: date.toLocaleDateString(undefined, { year: '2-digit', month: 'numeric', day: 'numeric' }),
      year: String(date.getFullYear()),
      time: date.toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit', hour12: false }),
      seconds: `:${String(date.getSeconds()).padStart(2, '0')}`,
      otherYear: date.getFullYear() !== new Date().getFullYear(),
    };
  };
  const when = shortDate(image.acquired_date);

  // The HFR and star count scoring used, with where each came from.
  const hfrReadings = starReadings('hfr', quality, image);
  const starReadingsOf = starReadings('stars', quality, image);
  const hfr = usedReading(hfrReadings);
  const starCount = usedReading(starReadingsOf);
  const shouldLoadPreview = !shouldDeferPreview || inView;

  return (
    <div
      ref={setCardRef}
      data-card-image-id={image.id}
      className={`image-card ${getStatusClass()} ${isSelected ? 'selected' : ''} ${
        simplify === 'off' ? '' : `simplify-${simplify}`
      } ${className}`.replace(/\s+/g, ' ').trim()}
      style={previewRatio(image)}
      onClick={onClick}
      onDoubleClick={onDoubleClick}
    >
      <div className="image-preview" style={previewShape(image)}>
        {shouldLoadPreview ? (
          <PreviewImage
            dbId={dbId}
            src={apiClient.getPreviewUrl(dbId, image.id, { size: 'screen', color })}
            descriptor={{ imageId: image.id, kind: 'preview', size: 'screen', color }}
            alt={`${image.target_name} - ${image.filter_name || 'No filter'}`}
            loading="lazy"
            imgStyle={croppedPreview(image)}
          />
        ) : (
          <div className="image-preview-deferred" aria-hidden="true" />
        )}
        <CopyMark copies={image.copies} />
        {quality && (
          <div
            className="quality-badge"
            style={{
              backgroundColor: qualityColor(quality.quality_score),
            }}
            title={qualityScoreDescription(quality, qualityScoreScope)}
          >
            {(quality.quality_score * 100).toFixed(0)}
          </div>
        )}
        {(scoreChips || calibrationChip) && (
          <div className="score-chip-stack">
            {scoreChips && showNightChip && (
              <div
                className="score-chip"
                style={{
                  backgroundColor: qualityColor(scoreChips.night),
                }}
                title={basisChipDescription(scoreChips.night, 'capture_sequence')}
              >
                <MoonIcon />
                {(scoreChips.night * 100).toFixed(0)}
              </div>
            )}
            {scoreChips && showAllChip && scoreChips.all != null && (
              <div
                className="score-chip"
                style={{
                  backgroundColor: qualityColor(scoreChips.all),
                }}
                title={basisChipDescription(scoreChips.all, 'target_filter')}
              >
                <LayersIcon />
                {(scoreChips.all * 100).toFixed(0)}
              </div>
            )}
            {calibrationChip && (onCalibrationClick ? (
              <button
                type="button"
                className={`score-chip calibration-chip is-${calibrationChip.level}`}
                title={`${calibrationMarkTitle(calibrationChip)}. Open its calibration.`}
                aria-label={`${calibrationMarkTitle(calibrationChip)}. Open its calibration.`}
                data-testid="calibration-chip"
                // The card's own click selects it; this one opens the light.
                onClick={(event) => {
                  event.stopPropagation();
                  onCalibrationClick(calibrationChip);
                }}
                onDoubleClick={(event) => event.stopPropagation()}
              >
                <CalibrationIcon />
              </button>
            ) : (
              <div
                className={`score-chip calibration-chip is-${calibrationChip.level}`}
                title={calibrationMarkTitle(calibrationChip)}
                data-testid="calibration-chip"
              >
                <CalibrationIcon />
              </div>
            ))}
          </div>
        )}
        {quality?.category && (
          <div className="category-label">
            {formatCategory(quality.category)}
          </div>
        )}
        {qualityPresentation === 'compact'
          && (quality?.regrade_reason || quality?.details) && (
          <div className="card-quality-reason-overlay">
            <QualityReasonPopover
              reason={quality.regrade_reason}
              details={quality.details}
            />
          </div>
        )}
      </div>
      <div className="image-info">
        {showTarget && <h3 className="image-target" title={image.target_name}>{image.target_name}</h3>}
        {/* One row of fixed columns, the same on every card, so nothing
            wraps and the values line up from card to card. */}
        <div className="image-facts">
          <span className="image-filter" title={`Filter: ${image.filter_name || 'none'}`}>
            {/* The grade on a simplified card, which hides the status
                line. The stylesheet shows it only when the card is. */}
            {simplify !== 'off' && (
              <span
                className={`grade-dot ${getStatusClass()}`}
                role="img"
                aria-label={getStatusText()}
                title={getStatusText()}
              />
            )}
            {image.filter_name || 'No filter'}
          </span>
          <span className={`image-date${when?.otherYear ? ' is-other-year' : ''}`} title={formatDate(image.acquired_date)}>
            {isNew && (
              <span className="image-new-mark" title="New since your last visit from the Library">
                <span className="visually-hidden">New, </span>
              </span>
            )}
            {when ? <>
              <span className="date-day">{when.day} </span>
              <span className="date-day-short">{when.dayShort} </span>
              <span className="date-year">{when.year}</span>
              <span className="date-time">{when.time}</span>
              <span className="date-seconds">{when.seconds}</span>
            </> : '—'}
          </span>
          <span className="stat-hfr" title="Half-flux radius">{hfr !== null && hfrReadings.used && <>
            <span className="fact-label">HFR </span>{formatReading('hfr', hfr)}
            <StarSourceMark source={hfrReadings.used} />
          </>}</span>
          <span className="stat-stars" title="Detected stars">{starCount !== null && starReadingsOf.used && <>
            ★{formatReading('stars', starCount)}
            <StarSourceMark source={starReadingsOf.used} />
          </>}</span>
        </div>
        {qualityPresentation === 'full' && quality && (
          <span
            className="sequence-score-basis"
            title={qualityScoreDescription(quality, qualityScoreScope)}
          >
            {qualityScoreBasis(quality)}
          </span>
        )}
        <div
          className={`image-status ${getStatusClass()}`}
          title={image.reject_reason ? `${getStatusText()}: ${image.reject_reason}` : getStatusText()}
        >
          {getStatusText()}
          {image.reject_reason && (
            <span className="reject-reason-inline"> · {image.reject_reason}</span>
          )}
        </div>
        <div className="image-signals">
        {qualityPresentation === 'full'
          && quality?.normalized_metrics.spatial_coverage != null
          && quality.normalized_metrics.spatial_coverage < 0.9 && (
          <span className="sequence-image-coverage" title="Spatial star coverage (1.0 = stars across the whole frame)">
            coverage {quality.normalized_metrics.spatial_coverage.toFixed(2)}
          </span>
        )}
        {qualityPresentation === 'full'
          && quality?.pointing?.field_fraction_offset != null && (
          <span
            className={quality.regrade_reason ? 'analysis-signal danger' : 'analysis-signal'}
            title={`Solved target offset: ${quality.pointing.separation_arcsec?.toFixed(0) ?? '?'} arcsec`}
          >
            offset {(quality.pointing.field_fraction_offset * 100).toFixed(0)}% field
          </span>
        )}
        {qualityPresentation === 'full'
          && (quality?.flags ?? []).includes('rotation_skew')
          && rotationSkew(quality?.pointing) && (() => {
            const skew = rotationSkew(quality?.pointing)!;
            const signed = `${skew.degrees > 0 ? '+' : ''}${skew.degrees.toFixed(1)}°`;
            return (
              <span
                className="analysis-signal danger"
                title={`Solved field rotation ${quality?.pointing?.field_rotation_deg?.toFixed(1) ?? '?'}°, ${signed} ${skew.against}`}
              >
                {skew.label} {signed}
              </span>
            );
          })()}
        {qualityPresentation === 'full' && quality?.pointing?.solve_failed && (
          <span
            className="analysis-signal warning"
            title={quality.pointing.error || (quality.pointing.image_quality_evidence
              ? 'Pixels did not match a field'
              : 'Plate solver could not make a quality determination')}
          >
            {quality.pointing.image_quality_evidence ? 'unsolved' : 'solve unavailable'}
          </span>
        )}
        {qualityPresentation === 'full'
          && quality?.satellite
          && quality.satellite.pixel_aligned_count > 0 && (
          <span
            className={quality.satellite.pixel_aligned_high_risk_count > 0
              ? 'analysis-signal danger'
              : 'analysis-signal warning'}
            title="Detected trail aligns with a predicted satellite path"
          >
            satellite {quality.satellite.pixel_aligned_high_risk_count > 0
              ? 'trail matched'
              : 'pixel match'}
          </span>
        )}
        </div>
        {qualityPresentation === 'full'
          && (quality?.regrade_reason || quality?.details) && (
          <QualityReasonPopover
            reason={quality.regrade_reason}
            details={quality.details}
          />
        )}
      </div>
    </div>
  );
}

/** A small mark, always in the same corner, when other software left
 *  calibrated or registered copies of this light, or when the light's own
 *  file is such a copy. The detail view switches between them. */
function CopyMark({ copies }: { copies?: ImageCopy[] }) {
  if (!copies || copies.length === 0) return null;
  const own = copies.find((copy) => copy.primary);
  const others = copies.filter((copy) => !copy.primary);
  const lines = [
    own && `From a calibrated copy (${own.label}); no raw frame yet`,
    others.length > 0 && `Copies: ${others.map((copy) => copy.label).join(', ')}`,
  ].filter(Boolean);
  return (
    <span
      className={`copy-mark${own ? ' copy-mark-own' : ''}`}
      title={lines.join('. ')}
      aria-label={lines.join('. ')}
      role="img"
    >
      <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true">
        <rect x="0.5" y="3.5" width="8" height="8" rx="1" fill={own ? 'currentColor' : 'none'} stroke="currentColor" />
        <path d="M3.5 3.5V1.5a1 1 0 0 1 1-1h6a1 1 0 0 1 1 1v6a1 1 0 0 1-1 1H8.5" fill="none" stroke="currentColor" />
      </svg>
    </span>
  );
}

function qualityColor(score: number): string {
  if (score >= 0.7) return 'var(--color-score-good)';
  if (score >= 0.5) return 'var(--color-score-fair)';
  return 'var(--color-score-poor)';
}
