import type { MasterBuildProgress, StackGroupStatus, StackMethod } from '../../api/types';

type ProgressGroup = Pick<StackGroupStatus, 'state' | 'eligible_frames' | 'processed_frames' | 'final_pass'>
  & Partial<Pick<StackGroupStatus, 'phase' | 'calibration_progress' | 'fusion'>>;

/**
 * A channel's progress in frame reads, as the server weighs it: calibration
 * counts as one pass over the frames, the live pass reads each eligible frame
 * once, and a final pass three more times per admitted frame. Before the
 * final pass starts its size is estimated from the eligible frames. The
 * telescopes of a fused stack are stacked one after another. Returns 0–100.
 */
export function stackGroupPercent(
  group: ProgressGroup,
  method: StackMethod | null | undefined
): number {
  if (group.state === 'ready') return 100;
  const expected = (lights: number) =>
    2 * lights + (method?.final_pass !== 'draft' && lights >= 3 ? 3 * lights : 0);
  let total = 0;
  let done = 0;
  const { fusion } = group;
  if (fusion) {
    const stacking = fusion.stacking ?? null;
    let before = 0;
    fusion.telescopes.forEach((telescope, at) => {
      const lights = telescope.image_ids.length;
      const running = stacking === at;
      const weight = running && group.final_pass ? 2 * lights + passTotal(group.final_pass) : expected(lights);
      total += weight;
      if (running) done += lightsDone(group, lights, group.processed_frames - before);
      else if (stacking === null ? group.processed_frames > 0 : at < stacking) done += weight;
      before += lights;
    });
  } else {
    const lights = group.eligible_frames;
    total = group.final_pass ? 2 * lights + passTotal(group.final_pass) : expected(lights);
    done = lightsDone(group, lights, group.processed_frames);
  }
  return total > 0 ? Math.min(100, (done / total) * 100) : 0;
}

type FinalPass = NonNullable<StackGroupStatus['final_pass']>;

const passTotal = (pass: FinalPass) => pass.passes * pass.frames;

/** The frame reads done on the `lights` being stacked. */
function lightsDone(group: ProgressGroup, lights: number, processed: number): number {
  // Settled once the channel is past it, whether masters were built, found
  // in the cache, or not wanted.
  const master = group.calibration_progress;
  const calibrated = group.state === 'queued'
    ? 0
    : group.state === 'running' && group.phase === 'calibration'
      ? master ? masterBuildShare(master) * lights : 0
      : lights;
  const pass = group.final_pass;
  if (!pass) return calibrated + Math.min(Math.max(processed, 0), lights);
  return calibrated + lights + Math.min((pass.pass - 1) * pass.frames + pass.frame, passTotal(pass));
}

/**
 * What a running channel is doing, after the telescope it is stacking when
 * its telescopes are stacked apart. `otherwise` describes registering frames.
 */
export function stackPhaseLabel(
  group: Pick<StackGroupStatus, 'phase' | 'calibration_progress' | 'fusion'>,
  otherwise: string
): string {
  const phase = group.phase ?? '';
  const doing = phase === 'calibration'
    ? group.calibration_progress
      ? `Building ${masterBuildLabel(group.calibration_progress)}`
      : 'Matching and building calibration masters'
    : phase.startsWith('Rejecting transients:') || phase.startsWith('Fusing:')
      ? phase
      : phase === 'orienting'
        ? 'Solving and orienting sky view'
        : phase === 'rendering' ? 'Rendering preview' : otherwise;
  const { fusion } = group;
  const stacking = fusion?.stacking ?? null;
  return fusion && stacking !== null && fusion.telescopes[stacking]
    ? `${fusion.telescopes[stacking].label}: ${doing}`
    : doing;
}

const MASTER_NAMES: Record<MasterBuildProgress['kind'], string> = {
  bias: 'bias',
  dark: 'dark',
  dark_flat: 'dark flat',
  flat: 'flat',
};

/**
 * How far a channel's calibration has got, 0 to 1, without knowing how many
 * masters it will build: each build covers half of what is left, so the share
 * only grows. Matches the server.
 */
export function masterBuildShare(progress: MasterBuildProgress): number {
  const left = 0.5 ** (Math.max(progress.build ?? 1, 1) - 1);
  return 1 - left * (1 - 0.5 * Math.min(1, Math.max(0, progress.fraction)));
}

const STAGE_STEPS: Record<MasterBuildProgress['stage'], string> = {
  read: 'reading frame',
  reread: 'rereading kept frame',
  integrate: 'integrating frame',
  combine: 'combining tile',
};

/**
 * `master flat L · reading frame 12/40`, or `master dark · integrating frame
 * 3/8`. Matches the header queue's wording.
 */
export function masterBuildLabel(progress: MasterBuildProgress): string {
  const filter = (progress.kind === 'flat' || progress.kind === 'dark_flat') && progress.filter
    ? ` ${progress.filter}`
    : '';
  const step = Math.min(progress.done + 1, progress.total);
  return `master ${MASTER_NAMES[progress.kind]}${filter} · ${STAGE_STEPS[progress.stage]} ${step}/${progress.total}`;
}
