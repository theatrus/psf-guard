// Projects, targets, exposure plans and templates, and overall statistics.

import type {
  ProjectMosaic,
  ProjectMosaicResponse,
  ProjectProcessingSettings,
  TargetComet,
  ApiResponse,
  Project,
  Target,
  TargetNavigation,
  ProjectOverview,
  TargetOverview,
  ProjectSchedulerDetails,
  DeletedProject,
  ProjectRemovalOutcome,
  ProjectRemovalPreview,
  SkyPosition,
  TargetPositionOutcome,
  TargetPositionPreview,
  TargetPositionsMoveTarget,
  TargetPositionsStatus,
  ProjectSchedulerUpdate,
  TargetSchedulerUpdate,
  CreateExposurePlanRequest,
  ExposurePlanDetails,
  ExposureTemplateDetails,
  UpdateExposureTemplateRequest,
  DeletedExposureTemplate,
  OverallStats,
  SkyCoverage,
} from '../types';
import { dbPath, getApi, withServerUrl } from '../http';

export const projectsApi = {
  /** Update a project's Target Scheduler fields. */
  updateProject: async (
    dbId: string,
    projectId: number,
    request: ProjectSchedulerUpdate | string
  ): Promise<void> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<{ updated: boolean }>>(
      dbPath(dbId, `/projects/${projectId}`),
      typeof request === 'string' ? { name: request } : request
    );
    if (!data.data) throw new Error(data.error || 'Failed to update project');
  },

  /** Rename a target and/or move it to another project (same profile). */
  updateTarget: async (
    dbId: string,
    targetId: number,
    req: TargetSchedulerUpdate
  ): Promise<void> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<{ updated: boolean }>>(
      dbPath(dbId, `/targets/${targetId}`),
      req
    );
    if (!data.data) throw new Error(data.error || 'Failed to update target');
  },

  /** Merge a project's targets and images into another project. */
  mergeProject: async (
    dbId: string,
    projectId: number,
    intoProjectId: number
  ): Promise<{ targets_moved: number; images_moved: number }> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<
      ApiResponse<{ targets_moved: number; images_moved: number }>
    >(dbPath(dbId, `/projects/${projectId}/merge`), { into_project_id: intoProjectId });
    if (!data.data) throw new Error(data.error || 'Failed to merge project');
    return data.data;
  },

  /** What deleting a project would take from its catalog. */
  /** Where a target's solved frames place it, and what moving it would change. */
  getTargetPositionFromFrames: async (dbId: string, targetId: number): Promise<TargetPositionPreview> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<TargetPositionPreview>>(
      dbPath(dbId, `/targets/${targetId}/position-from-frames`)
    );
    if (!data.data) throw new Error(data.error || 'Failed to read where the target\'s frames point');
    return data.data;
  },

  /** Move a target to where its frames point, as previewed; a changed target answers with a new preview. */
  moveTargetToFrames: async (
    dbId: string,
    targetId: number,
    from: SkyPosition | null,
    to: SkyPosition
  ): Promise<TargetPositionOutcome> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<TargetPositionOutcome>>(
      dbPath(dbId, `/targets/${targetId}/position-from-frames`),
      { from, to }
    );
    if (!data.data) throw new Error(data.error || 'Failed to move the target');
    return data.data;
  },

  /** Where the catalog's target position check or move stands, with the latest check. */
  getTargetPositions: async (dbId: string): Promise<TargetPositionsStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<TargetPositionsStatus>>(dbPath(dbId, '/target-positions'));
    if (!data.data) throw new Error(data.error || 'Failed to read the target position check');
    return data.data;
  },

  /** Measure every target with lights from its frames' plate solves. */
  checkTargetPositions: async (dbId: string): Promise<TargetPositionsStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<TargetPositionsStatus>>(dbPath(dbId, '/target-positions/check'));
    if (!data.data) throw new Error(data.error || 'Failed to check target positions');
    return data.data;
  },

  /** Move the targets the check listed to where their frames point. */
  moveTargetPositions: async (dbId: string, targets: TargetPositionsMoveTarget[]): Promise<TargetPositionsStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<TargetPositionsStatus>>(
      dbPath(dbId, '/target-positions/move'), { targets });
    if (!data.data) throw new Error(data.error || 'Failed to move the targets');
    return data.data;
  },

  /** Stop the target position check or move. */
  stopTargetPositions: async (dbId: string): Promise<TargetPositionsStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<TargetPositionsStatus>>(dbPath(dbId, '/target-positions/stop'));
    if (!data.data) throw new Error(data.error || 'Failed to stop the target position check');
    return data.data;
  },

  getProjectRemoval: async (dbId: string, projectId: number): Promise<ProjectRemovalPreview> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<ProjectRemovalPreview>>(
      dbPath(dbId, `/projects/${projectId}/removal`)
    );
    if (!data.data) throw new Error(data.error || 'Failed to read what deleting the project removes');
    return data.data;
  },

  /** Delete a project as previewed; a changed project answers with a new preview. */
  removeProject: async (dbId: string, projectId: number, digest: string): Promise<ProjectRemovalOutcome> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<ProjectRemovalOutcome>>(
      dbPath(dbId, `/projects/${projectId}/removal`),
      { digest }
    );
    if (!data.data) throw new Error(data.error || 'Failed to delete the project');
    return data.data;
  },

  /** Deleted projects that syncs and imports leave out, newest first. */
  getDeletedProjects: async (dbId: string): Promise<DeletedProject[]> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<DeletedProject[]>>(dbPath(dbId, '/deleted-projects'));
    if (!data.data) throw new Error(data.error || 'Failed to list deleted projects');
    return data.data;
  },

  /** Let the next sync or import add a deleted project back. */
  allowDeletedProjectBack: async (dbId: string, deletionId: number): Promise<void> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<{ allowed: boolean }>>(
      dbPath(dbId, `/deleted-projects/${deletionId}/allow`)
    );
    if (!data.data) throw new Error(data.error || 'Failed to allow the project back');
  },

  /** The database's projects. By default only those with captured frames,
   *  which is what image navigation offers; `withFrames: false` lists every
   *  project, including ones with no frames yet. */
  getProjects: async (dbId: string, { withFrames = true }: { withFrames?: boolean } = {}): Promise<Project[]> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<Project[]>>(
      dbPath(dbId, withFrames ? '/projects?with_frames=true' : '/projects')
    );
    // While the server first reads the database's files it answers "loading"
    // with no list. An empty list would read as a database with no projects.
    if (data.status === 'loading') throw new Error('The project list is still loading.');
    return data.data || [];
  },

  getTargets: async (dbId: string, projectId: number): Promise<Target[]> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<Target[]>>(
      dbPath(dbId, `/projects/${projectId}/targets`)
    );
    return data.data || [];
  },

  /** The project's mosaic panels, or `null` when it is not a mosaic. */
  getProjectMosaic: async (dbId: string, projectId: number): Promise<ProjectMosaic | null> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<ProjectMosaicResponse>>(
      dbPath(dbId, `/projects/${projectId}/mosaic`)
    );
    return data.data?.mosaic ?? null;
  },

  getTargetNavigation: async (dbId: string): Promise<TargetNavigation[]> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<TargetNavigation[]>>(
      dbPath(dbId, '/targets')
    );
    return data.data || [];
  },

  /** Whether a target is a comet, and which, for its stacks. */
  getTargetComet: async (dbId: string, targetId: number, signal?: AbortSignal): Promise<TargetComet> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<TargetComet>>(
      dbPath(dbId, `/targets/${targetId}/comet`), { signal }
    );
    if (!data.data) throw new Error(data.error || 'The target\'s comet could not be loaded');
    return data.data;
  },

  /** Mark a target as `comet`, or as not a comet with `null`. */
  setTargetComet: async (dbId: string, targetId: number, comet: string | null): Promise<TargetComet> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<TargetComet>>(
      dbPath(dbId, `/targets/${targetId}/comet`), { comet }
    );
    if (!data.data) throw new Error(data.error || 'The target\'s comet could not be saved');
    return data.data;
  },

  /** Remove a target's comet mark, so its name decides again. */
  forgetTargetComet: async (dbId: string, targetId: number): Promise<TargetComet> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.delete<ApiResponse<TargetComet>>(
      dbPath(dbId, `/targets/${targetId}/comet`)
    );
    if (!data.data) throw new Error(data.error || 'The target\'s comet mark could not be removed');
    return data.data;
  },

  getProjectProcessingSettings: async (
    dbId: string, projectId: number, signal?: AbortSignal
  ): Promise<ProjectProcessingSettings> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<ProjectProcessingSettings>>(
      dbPath(dbId, `/projects/${projectId}/processing-settings`), { signal }
    );
    if (!data.data) throw new Error(data.error || 'Project processing settings could not be loaded');
    return data.data;
  },

  updateProjectProcessingSettings: async (
    dbId: string, projectId: number, settings: ProjectProcessingSettings
  ): Promise<ProjectProcessingSettings> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<ProjectProcessingSettings>>(
      dbPath(dbId, `/projects/${projectId}/processing-settings`), settings
    );
    if (!data.data) throw new Error(data.error || 'Project processing settings could not be saved');
    return data.data;
  },

  getProjectsOverview: async (dbId: string): Promise<ProjectOverview[]> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<ProjectOverview[]>>(
      dbPath(dbId, '/projects/overview?with_frames=true')
    );
    return data.data || [];
  },

  getProjectScheduler: async (
    dbId: string,
    projectId: number
  ): Promise<ProjectSchedulerDetails> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<ProjectSchedulerDetails>>(
      dbPath(dbId, `/projects/${projectId}/scheduler`)
    );
    if (!data.data) throw new Error(data.error || 'Failed to load project schedule');
    return data.data;
  },

  createExposurePlan: async (
    dbId: string,
    targetId: number,
    request: CreateExposurePlanRequest
  ): Promise<ExposurePlanDetails> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<ExposurePlanDetails>>(
      dbPath(dbId, `/targets/${targetId}/exposure-plans`),
      request
    );
    if (!data.data) throw new Error(data.error || 'Failed to create exposure plan');
    return data.data;
  },

  updateExposurePlan: async (
    dbId: string,
    planId: number,
    request: { exposure: number; desired: number; enabled: boolean }
  ): Promise<void> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<{ updated: boolean }>>(
      dbPath(dbId, `/exposure-plans/${planId}`),
      request
    );
    if (!data.data) throw new Error(data.error || 'Failed to update exposure plan');
  },

  getExposureTemplates: async (dbId: string): Promise<ExposureTemplateDetails[]> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<ExposureTemplateDetails[]>>(
      dbPath(dbId, '/exposure-templates')
    );
    if (!data.data) throw new Error(data.error || 'Failed to load exposure templates');
    return data.data;
  },

  updateExposureTemplate: async (
    dbId: string,
    templateId: number,
    request: UpdateExposureTemplateRequest
  ): Promise<ExposureTemplateDetails> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.put<ApiResponse<ExposureTemplateDetails>>(
      dbPath(dbId, `/exposure-templates/${templateId}`),
      request
    );
    if (!data.data) throw new Error(data.error || 'Failed to save exposure template');
    return data.data;
  },

  deleteExposureTemplate: async (dbId: string, templateId: number): Promise<DeletedExposureTemplate> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.delete<ApiResponse<DeletedExposureTemplate>>(
      dbPath(dbId, `/exposure-templates/${templateId}`)
    );
    if (!data.data) throw new Error(data.error || 'Failed to delete exposure template');
    return data.data;
  },

  getTargetsOverview: async (dbId: string): Promise<TargetOverview[]> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<TargetOverview[]>>(
      dbPath(dbId, '/targets/overview')
    );
    return data.data || [];
  },

  getSkyCoverage: async (dbId: string): Promise<SkyCoverage> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<SkyCoverage>>(
      dbPath(dbId, '/sky/coverage')
    );
    if (!data.data) throw new Error('Failed to get sky coverage');
    return {
      ...data.data,
      targets: data.data.targets.map((target) => ({
        ...target,
        preview: target.preview
          ? { ...target.preview, url: withServerUrl(target.preview.url) }
          : target.preview,
      })),
    };
  },

  getOverallStats: async (dbId: string): Promise<OverallStats> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<OverallStats>>(
      dbPath(dbId, '/stats/overall')
    );
    if (!data.data) throw new Error('Failed to get overall stats');
    return data.data;
  },
};
