// The planner: rigs, plans, framing, activation, nights and collaborations.

import type { RigWeather, WeatherObservation } from '../types';
import type {
  CollaborationAction,
  CollaborationConnection,
  CollaborationReply,
  CollaborationWorkReply,
  CollaborationWorkInput,
  CollaborationBackgroundInput,
  CollaborationBackgroundReply,
} from '../types';
import type {
  NightMarkEdit,
  NightMarks,
  NightMarkScope,
  NightOverride,
  NightOverridesNight,
  NightReview,
  NightPlans,
  NightPlansRequest,
  TsChanges,
} from '../types';
import type {
  DirectorAdoptionPlan,
  DirectorAdoptionReport,
  DirectorCollection,
  DirectorCutoutRequest,
  DirectorCutoutResult,
  DirectorDiscovery,
  DirectorFramingDraft,
  DirectorFramingDraftView,
  DirectorFramingPreview,
  DirectorFramingRequest,
  DirectorIdentity,
  DirectorIdentityPage,
  DirectorMappingPage,
  DirectorFeasibility,
  DirectorMosaicPreview,
  DirectorResolvedName,
  DirectorSkyMarks,
  DirectorSkyMarksQuery,
  DirectorActivation,
  DirectorActivationPushReport,
  DirectorActivationReport,
  DirectorPlanDraft,
  DirectorPlanList,
  DirectorPlanView,
  DirectorRigStatusView,
  DirectorRigSummary,
  DirectorRigProfileSummary,
  DirectorTemplateList,
  DirectorStatus,
  DirectorRigPlan,
  DirectorRigProfileEdit,
  DirectorRigProfileView,
  DirectorRigReport,
  DirectorSurvey,
  DirectorNameSearch,
  DirectorLibraryTemplate,
  DirectorAttached,
  DirectorTakenValues,
  DirectorRigScheduling,
  DirectorDarkHours,
  DirectorPlanProgress,
  DirectorPlanDeletion,
  DirectorPlanDeletionOutcome,
  DirectorCollaborationLeave,
  DirectorCollaborationLeft,
} from '../types';
import type { ApiResponse } from '../types';
import { getApi } from '../http';

