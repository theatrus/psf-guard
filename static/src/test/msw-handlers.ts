import { http, HttpResponse } from 'msw';
import { scoringDefaultsHandlers } from './scoringDefaults';

const emptyCollaborationActivation = http.get('/api/director/v1/projects/:id/activation/collaboration', () => HttpResponse.json({ success: true, data: { imports: [] }, error: null }));
const emptyTransfers = http.get('/api/director/v1/transfers', () => HttpResponse.json({ success: true, data: { jobs: [], policies: [] }, error: null }));

// Default empty responses for handlers
const emptySequenceAnalysis = {
  success: true,
  data: { sequences: [] },
  error: null,
  status: 'ready',
};

const notFoundImageQuality = {
  success: false,
  data: null,
  error: 'Image not found',
  status: null,
};

const emptyList = {
  success: true,
  data: [],
  error: null,
  status: 'ready',
};

// Default handlers for every endpoint a component might fall through to
// without registering its own mock. Path-nested under `/api/db/:dbId/...`
// to match production routing. Per-test
// `server.use(...)` overrides win for whatever the spec cares about; these
// fill in the gaps so MSW's `onUnhandledFrame: 'error'` doesn't trip
// every time a side-effect query fires.
const idleSpatialScan = {
  success: true,
  data: {
    started: false,
    progress: {
      running: false,
      target_id: null,
      filter_name: null,
      total: 0,
      processed: 0,
      skipped_cached: 0,
      errors: 0,
      current_file: null,
      started_at: null,
      finished_at: null,
      last_error: null,
    },
    cached_count: 0,
  },
  error: null,
  status: 'ready',
};

const idleWbppRun = {
  success: true,
  data: {
    started: false,
    progress: {
      running: false, stage: '', scope: '', work_dir: '', output_dir: '', free_bytes_at_start: null,
      options: null, frames: 0, lights: 0, missing_files: 0, command: null, pid: null,
      started_at: null, finished_at: null, exit_code: null, wbpp_stage: null, wbpp_steps: 0,
      wbpp_elapsed: null, log_path: null, log_tail: [], log_errors: [], outputs: [], error: null,
      project_id: null, publish: null,
    },
  },
  error: null,
  status: 'ready',
};

