import { useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { apiClient } from '../../api/client';
import type { StackColorJob, StackContinuumByColor, StackContinuumResult } from '../../api/types';
import StackFitsDownload from './StackFitsDownload';
const statuses = { applied: 'Applied', manual: 'Manual', skipped: 'Skipped', disabled: 'Off' };
const labels: Record<string, string> = { ha: 'Hα', oiii: 'OIII', sii: 'SII', red: 'R', green: 'G', blue: 'B' };
function ByColor({ line, found }: { line: StackContinuumResult; found: StackContinuumByColor }) {
  const weights = found.star_weights?.map((weight, i) => `${labels[line.references[i]]} ${weight.toFixed(4)}`).join(', ');
  const slopes = found.galaxy_slopes?.map((slope) => slope.toFixed(2));
  return <>
    {weights
      ? <p>Star weights: {weights} · {found.stars_used} stars · {((found.starlight_left ?? 0) * 100).toFixed(1)}% of their light left</p>
      : <p>Too few stars to fit. The light around the galaxy uses the scale of its edge.</p>}
    {slopes && <p>Galaxy, change with color: {slopes[0]} in the reddest third, {slopes[1]} in the middle, {slopes[2]} in the bluest · {((found.galaxy_covered ?? 0) * 100).toFixed(1)}% of the picture</p>}
  </>;
}
function Line({ dbId, jobId, line }: { dbId: string; jobId: string; line: StackContinuumResult }) {
  const matching = line.plan?.psfMatching ?? line.diagnostics?.psfMatching;
  const [inspect, setInspect] = useState(false);
  const report = useQuery({ queryKey: ['db', dbId, 'continuum-report', jobId, line.role],
    queryFn: () => apiClient.getStackContinuumReport(dbId, jobId, line.role), enabled: inspect, retry: false });
  const diagnostics = report.data?.status === 'fitted' ? report.data.plan?.diagnostics : report.data?.diagnostics;
  const stars = diagnostics?.stars?.filter((star) => star.flux > 0 && star.fractionalResidual !== null) ?? [];
  const fluxes = stars.map((star) => Math.log10(star.flux));
  const low = Math.min(...fluxes), span = Math.max(...fluxes) - low || 1;
  const limit = Math.max(0.2, ...stars.map((star) => Math.abs(star.fractionalResidual ?? 0)));
  return <details>
    <summary>{labels[line.role]} · {statuses[line.status]} · {line.detail}</summary>
    {line.plan && <p>Weights ({line.references.map((r) => labels[r]).join(', ')}): {line.plan.coefficients.map((v) => v.toPrecision(5)).join(', ')}</p>}
    {line.by_color && <ByColor line={line} found={line.by_color} />}
    {line.diagnostics && <p>{line.diagnostics.usedStars} training · {line.diagnostics.validationStars} held out · {line.diagnostics.eligibleStars} eligible / {line.diagnostics.candidateStars} candidates
      {line.diagnostics.validationFractionalRms != null && ` · Held-out RMS ${(line.diagnostics.validationFractionalRms * 100).toFixed(1)}%`}</p>}
    {line.diagnostics?.pixelValidation && <p>Held-out pixel profiles: {line.diagnostics.pixelValidation.accepted ? 'passed' : 'failed'} · 90th percentile absolute residual {(line.diagnostics.pixelValidation.p90AbsoluteFraction * 100).toFixed(1)}% / {(line.diagnostics.pixelValidation.limit * 100).toFixed(1)}% limit · {line.diagnostics.pixelValidation.stars} stars</p>}
    {!!line.diagnostics?.pixelValidation?.clippedStars && <p>Clipped stellar cores: {line.diagnostics.pixelValidation.clippedProfiles} / {line.diagnostics.pixelValidation.clippedStars} profiles checked · maximum absolute residual {line.diagnostics.pixelValidation.clippedMaxAbsoluteFraction == null ? 'unavailable' : `${(line.diagnostics.pixelValidation.clippedMaxAbsoluteFraction * 100).toFixed(1)}%`}</p>}
    {matching && <p>Gaussian PSF target {matching.targetFwhm.toFixed(2)} px · kernel σ (NB, references): {matching.kernelSigma.map((v) => v.toFixed(2)).join(', ')} px</p>}
    {(line.plan || line.diagnostics) && <p>{line.clipping_maps ? 'Producer clipping maps used' : line.status === 'manual' ? 'Manual weights; signed residual retained' : 'Review saturation evidence in the report'}</p>}
    {line.flux_fits_url && <p><StackFitsDownload href={line.flux_fits_url}>calibrated {labels[line.role]} line flux FITS ({line.flux_unit})</StackFitsDownload>{' '}
      {line.flux_report_url && <a href={line.flux_report_url} target="_blank" rel="noreferrer">Response and uncertainty report</a>}</p>}
    {line.residual_fits_url && <StackFitsDownload href={line.residual_fits_url}>signed {labels[line.role]} residual FITS</StackFitsDownload>}{' '}
    {line.residual_preview_url && <a href={line.residual_preview_url} target="_blank" rel="noreferrer">Residual preview</a>}{' '}
    {line.report_url && <><a href={line.report_url} target="_blank" rel="noreferrer">{line.by_color ? 'Full report' : 'Full stellar fit report'}</a>{' '}
      {(line.plan || line.diagnostics) && <button type="button" onClick={() => setInspect((value) => !value)} aria-expanded={inspect}>Inspect stellar residuals</button>}</>}
    {inspect && <div>
      {report.isPending && <p role="status">Loading stellar residuals…</p>}
      {report.error && <p role="alert">{report.error instanceof Error ? report.error.message : 'Stellar report could not be loaded'}</p>}
      {report.data && (stars.length ? <figure>
        <svg viewBox="0 0 420 210" role="img" aria-label={`${labels[line.role]} fractional stellar residual versus log flux`}>
          <path d="M40 15V175H405M40 95H405" stroke="currentColor" fill="none" />
          <text x="42" y="12" fontSize="10">Fractional residual ±{limit.toFixed(2)}</text>
          <text x="145" y="205" fontSize="12">Stellar flux (log scale)</text>
          {stars.map((star, i) => <circle key={i} cx={45 + (Math.log10(star.flux) - low) / span * 350}
            cy={95 - (star.fractionalResidual ?? 0) / limit * 75} r={star.validation ? 3 : 2}
            fill={star.validation ? 'none' : 'currentColor'} stroke="currentColor"><title>{star.validation ? 'Held out' : star.used ? 'Training' : 'Rejected'} · flux {star.flux.toPrecision(4)} · residual {star.fractionalResidual?.toFixed(4)}</title></circle>)}
        </svg><figcaption>Open circles are held-out stars. A trend with brightness can indicate that one continuum scale is unreliable.</figcaption>
      </figure> : <p>No measured stellar residuals are available.</p>)}
    </div>}
  </details>;
}
export default function StackContinuumResults({ dbId, job }: { dbId: string; job: StackColorJob }) {
  if (!job.continuum?.length) return null;
  return <section aria-label="Continuum results"><h4>Continuum results</h4>
    {job.continuum.map((line) => <Line key={`${job.job_id}:${line.role}`} dbId={dbId} jobId={job.job_id} line={line} />)}
  </section>;
}