export const directorApi = {
  getTransfers: async (): Promise<import('../types').TransferActivity> => {
    const api = await getApi();
    const result = await api.get<ApiResponse<import('../types').TransferActivity>>('/director/v1/transfers');
    if (!result.data.data) throw new Error(result.data.error || 'Could not load transfers');
    return result.data.data;
  },
  getCollaborationConnections: async (rig: string): Promise<CollaborationConnection[]> => {
    const api = await getApi();
    const result = await api.get<ApiResponse<CollaborationConnection[]>>(`/director/v1/rigs/${encodeURIComponent(rig)}/collaboration`);
    if (!result.data.data) throw new Error(result.data.error || 'Could not load collaboration connections');
    return result.data.data;
  },
  collaborationWork: async <I extends CollaborationWorkInput>(id: string, input: I): Promise<CollaborationWorkReply<I['operation']>> => {
    const api = await getApi();
    const result = await api.post<ApiResponse<CollaborationWorkReply<I['operation']>>>(`/director/v1/collaboration/${encodeURIComponent(id)}/work`, input);
    if (!result.data.data) throw new Error(result.data.error || 'Collaboration request failed');
    return result.data.data;
  },
  collaborationBackground: async (id: string, input: CollaborationBackgroundInput): Promise<CollaborationBackgroundReply> => {
    const api = await getApi();
    const result = await api.post<ApiResponse<CollaborationBackgroundReply>>(`/director/v1/collaboration/${encodeURIComponent(id)}/work`, input);
    if (!result.data.data) throw new Error(result.data.error || 'Background refresh request failed');
    return result.data.data;
  },
  createCollaborationConnection: async (rig: string, input: { id: string; server_url: string; name: string; allow_loopback_http: boolean }): Promise<CollaborationConnection> => {
    const api = await getApi();
    const result = await api.post<ApiResponse<CollaborationConnection>>(`/director/v1/rigs/${encodeURIComponent(rig)}/collaboration`, input);
    if (!result.data.data) throw new Error(result.data.error || 'Could not save collaboration connection');
    return result.data.data;
  },
  collaborationAction: async (id: string, action: CollaborationAction, code?: string): Promise<CollaborationReply | CollaborationConnection> => {
    const api = await getApi();
    const result = await api.post<ApiResponse<CollaborationReply | CollaborationConnection>>(`/director/v1/collaboration/${encodeURIComponent(id)}/${action}`, code === undefined ? {} : { code });
    if (!result.data.data) throw new Error(result.data.error || 'Collaboration request failed');
    return result.data.data;
  },
  getDirectorStatus: async (): Promise<DirectorStatus> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<DirectorStatus>>('/director/v1/status');
    if (!data.data) throw new Error(data.error || 'Failed to load Director status');
    return data.data;
  },

  discoverDirectorCatalog: async (slug: string): Promise<DirectorDiscovery> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<DirectorDiscovery>>(`/director/v1/catalogs/${encodeURIComponent(slug)}/discovery`);
    if (!data.data) throw new Error(data.error || 'Failed to inspect catalog');
    return data.data;
  },
  getDirectorMappings: async (slug: string, after?: string): Promise<DirectorMappingPage> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<DirectorMappingPage>>(`/director/v1/catalogs/${encodeURIComponent(slug)}/mappings`, { params: { after, limit: 256 } });
    if (!data.data) throw new Error(data.error || 'Failed to load catalog mappings');
    return data.data;
  },
  previewDirectorAdoption: async (slug: string, plan: DirectorAdoptionPlan): Promise<DirectorAdoptionReport> => {
    const api = await getApi();
    const { data } = await api.post<ApiResponse<DirectorAdoptionReport>>(`/director/v1/catalogs/${encodeURIComponent(slug)}/adoption/preview`, plan);
    if (!data.data) throw new Error(data.error || 'Failed to preview mappings');
    return data.data;
  },
  previewDirectorRig: async (slug: string, plan: DirectorRigPlan): Promise<DirectorRigReport> => {
    const api = await getApi();
    const { data } = await api.post<ApiResponse<DirectorRigReport>>(`/director/v1/catalogs/${encodeURIComponent(slug)}/rig/preview`, plan);
    if (!data.data) throw new Error(data.error || 'Failed to preview database rig');
    return data.data;
  },
  applyDirectorRig: async (slug: string, plan: DirectorRigPlan, preview_digest: string): Promise<DirectorRigReport> => {
    const api = await getApi();
    const { data } = await api.post<ApiResponse<DirectorRigReport>>(`/director/v1/catalogs/${encodeURIComponent(slug)}/rig/apply`, { plan, preview_digest });
    if (!data.data) throw new Error(data.error || 'Failed to enable database planning');
    return data.data;
  },
  /** What removing a database deletes from Director; `null` when it has no rig. */
  getDirectorRigRemoval: async (slug: string): Promise<import('../types').DirectorRigRemoval | null> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<{ removal: import('../types').DirectorRigRemoval | null }>>(`/director/v1/catalogs/${encodeURIComponent(slug)}/rig/removal`);
    if (!data.data) throw new Error(data.error || 'Failed to read what removing this database deletes');
    return data.data.removal;
  },
  getDirectorPlugin: async (slug: string): Promise<import('../types').DirectorPluginView> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<import('../types').DirectorPluginView>>(`/director/v1/catalogs/${encodeURIComponent(slug)}/rig/plugin`);
    if (!data.data) throw new Error(data.error || 'Failed to load the Director plugin');
    return data.data;
  },
  /** One-time code for the Director plugin; Sync uses its own. */
  issueDirectorPairingCode: async (rig: string, scope: { coordinator_instance_id: string; catalog_id: string }): Promise<{ pairing_token: string; expires_at_ms: number }> => {
    const api = await getApi();
    const { data } = await api.post<ApiResponse<{ pairing_token: string; expires_at_ms: number }>>(`/director/v1/rigs/${encodeURIComponent(rig)}/pairing-token`, scope);
    if (!data.data) throw new Error(data.error || 'Failed to generate a Director pairing code');
    return data.data;
  },
  removeDirectorClient: async (rig: string, client: string): Promise<void> => {
    const api = await getApi();
    await api.delete(`/director/v1/rigs/${encodeURIComponent(rig)}/clients/${encodeURIComponent(client)}`);
  },
  saveDirectorWorkPolicy: async (rig: string, change: { coordinator_instance_id: string; expected_revision: number; policy: import('../types').DirectorWorkPolicy }): Promise<void> => {
    const api = await getApi();
    await api.put(`/director/v1/rigs/${encodeURIComponent(rig)}/workload-policy`, change);
  },
  /** Close work whose plugin was removed, so the rig can take work again. */
  closeDirectorWork: async (rig: string, allocation: string, scope: { coordinator_instance_id: string; catalog_id: string }): Promise<void> => {
    const api = await getApi();
    await api.post(`/director/v1/rigs/${encodeURIComponent(rig)}/workloads/${encodeURIComponent(allocation)}/close`, scope);
  },
  getDirectorRigProfile: async (slug: string): Promise<DirectorRigProfileView> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<DirectorRigProfileView>>(`/director/v1/catalogs/${encodeURIComponent(slug)}/rig/profile`);
    if (!data.data) throw new Error(data.error || 'Failed to load rig profile');
    return data.data;
  },

  saveDirectorRigProfile: async (slug: string, edit: DirectorRigProfileEdit): Promise<DirectorRigProfileView> => {
    const api = await getApi();
    const { data } = await api.put<ApiResponse<DirectorRigProfileView>>(`/director/v1/catalogs/${encodeURIComponent(slug)}/rig/profile`, edit);
    if (!data.data) throw new Error(data.error || 'Failed to save rig profile');
    return data.data;
  },

  getDirectorSiteProfile: async (site: string): Promise<import('../types').DirectorSiteProfileView> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<import('../types').DirectorSiteProfileView>>(`/director/v1/sites/${encodeURIComponent(site)}/profile`);
    if (!data.data) throw new Error(data.error || 'Failed to load the site');
    return data.data;
  },

  saveDirectorSiteProfile: async (site: string, edit: import('../types').DirectorSiteProfileEdit): Promise<import('../types').DirectorSiteProfileView> => {
    const api = await getApi();
    const { data } = await api.put<ApiResponse<import('../types').DirectorSiteProfileView>>(`/director/v1/sites/${encodeURIComponent(site)}/profile`, edit);
    if (!data.data) throw new Error(data.error || 'Failed to save the site');
    return data.data;
  },

  getSiteForecast: async (site: string): Promise<import('../types').SiteForecastView> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<import('../types').SiteForecastView>>(`/director/v1/sites/${encodeURIComponent(site)}/forecast`);
    if (!data.data) throw new Error(data.error || "Failed to load the site's forecast");
    return data.data;
  },

  /** Ask the site's provider now. A failed ask still answers, with the error in its status. */
  refreshSiteForecast: async (site: string): Promise<import('../types').SiteForecastView> => {
    const api = await getApi();
    const { data } = await api.post<ApiResponse<import('../types').SiteForecastView>>(`/director/v1/sites/${encodeURIComponent(site)}/forecast/refresh`);
    if (!data.data) throw new Error(data.error || "Failed to fetch the site's forecast");
    return data.data;
  },

  /** Read N.I.N.A. `.hrz` text into a horizon; nothing is stored. */
  parseDirectorHorizon: async (text: string): Promise<import('../types').DirectorHorizon> => {
    const api = await getApi();
    const { data } = await api.post<ApiResponse<import('../types').DirectorHorizon>>('/director/v1/horizons/parse', { text });
    if (!data.data) throw new Error(data.error || 'Failed to read the horizon file');
    return data.data;
  },

  getDirectorSurveys: async (): Promise<DirectorSurvey[]> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<DirectorSurvey[]>>('/director/v1/sky/surveys');
    if (!data.data) throw new Error(data.error || 'Failed to load surveys');
    return data.data;
  },

  /** One survey image. 202 and 502 are answers, not errors: the view polls or explains. */
  fetchDirectorCutout: async (request: DirectorCutoutRequest, signal?: AbortSignal): Promise<DirectorCutoutResult> => {
    const api = await getApi();
    // Bytes, not a Blob: the browser and the test runner both hand those back
    // without touching a stream, and the JSON answers decode from the same buffer.
    const response = await api.get<ArrayBuffer>('/director/v1/sky/cutout', {
      params: request, responseType: 'arraybuffer', signal, validateStatus: status => status === 200 || status === 202 || status === 502,
    });
    const type = String(response.headers['content-type'] ?? 'image/jpeg');
    if (response.status === 200) return { state: 'ready', blob: new Blob([response.data], { type }) };
    if (response.status === 202) return { state: 'generating' };
    let error = 'Survey image is unavailable';
    try { error = (JSON.parse(new TextDecoder().decode(response.data)) as ApiResponse<unknown>).error || error; } catch { /* keep the default */ }
    return { state: 'failed', error };
  },

  previewDirectorFraming: async (request: DirectorFramingRequest): Promise<DirectorFramingPreview> => {
    const api = await getApi();
    const { data } = await api.post<ApiResponse<DirectorFramingPreview>>('/director/v1/framing/preview', request);
    if (!data.data) throw new Error(data.error || 'Failed to compute framing');
    return data.data;
  },

  getDirectorFramingDraft: async (projectId: string): Promise<DirectorFramingDraftView> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<DirectorFramingDraftView>>(`/director/v1/projects/${encodeURIComponent(projectId)}/framing`);
    if (!data.data) throw new Error(data.error || 'Failed to load framing');
    return data.data;
  },

  saveDirectorFramingDraft: async (draft: DirectorFramingDraft): Promise<DirectorFramingDraftView> => {
    const api = await getApi();
    const { data } = await api.put<ApiResponse<DirectorFramingDraftView>>(`/director/v1/projects/${encodeURIComponent(draft.project_id)}/framing`, draft);
    if (!data.data) throw new Error(data.error || 'Failed to save framing');
    return data.data;
  },

  getDirectorRigProfiles: async (): Promise<DirectorRigProfileSummary[]> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<DirectorRigProfileSummary[]>>('/director/v1/rigs/profiles');
    if (!data.data) throw new Error(data.error || 'Failed to load rig profiles');
    return data.data;
  },

  getDirectorTemplates: async (slug: string): Promise<DirectorTemplateList> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<DirectorTemplateList>>(`/director/v1/catalogs/${encodeURIComponent(slug)}/templates`);
    if (!data.data) throw new Error(data.error || 'Failed to load exposure templates');
    return data.data;
  },

  getDirectorTemplateLibrary: async (): Promise<DirectorLibraryTemplate[]> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<DirectorLibraryTemplate[]>>('/director/v1/templates');
    if (!data.data) throw new Error(data.error || 'Failed to load the template library');
    return data.data;
  },

  saveDirectorLibraryTemplate: async (template: Omit<DirectorLibraryTemplate, 'bandpass'>): Promise<DirectorLibraryTemplate> => {
    const api = await getApi();
    // Read models also carry a derived bandpass; never send it to the strict draft API.
    const payload = {
      id: template.id, revision: template.revision, name: template.name,
      filter_name: template.filter_name, gain: template.gain, offset: template.offset,
      bin: template.bin, readout_mode: template.readout_mode,
      default_exposure_seconds: template.default_exposure_seconds,
      moon: template.moon, dither_every: template.dither_every ?? null,
      moonlight_limit: template.moonlight_limit ?? null,
      updated_at_ms: template.updated_at_ms,
    };
    const { data } = await api.put<ApiResponse<DirectorLibraryTemplate>>(`/director/v1/templates/${encodeURIComponent(template.id)}`, payload);
    if (!data.data) throw new Error(data.error || 'Failed to save the template');
    return data.data;
  },

  deleteDirectorLibraryTemplate: async (id: string, revision: number): Promise<void> => {
    const api = await getApi();
    const { data } = await api.delete<ApiResponse<{ deleted: boolean }>>(`/director/v1/templates/${encodeURIComponent(id)}`, { params: { revision } });
    if (!data.data) throw new Error(data.error || 'Failed to delete the template');
  },

  /** What deleting a plan would delete, and why it cannot be, if so. */
  getDirectorPlanDeletion: async (projectId: string): Promise<DirectorPlanDeletion> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<DirectorPlanDeletion>>(`/director/v1/projects/${encodeURIComponent(projectId)}/deletion`);
    if (!data.data) throw new Error(data.error || 'Failed to read what deleting the plan removes');
    return data.data;
  },

  /** Delete a plan and its project in each database, as previewed. */
  deleteDirectorPlan: async (projectId: string, digests: Record<string, string>): Promise<DirectorPlanDeletionOutcome> => {
    const api = await getApi();
    const { data } = await api.post<ApiResponse<DirectorPlanDeletionOutcome>>(
      `/director/v1/projects/${encodeURIComponent(projectId)}/deletion`, { digests });
    if (!data.data) throw new Error(data.error || 'Failed to delete the plan');
    return data.data;
  },

  /** What leaving the plan's collaboration removes and keeps. */
  getDirectorCollaborationLeave: async (projectId: string): Promise<DirectorCollaborationLeave> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<DirectorCollaborationLeave>>(`/director/v1/projects/${encodeURIComponent(projectId)}/collaboration/leave`);
    if (!data.data) throw new Error(data.error || 'Failed to read what leaving the collaboration removes');
    return data.data;
  },

  /** Leave the plan's collaboration: the plan becomes a plan of its own. */
  leaveDirectorCollaboration: async (projectId: string): Promise<DirectorCollaborationLeft> => {
    const api = await getApi();
    const { data } = await api.post<ApiResponse<DirectorCollaborationLeft>>(
      `/director/v1/projects/${encodeURIComponent(projectId)}/collaboration/leave`, {});
    if (!data.data) throw new Error(data.error || 'Failed to leave the collaboration');
    return data.data;
  },

  /** Move every database link of another plan onto this one and retire it. */
  attachDirectorProject: async (projectId: string, fromProjectId: string): Promise<DirectorAttached> => {
    const api = await getApi();
    const { data } = await api.post<ApiResponse<DirectorAttached>>(`/director/v1/projects/${encodeURIComponent(projectId)}/attach`, { from_project_id: fromProjectId });
    if (!data.data) throw new Error(data.error || 'Failed to attach the project');
    return data.data;
  },

  /** Give one database's project a plan of its own again. `dropRigWork`
   *  confirms that the plan's work for that database's rig goes with it;
   *  without it a plan that has some answers 409 saying what would go. */
  detachDirectorProject: async (projectId: string, catalogSlug: string, sourceProjectGuid: string, name: string, dropRigWork = false): Promise<DirectorIdentity> => {
    const api = await getApi();
    const { data } = await api.post<ApiResponse<DirectorIdentity>>(`/director/v1/projects/${encodeURIComponent(projectId)}/detach`, { catalog_slug: catalogSlug, source_project_guid: sourceProjectGuid, name, drop_rig_work: dropRigWork });
    if (!data.data) throw new Error(data.error || 'Failed to detach the project');
    return data.data;
  },

  getObservingDefaults: async (): Promise<import('../types').ObservingDefaults> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<import('../types').ObservingDefaults>>('/director/v1/preferences');
    if (!data.data) throw new Error(data.error || 'Failed to load observing defaults');
    return data.data;
  },
  getObservingSettings: async (scope: import('../types').PreferenceScope, id: string): Promise<import('../types').ObservingSettings> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<import('../types').ObservingSettings>>(`/director/v1/preferences/${scope}/${encodeURIComponent(id)}`);
    if (!data.data) throw new Error(data.error || 'Failed to load observing preferences');
    return data.data;
  },
  saveObservingSettings: async (settings: import('../types').ObservingSettings): Promise<import('../types').ObservingSettings> => {
    const api = await getApi();
    const { data } = await api.put<ApiResponse<import('../types').ObservingSettings>>(`/director/v1/preferences/${settings.scope}/${encodeURIComponent(settings.scope_id)}`, settings);
    if (!data.data) throw new Error(data.error || 'Failed to save observing preferences');
    return data.data;
  },
  getEffectiveObserving: async (rig: string, project?: string): Promise<import('../types').EffectiveObserving> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<import('../types').EffectiveObserving>>(`/director/v1/rigs/${encodeURIComponent(rig)}/preferences`, { params: { project_id: project } });
    if (!data.data) throw new Error(data.error || 'Failed to resolve observing preferences');
    return data.data;
  },
  getDirectorPlan: async (projectId: string): Promise<DirectorPlanView> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<DirectorPlanView>>(`/director/v1/projects/${encodeURIComponent(projectId)}/plan`);
    if (!data.data) throw new Error(data.error || 'Failed to load plan');
    return data.data;
  },

  saveDirectorPlan: async (plan: DirectorPlanDraft): Promise<DirectorPlanView> => {
    const api = await getApi();
    const { data } = await api.put<ApiResponse<DirectorPlanView>>(`/director/v1/projects/${encodeURIComponent(plan.project_id)}/plan`, plan);
    if (!data.data) throw new Error(data.error || 'Failed to save plan');
    return data.data;
  },

  /** Each rig's frames per objective, read from its Target Scheduler database. */
  getDirectorPlanProgress: async (projectId: string): Promise<DirectorPlanProgress> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<DirectorPlanProgress>>(`/director/v1/projects/${encodeURIComponent(projectId)}/plan/progress`);
    if (!data.data) throw new Error(data.error || 'Failed to load plan progress');
    return data.data;
  },

  /** What each rig's accepted narrowband frames are worth under a dark sky. */
  getDirectorDarkHours: async (projectId: string): Promise<DirectorDarkHours> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<DirectorDarkHours>>(`/director/v1/projects/${encodeURIComponent(projectId)}/plan/dark-hours`);
    if (!data.data) throw new Error(data.error || 'Failed to load dark-equivalent hours');
    return data.data;
  },

  getDirectorActivation: async (projectId: string): Promise<DirectorActivation | null> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<{ activation: DirectorActivation | null }>>(`/director/v1/projects/${encodeURIComponent(projectId)}/activation`);
    if (!data.data) throw new Error(data.error || 'Failed to load activation');
    return data.data.activation;
  },

  /** What an activation would change, worked out on a copy of each rig
   *  database's planning tables: never written, never locked. */
  checkDirectorActivation: async (projectId: string): Promise<DirectorActivationReport> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<DirectorActivationReport>>(`/director/v1/projects/${encodeURIComponent(projectId)}/activation/check`);
    if (!data.data) throw new Error(data.error || 'Failed to check activation');
    return data.data;
  },

  /** Take one rig's Target Scheduler values into the saved plan, under the
   *  draft revisions last seen. */
  takeTargetSchedulerValues: async (projectId: string, rigId: string, planRevision: number, framingRevision: number): Promise<DirectorTakenValues> => {
    const api = await getApi();
    const { data } = await api.post<ApiResponse<DirectorTakenValues>>(`/director/v1/projects/${encodeURIComponent(projectId)}/plan/take-target-scheduler`, { rig_id: rigId, plan_revision: planRevision, framing_revision: framingRevision });
    if (!data.data) throw new Error(data.error || "Failed to take Target Scheduler's values");
    return data.data;
  },

  /** A rig's scheduling limits against every project in its database: read only. */
  getRigScheduling: async (rigId: string): Promise<DirectorRigScheduling> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<DirectorRigScheduling>>(`/director/v1/rigs/${encodeURIComponent(rigId)}/scheduling`);
    if (!data.data) throw new Error(data.error || 'Failed to compare the rig limits');
    return data.data;
  },

  /** Write the reviewed limits; refused with 409 when anything changed since. */
  applyRigScheduling: async (rigId: string, digest: string): Promise<DirectorRigScheduling> => {
    const api = await getApi();
    const { data } = await api.post<ApiResponse<DirectorRigScheduling>>(`/director/v1/rigs/${encodeURIComponent(rigId)}/scheduling/apply`, { digest });
    if (!data.data) throw new Error(data.error || 'Failed to apply the rig limits');
    return data.data;
  },

  getCollaborationActivation: async (projectId: string): Promise<import('../types').CollaborationActivationContext> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<import('../types').CollaborationActivationContext>>(`/director/v1/projects/${encodeURIComponent(projectId)}/activation/collaboration`);
    if (!data.data) throw new Error(data.error || 'Failed to load collaboration assignments');
    return data.data;
  },

  previewDirectorActivation: async (projectId: string, collaboration?: import('../types').CollaborationVisit[]): Promise<DirectorActivationReport> => {
    const api = await getApi();
    const { data } = await api.post<ApiResponse<DirectorActivationReport>>(`/director/v1/projects/${encodeURIComponent(projectId)}/activation/preview`, collaboration?.length ? { collaboration } : {});
    if (!data.data) throw new Error(data.error || 'Failed to preview activation');
    return data.data;
  },

  applyDirectorActivation: async (projectId: string, preview_digest: string, collaboration?: import('../types').CollaborationVisit[]): Promise<DirectorActivationReport> => {
    const api = await getApi();
    const { data } = await api.post<ApiResponse<DirectorActivationReport>>(`/director/v1/projects/${encodeURIComponent(projectId)}/activation/apply`, { preview_digest, ...(collaboration?.length ? { collaboration } : {}) });
    if (!data.data) throw new Error(data.error || 'Failed to apply activation');
    return data.data;
  },

  getDirectorMosaic: async (projectId: string): Promise<DirectorMosaicPreview> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<DirectorMosaicPreview>>(`/director/v1/projects/${encodeURIComponent(projectId)}/mosaic`);
    if (!data.data) throw new Error(data.error || 'Failed to load the mosaic preview');
    return data.data;
  },

  pushDirectorActivation: async (projectId: string): Promise<DirectorActivationPushReport> => {
    const api = await getApi();
    const { data } = await api.post<ApiResponse<DirectorActivationPushReport>>(`/director/v1/projects/${encodeURIComponent(projectId)}/activation/push`, {});
    if (!data.data) throw new Error(data.error || 'Failed to push the activation');
    return data.data;
  },

  getDirectorPlans: async (): Promise<DirectorPlanList> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<DirectorPlanList>>('/director/v1/plans');
    if (!data.data) throw new Error(data.error || 'Failed to load plans');
    return data.data;
  },

  getDirectorRigSummary: async (): Promise<DirectorRigSummary[]> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<DirectorRigSummary[]>>('/director/v1/rigs/summary');
    if (!data.data) throw new Error(data.error || 'Failed to load rig status');
    return data.data;
  },

  getDirectorRigStatuses: async (): Promise<DirectorRigStatusView[]> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<DirectorRigStatusView[]>>('/director/v1/rigs/status');
    if (!data.data) throw new Error(data.error || 'Failed to load rig status');
    return data.data;
  },

  getDirectorWeather: async (rig: string): Promise<RigWeather> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<RigWeather>>(`/director/v1/rigs/${encodeURIComponent(rig)}/weather`);
    if (!data.data) throw new Error(data.error || 'Failed to load rig weather');
    return data.data;
  },

  getDirectorWeatherHistory: async (rig: string): Promise<WeatherObservation[]> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<WeatherObservation[]>>(`/director/v1/rigs/${encodeURIComponent(rig)}/weather/history`);
    if (!data.data) throw new Error(data.error || 'Failed to load weather history');
    return data.data;
  },

  getDirectorSkyMarks: async (query: DirectorSkyMarksQuery): Promise<DirectorSkyMarks> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<DirectorSkyMarks>>('/director/v1/sky/objects', { params: query });
    if (!data.data) throw new Error(data.error || 'Sky marks could not be loaded');
    return data.data;
  },

  searchDirectorNames: async (q: string, online = false): Promise<DirectorNameSearch> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<DirectorNameSearch>>('/director/v1/sky/search', { params: online ? { q, online: true } : { q } });
    if (!data.data) throw new Error(data.error || 'Name search failed');
    return data.data;
  },

  resolveDirectorName: async (name: string): Promise<DirectorResolvedName> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<DirectorResolvedName>>('/director/v1/sky/resolve', { params: { name } });
    if (!data.data) throw new Error(data.error || 'Name could not be resolved');
    return data.data;
  },

  /** When each rig the plan is activated on finishes it, by its own schedule. */
  getDirectorProjection: async (projectId: string, request: { nights?: number; start_ms?: number } = {}): Promise<import('../types').DirectorProjection> => {
    const api = await getApi();
    const { data } = await api.post<ApiResponse<import('../types').DirectorProjection>>(`/director/v1/projects/${encodeURIComponent(projectId)}/projection`, request);
    if (!data.data) throw new Error(data.error || 'Failed to project the plan');
    return data.data;
  },

  getDirectorFeasibility: async (projectId: string, request: {
    target_name?: string; panel_center?: { ra_degrees: number; dec_degrees: number };
    rig_panel_centers?: Record<string, { ra_degrees: number; dec_degrees: number }>;
    nights?: number; center?: { ra_degrees: number; dec_degrees: number }; rig_centers?: Record<string, { ra_degrees: number; dec_degrees: number }>; start_ms?: number }): Promise<DirectorFeasibility> => {
    const api = await getApi();
    const { data } = await api.post<ApiResponse<DirectorFeasibility>>(`/director/v1/projects/${encodeURIComponent(projectId)}/feasibility`, request);
    if (!data.data) throw new Error(data.error || 'Failed to compute feasibility');
    return data.data;
  },

  /** What tonight's moonlight costs each narrowband filter of a rig. */
  getDirectorMoonlight: async (rigId: string, request: import('../types').DirectorMoonlightRequest): Promise<import('../types').DirectorMoonlight> => {
    const api = await getApi();
    const { data } = await api.post<ApiResponse<import('../types').DirectorMoonlight>>(`/director/v1/rigs/${encodeURIComponent(rigId)}/moonlight`, request);
    if (!data.data) throw new Error(data.error || 'Failed to compute the cost of moonlight');
    return data.data;
  },

  /** `signal` cancels the request: the server stops measuring for it. */
  getDirectorVisibleSky: async (request: import('../types').DirectorVisibleSkyRequest, signal?: AbortSignal): Promise<import('../types').DirectorVisibleSky> => {
    const api = await getApi();
    const { data } = await api.post<ApiResponse<import('../types').DirectorVisibleSky>>('/director/v1/sky/visible-region', request, { signal });
    if (!data.data) throw new Error(data.error || 'Failed to work out the visible sky');
    return data.data;
  },

  getDirectorVisiblePlaces: async (request: import('../types').DirectorVisiblePlacesRequest, signal?: AbortSignal): Promise<import('../types').DirectorVisiblePlaces> => {
    const api = await getApi();
    const { data } = await api.post<ApiResponse<import('../types').DirectorVisiblePlaces>>('/director/v1/sky/visible-places', request, { signal });
    if (!data.data) throw new Error(data.error || 'Failed to count the nights in view');
    return data.data;
  },

  getNightPlans: async (request: NightPlansRequest): Promise<NightPlans> => {
    const api = await getApi();
    const { data } = await api.post<ApiResponse<NightPlans>>('/director/v1/night-plans', request);
    if (!data.data) throw new Error(data.error || 'Night plans could not be computed');
    return data.data;
  },

  getNightMarks: async (scope: NightMarkScope, id: string, from: string, to: string): Promise<NightMarks> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<NightMarks>>('/director/v1/night-availability', { params: { scope, id, from, to } });
    if (!data.data) throw new Error(data.error || 'Night marks could not be loaded');
    return data.data;
  },

  saveNightMarks: async (scope: NightMarkScope, id: string, expected_revision: number, marks: NightMarkEdit[]): Promise<NightMarks> => {
    const api = await getApi();
    const { data } = await api.put<ApiResponse<NightMarks>>(`/director/v1/night-availability/${scope}/${encodeURIComponent(id)}`, { expected_revision, marks });
    if (!data.data) throw new Error(data.error || 'The marks could not be saved');
    return data.data;
  },

  clearNightMarks: async (scope: NightMarkScope, id: string, expected_revision: number, dates: string[]): Promise<{ revision: number }> => {
    const api = await getApi();
    const { data } = await api.delete<ApiResponse<{ revision: number }>>(`/director/v1/night-availability/${scope}/${encodeURIComponent(id)}`, { data: { expected_revision, dates } });
    if (!data.data) throw new Error(data.error || 'The marks could not be cleared');
    return data.data;
  },

  getNightReview: async (rig: string, date: string): Promise<NightReview> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<NightReview>>(`/director/v1/rigs/${encodeURIComponent(rig)}/night-review/${encodeURIComponent(date)}`);
    if (!data.data) throw new Error(data.error || "The night's review could not be loaded");
    return data.data;
  },

  getNightOverrides: async (rig: string, date: string): Promise<NightOverridesNight> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<NightOverridesNight>>(`/director/v1/rigs/${encodeURIComponent(rig)}/night-overrides/${encodeURIComponent(date)}`);
    if (!data.data) throw new Error(data.error || "The night's overrides could not be loaded");
    return data.data;
  },

  saveNightOverrides: async (rig: string, date: string, expected_revision: number, entries: NightOverride[]): Promise<NightOverridesNight> => {
    const api = await getApi();
    const { data } = await api.put<ApiResponse<NightOverridesNight>>(`/director/v1/rigs/${encodeURIComponent(rig)}/night-overrides/${encodeURIComponent(date)}`, { expected_revision, entries });
    if (!data.data) throw new Error(data.error || 'The overrides could not be saved');
    return data.data;
  },

  clearNightOverrides: async (rig: string, date: string, expected_revision: number): Promise<NightOverridesNight> => {
    const api = await getApi();
    const { data } = await api.delete<ApiResponse<NightOverridesNight>>(`/director/v1/rigs/${encodeURIComponent(rig)}/night-overrides/${encodeURIComponent(date)}`, { data: { expected_revision } });
    if (!data.data) throw new Error(data.error || 'The overrides could not be cleared');
    return data.data;
  },

  saveTargetSchedulerChanges: async (rig: string, changes: TsChanges): Promise<{ files: string[]; projects: number; targets: number }> => {
    const api = await getApi();
    const { data } = await api.put<ApiResponse<{ files: string[]; projects: number; targets: number }>>(`/director/v1/rigs/${encodeURIComponent(rig)}/target-scheduler`, changes);
    if (!data.data) throw new Error(data.error || "Target Scheduler's settings could not be saved");
    return data.data;
  },

  applyDirectorAdoption: async (slug: string, plan: DirectorAdoptionPlan, preview_digest: string): Promise<DirectorAdoptionReport> => {
    const api = await getApi();
    const { data } = await api.post<ApiResponse<DirectorAdoptionReport>>(`/director/v1/catalogs/${encodeURIComponent(slug)}/adoption/apply`, { plan, preview_digest });
    if (!data.data) throw new Error(data.error || 'Failed to apply mappings');
    return data.data;
  },

  getDirectorIdentities: async (
    collection: DirectorCollection, after?: string,
  ): Promise<DirectorIdentityPage> => {
    const api = await getApi();
    const { data } = await api.get<ApiResponse<DirectorIdentityPage>>(`/director/v1/${collection}`, {
      params: { limit: 64, after },
    });
    if (!data.data) throw new Error(data.error || 'Failed to load Director records');
    return data.data;
  },

  createDirectorIdentity: async (
    collection: DirectorCollection, request: { id: string; name: string },
  ): Promise<DirectorIdentity> => {
    const api = await getApi();
    const { data } = await api.post<ApiResponse<DirectorIdentity>>(`/director/v1/${collection}`, request);
    if (!data.data) throw new Error(data.error || 'Failed to create Director record');
    return data.data;
  },

  renameDirectorIdentity: async (
    collection: DirectorCollection, id: string, request: { expected_revision: number; name: string },
  ): Promise<DirectorIdentity> => {
    const api = await getApi();
    const { data } = await api.patch<ApiResponse<DirectorIdentity>>(
      `/director/v1/${collection}/${encodeURIComponent(id)}`, request,
    );
    if (!data.data) throw new Error(data.error || 'Failed to rename Director record');
    return data.data;
  },
};
