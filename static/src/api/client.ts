// Every request the browser makes of the server. Each part of the API has a
// file in `endpoints/`; `apiClient` has all of their methods.

import { authApi } from './endpoints/auth';
import { statusApi } from './endpoints/status';
import { settingsApi } from './endpoints/settings';
import { databasesApi } from './endpoints/databases';
import { astrometryApi } from './endpoints/astrometry';
import { catalogApi } from './endpoints/catalog';
import { projectsApi } from './endpoints/projects';
import { imagesApi } from './endpoints/images';
import { rejectsApi } from './endpoints/rejects';
import { calibrationsApi } from './endpoints/calibrations';
import { stackPreviewsApi } from './endpoints/stackPreviews';
import { studioApi } from './endpoints/studio';
import { transferApi } from './endpoints/transfer';
import { directorApi } from './endpoints/director';
import { workersApi } from './endpoints/workers';
import { backupsApi } from './endpoints/backups';
import { finishedPicturesApi } from './endpoints/finishedPictures';
import { fusionApi } from './endpoints/fusion';

export { CollaborationRequestError, wbppStackLogUrl } from './http';
export type { StackPreviewStartRequest } from './endpoints/stackPreviews';
export type { AstroBinExportParams } from './endpoints/transfer';

export const apiClient = {
  ...authApi,
  ...statusApi,
  ...settingsApi,
  ...databasesApi,
  ...astrometryApi,
  ...catalogApi,
  ...projectsApi,
  ...imagesApi,
  ...rejectsApi,
  ...calibrationsApi,
  ...stackPreviewsApi,
  ...studioApi,
  ...transferApi,
  ...directorApi,
  ...workersApi,
  ...backupsApi,
  ...finishedPicturesApi,
  ...fusionApi,
};