export const handlers = [
  http.get('/api/settings/processing', () => HttpResponse.json({ success: true, data: { defaults: { analyze_new_frames: false, pair_calibrated_copies: true, scan_calibrated_copies: false }, databases: [] }, error: null })),
  http.get('/api/settings/pixinsight', () => HttpResponse.json({ success: true, error: null, data: {
    binary: null, runs_dir: null, runs_dir_free_bytes: null, ready: false,
    detection: { install: null, source: null, checked: [], problem: null }, display: { kind: 'missing' },
    storage: { max_volume_percent: 90, intermediate_days: 7, master_days: 90 },
  } })),
  http.get('/api/settings/storage', () => HttpResponse.json({ success: true, error: null, data: {
    max_volume_percent: 90, stack_max_volume_percent: null, calibration_max_volume_percent: null,
    default_max_volume_percent: 90, min_max_volume_percent: 0, volumes: [], folder_notes: [], can_choose_folders: true,
    folders: ['cache', 'stacks', 'calibration'].map((kind) => ({ kind, path: '/cache', next_path: '/cache', source: 'default', chosen: null })),
  } })),
  ...scoringDefaultsHandlers,
  // No project is fused with another rig's, unless a test says so.
  ...['projects', 'candidates', 'uses'].map((list) =>
    http.get(`/api/fusion/${list}`, () => HttpResponse.json({ success: true, data: [], error: null }))),
  http.get('/api/fusion/together', () => HttpResponse.json({ success: true, data: { fused: [], left_out: [], left_out_targets: [] }, error: null })),
  http.get('/api/ts-sync', () => HttpResponse.json({ success: true, data: [], error: null })),
  // A project has no PSF Studio documents unless a test says so.
  http.get('/api/db/:dbId/studio-documents', () => HttpResponse.json({ success: true, data: [], error: null })),
  // Where several pictures' renders stand, for the preview poller. The
  // server answers each picture as its own status route does, so this
  // asks that route for each one: a test that gives a picture's status
  // gives it there. A refusal becomes the picture's answer, with its HTTP
  // status.
  http.post('/api/db/:dbId/studio-documents/render/generation-status', async ({ request, params }) => {
    const body = await request.json() as { requests: {
      document_id: string; revision?: number; draft?: string; place?: string; size?: string;
    }[] };
    const statuses = await Promise.all(body.requests.map(async (item) => {
      const query = new URLSearchParams();
      if (item.draft !== undefined) query.set('draft', item.draft);
      else if (item.revision !== undefined) query.set('revision', String(item.revision));
      if (item.place !== undefined) query.set('place', item.place);
      if (item.size !== undefined) query.set('size', item.size);
      const one = await fetch(new URL(
        `/api/db/${String(params.dbId)}/studio-documents/${item.document_id}/render/status?${query}`,
        request.url,
      ));
      const answer = await one.json() as {
        data?: { state: string; error?: string; stage?: string; detail?: string; percent?: number } | null;
        error?: string | null;
      };
      if (!one.ok || !answer.data) {
        return {
          state: 'error',
          error: answer.error ?? undefined,
          refused: one.status,
          ...(one.status === 404 && item.draft !== undefined ? { missing: 'draft' } : {}),
        };
      }
      const { state, error, stage, detail, percent } = answer.data;
      return { state, error, stage, detail, percent };
    }));
    return HttpResponse.json({ success: true, error: null, data: { statuses } });
  }),
  // A picture's page: its tree, its edits and its export. A test of the
  // page gives its own picture; these answer a page that names none.
  http.get('/api/db/:dbId/studio-documents/:id/tree', () =>
    HttpResponse.json({ success: false, data: null, error: 'Not found' }, { status: 404 })),
  http.post('/api/db/:dbId/studio-documents/:id/edit', () =>
    HttpResponse.json({ success: false, data: null, error: 'Not found' }, { status: 404 })),
  http.post('/api/db/:dbId/studio-documents/:id/save', () =>
    HttpResponse.json({ success: false, data: null, error: 'Not found' }, { status: 404 })),
  http.get('/api/db/:dbId/studio-documents/:id/export', () => HttpResponse.json({
    success: true, error: null,
    data: { state: 'error', error: 'This export is not rendered. Ask for it first.', not_drawn: [], tools_unavailable: [], format: 'tiff' },
  })),
  http.post('/api/db/:dbId/studio-documents/:id/export', () => HttpResponse.json({
    success: true, error: null,
    data: { state: 'generating', not_drawn: [], tools_unavailable: [], stage: 'queued', format: 'tiff' },
  }, { status: 202 })),
  // A database keeps its PSF Studio files in the default folder, which is
  // empty, unless a test says so.
  http.get('/api/db/:dbId/studio-home', ({ params }) => HttpResponse.json({ success: true, error: null, data: {
    folder: `/srv/psf-guard/studio-documents/${String(params.dbId)}`,
    default_folder: `/srv/psf-guard/studio-documents/${String(params.dbId)}`,
    is_default: true,
    usage: { pictures: 0, revisions: 0, exports: 0, files: 0, bytes: 0 },
    can_change: true,
  } })),
  emptyCollaborationActivation,
  emptyTransfers,
  // A whole-set build asks for one build per channel. A test that mocks only
  // the single build gets that build back as the one channel.
  http.post('/api/db/:dbId/projects/:projectId/stack-previews/channels', async ({ request, params }) => {
    const single = await fetch(
      new URL(`/api/db/${params.dbId}/projects/${params.projectId}/stack-previews`, request.url),
      { method: 'POST', headers: { 'content-type': 'application/json' }, body: await request.text() }
    );
    const json = await single.json();
    return HttpResponse.json({ ...json, data: json.data ? [json.data] : null }, { status: single.status });
  }),
  http.get('/api/director/v1/templates', () => HttpResponse.json({ success: true, data: [], error: null })),
  http.get('/api/director/v1/projects/:id/plan/progress', () => HttpResponse.json({ success: true, data: { rigs: [] }, error: null })),
  // Framing offers the whole-sky map when no offline map is installed, and
  // reads its size here.
  http.get('/api/sky-maps', () => HttpResponse.json({
    success: true,
    data: { chosen: false, sets: [], installed: [], cutouts_bytes: 0, install: { running: false, message: '' } },
    error: null,
  })),
  http.get('/api/director/v1/sky/search', ({ request }) => HttpResponse.json({
    success: true, data: { query: new URL(request.url).searchParams.get('q') ?? '', local: { available: false, note: 'object catalog is not configured', items: [] }, online: null, online_state: 'skipped', online_cached: false }, error: null,
  })),
  http.get('/api/director/v1/status', () => HttpResponse.json({ success: true, data: {
    protocol_version: 1, enabled: false, instance_id: null, database_management: true,
  }, error: null })),
  http.get('/api/db/:dbId/wbpp/runs/current', () => HttpResponse.json(idleWbppRun)),
  http.get('/api/db/:dbId/rejects/removed', () => HttpResponse.json({ success: true, data: { batches: [], frames: [] }, error: null })),
  http.get('/api/db/:dbId/projects/:projectId/processing-settings', () => HttpResponse.json({
    success: true, data: { split_exposure_groups: true }, error: null,
  })),
  http.get('/api/tools/rc-astro', () => HttpResponse.json({
    success: true, data: { available: false, tools: [] }, error: null,
  })),
  http.get('/api/processing-setups', () => HttpResponse.json({
    success: true, data: { schema_version: 1, setups: [] }, error: null,
  })),
  http.get('/api/db/:dbId/stack-previews/:jobId/:groupIndex/stretch', () =>
    HttpResponse.json({ success: true, data: null, error: null })
  ),
  http.get('/api/db/:dbId/calibrations', () =>
    HttpResponse.json({
      success: true,
      data: {
        schema_version: 1,
        frame_count: 0,
        master_count: 0,
        rigs: [],
      },
      error: null,
      status: 'ready',
    })
  ),
  http.delete('/api/db/:dbId/calibrations/frames/:frameUuid', () =>
    HttpResponse.json({
      success: true,
      data: { frames_removed: 1, masters_removed: 0 },
      error: null,
      status: 'ready',
    })
  ),
  http.delete('/api/db/:dbId/calibrations/masters', () =>
    HttpResponse.json({
      success: true,
      data: { frames_removed: 0, masters_removed: 0 },
      error: null,
      status: 'ready',
    })
  ),
  // Sequence analysis endpoint
  http.get('/api/db/:dbId/analysis/sequence', () => {
    return HttpResponse.json(emptySequenceAnalysis);
  }),

  // Spatial (occlusion) scan endpoints
  http.get('/api/db/:dbId/analysis/quality-scan', () => {
    return HttpResponse.json(idleSpatialScan);
  }),
  http.post('/api/db/:dbId/analysis/quality-scan', () => {
    return HttpResponse.json(idleSpatialScan);
  }),
  http.get('/api/db/:dbId/analysis/quality-backfill', () =>
    HttpResponse.json({
      success: true,
      data: {
        started: false,
        progress: {
          running: false,
          force: false,
          total_targets: 0,
          processed_targets: 0,
          current_target_id: null,
          started_at: null,
          finished_at: null,
        },
      },
      error: null,
      status: 'ready',
    })
  ),

  // Image quality endpoint
  http.get('/api/db/:dbId/analysis/image/:imageId', () => {
    return HttpResponse.json(notFoundImageQuality, { status: 404 });
  }),

  // Star detection: N.I.N.A.'s defaults, and no rigs.
  http.get('/api/settings/star-detection', () => HttpResponse.json({ success: true, error: null, data: {
    default: { detector: 'auto', sensitivity: 'high', noise_reduction: 'none', hocus_focus_version: 'v4' },
    builtin: { detector: 'auto', sensitivity: 'high', noise_reduction: 'none', hocus_focus_version: 'v4' },
    rigs: [],
    profiles: [],
  } })),
  // The calibration settings: every value at its default, so lights' nights
  // split at their rig's local noon (useNightSplit).
  http.get('/api/settings/calibration', () => HttpResponse.json({ success: true, error: null, data: {
    rotation_tolerance_deg: null, default_rotation_tolerance_deg: 5, external_masters: 'prefer',
    flat_star_masking: false, rules: {},
  } })),

  // Per-DB project / target / image listings
  // The catalog's stats, read by the grid and detail navigation for the
  // night boundary: an empty catalog, split at the server's fallback, noon.
  http.get('/api/db/:dbId/stats/overall', () => HttpResponse.json({ success: true, error: null, data: {
    total_projects: 0, active_projects: 0, total_targets: 0, active_targets: 0, total_images: 0,
    accepted_images: 0, rejected_images: 0, pending_images: 0, total_desired: 0, files_found: 0,
    files_missing: 0, unique_filters: [], date_range: { earliest: null, latest: null, span_days: null }, recent_activity: [], night_boundary_seconds: 43200,
  } })),
  http.get('/api/db/:dbId/projects', () => HttpResponse.json(emptyList)),
  http.get('/api/db/:dbId/projects/overview', () => HttpResponse.json(emptyList)),
  // The background calibration check has not judged anything yet.
  http.get('/api/db/:dbId/calibration-health', () =>
    HttpResponse.json({ success: true, data: { projects: [], running: false }, error: null, status: 'ready' })),
  http.get('/api/db/:dbId/projects/:projectId/calibration-health', () =>
    HttpResponse.json({ success: true, data: { health: null, computed_at: null, running: false }, error: null, status: 'ready' })),
  http.get('/api/db/:dbId/calibration-health/lights', () =>
    HttpResponse.json({ success: true, data: { lights: [], stale_projects: [], running: false }, error: null, status: 'ready' })),
  http.get('/api/db/:dbId/targets/overview', () => HttpResponse.json(emptyList)),
  http.get('/api/db/:dbId/projects/:projectId/targets', () =>
    HttpResponse.json(emptyList)
  ),
  http.get('/api/db/:dbId/projects/:projectId/mosaic', () =>
    HttpResponse.json({ success: true, data: { mosaic: null }, error: null, status: 'ready' })
  ),
  http.get('/api/db/:dbId/images', () => HttpResponse.json(emptyList)),
  http.get('/api/db/:dbId/images/:imageId', () =>
    HttpResponse.json({
      success: false,
      data: null,
      error: 'Image not found',
      status: null,
    }, { status: 404 })
  ),

  // Grade update
  http.put('/api/db/:dbId/images/:imageId/grade', () => {
    return HttpResponse.json({
      success: true,
      data: null,
      error: null,
      status: 'ready',
    });
  }),

  // Cross-DB endpoints
  http.get('/api/auth/status', () =>
    HttpResponse.json({
      success: true,
      data: {
        authentication_required: false,
        authenticated: true,
        role: 'read_write',
        can_compute: true,
      },
      error: null,
      status: 'ready',
    })
  ),
  http.get('/api/databases', () => HttpResponse.json(emptyList)),
  http.get('/api/info', () =>
    HttpResponse.json({
      success: true,
      data: {
        version: 'test',
        cache_directory: '/tmp/cache',
        allow_database_management: false,
      },
      error: null,
      status: 'ready',
    })
  ),
  http.get('/api/update-notice', () =>
    HttpResponse.json({
      success: true,
      data: { checking: false },
      error: null,
      status: 'ready',
    })
  ),
  http.get('/api/astrometry/capabilities', () =>
    HttpResponse.json({
      success: true,
      data: {
        seiza_version: 'test',
        seiza_fits_version: 'test',
        resources: {
          objects: { name: 'objects', status: 'not_configured' },
          stars: { name: 'stars', status: 'not_configured' },
          star_identifiers: { name: 'star_identifiers', status: 'not_configured' },
          blind_index: { name: 'blind_index', status: 'not_configured' },
          transients: { name: 'transients', status: 'not_configured' },
          minor_bodies: { name: 'minor_bodies', status: 'not_configured' },
        },
        features: {
          object_association: false,
          object_name_search: false,
          stellar_name_search: false,
          hinted_solve: false,
          blind_solve: false,
          transient_annotations: false,
          minor_body_annotations: false,
        },
      },
      error: null,
      status: 'ready',
    })
  ),
  http.get('/api/astrometry/catalogs/install', () =>
    HttpResponse.json({
      success: true,
      data: {
        started: false,
        progress: {
          running: false,
          phase: 'idle',
          message: 'No catalog installation has run.',
          files_completed: 0,
          files_total: 0,
        },
      },
      error: null,
      status: 'ready',
    })
  ),
  http.get('/api/db/:dbId/cache-progress', () =>
    HttpResponse.json({
      success: true,
      data: { is_refreshing: false, stage: 'idle' },
      error: null,
      status: 'ready',
    })
  ),
  http.get('/api/wbpp/activity', () =>
    HttpResponse.json({
      success: true,
      data: { running: [], queued: [] },
      error: null,
      status: 'ready',
    })
  ),
  http.get('/api/stack-activity', () =>
    HttpResponse.json({
      success: true,
      data: { schema_version: 1, active: [] },
      error: null,
      status: 'ready',
    })
  ),
];
