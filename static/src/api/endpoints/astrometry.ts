// Astrometry catalogs, sky maps, comets and the tools the server can install.

import axios from 'axios';
import type {
  CometMatch,
  ApiResponse,
  AstrometryCapabilities,
  RcAstroCapabilities,
  RcAstroLicenseCheckStatus,
  NoiseModelDownloadPart,
  NoiseModelDownloadProgress,
  SkyMapInstallProgress,
  SkyMapsView,
  AstrometryValidationReport,
  CatalogInstallPreset,
  CatalogInstallStatus,
  GaiaDr4Offer,
} from '../types';
import { getApi } from '../http';

/** Call a license check route, or throw the server's own message when it
 *  refuses. */
async function licenseCheck(
  method: 'get' | 'post',
  path: string,
  body?: unknown,
): Promise<RcAstroLicenseCheckStatus> {
  const apiInstance = await getApi();
  try {
    const { data } = method === 'get'
      ? await apiInstance.get<ApiResponse<RcAstroLicenseCheckStatus>>(path)
      : await apiInstance.post<ApiResponse<RcAstroLicenseCheckStatus>>(path, body);
    if (!data.data) throw new Error(data.error || 'The license check failed');
    return data.data;
  } catch (cause) {
    if (axios.isAxiosError<ApiResponse<unknown>>(cause)) {
      throw new Error(
        cause.response?.data?.error || cause.message || 'The license check failed',
        { cause },
      );
    }
    throw cause;
  }
}

export const astrometryApi = {
  /** Start an online RC-Astro license check on this server or, with a
   *  worker's session, on that worker. Returns at once; a check already
   *  running for that computer is returned instead of a second one. */
  startRcAstroLicenseCheck: async (workerSession?: string): Promise<RcAstroLicenseCheckStatus> =>
    licenseCheck('post', '/tools/rc-astro/license-check', workerSession ? { worker: workerSession } : {}),

  /** A license check's state, and its report once it has ended. */
  getRcAstroLicenseCheck: async (key: string): Promise<RcAstroLicenseCheckStatus> =>
    licenseCheck('get', `/tools/rc-astro/license-check/${encodeURIComponent(key)}`),

  /** Stop a license check under way. */
  stopRcAstroLicenseCheck: async (key: string): Promise<void> => {
    const apiInstance = await getApi();
    await apiInstance.post(`/tools/rc-astro/license-check/${encodeURIComponent(key)}/stop`);
  },

  getAstrometryCapabilities: async (): Promise<AstrometryCapabilities> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<AstrometryCapabilities>>(
      '/astrometry/capabilities'
    );
    if (!data.data) throw new Error(data.error || 'Failed to inspect Seiza catalogs');
    return data.data;
  },

  getRcAstroCapabilities: async (): Promise<RcAstroCapabilities> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<RcAstroCapabilities>>('/tools/rc-astro');
    if (!data.data) throw new Error(data.error || 'Failed to check the processing tools');
    return data.data;
  },

  /** Download ONNX Runtime, the noise model, the sharpen model, or several
   *  of them to the server. */
  downloadNoiseModel: async (
    parts: NoiseModelDownloadPart[],
    /** Download ONNX Runtime again when this release is installed. */
    force = false,
  ): Promise<NoiseModelDownloadProgress> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<NoiseModelDownloadProgress>>(
      '/tools/noise-model/download',
      force ? { parts, force } : { parts }
    );
    if (!data.data) throw new Error(data.error || 'Failed to start the download');
    return data.data;
  },

  /** The offline sky maps: published sets, installed maps and the install under way. */
  getSkyMaps: async (): Promise<SkyMapsView> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<SkyMapsView>>('/sky-maps');
    if (!data.data) throw new Error(data.error || 'Failed to read the offline sky maps');
    return data.data;
  },

  /** Start installing one published set on the server. */
  installSkyMap: async (set: string): Promise<SkyMapInstallProgress> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<SkyMapInstallProgress>>('/sky-maps/install', { set });
    if (!data.data) throw new Error(data.error || 'Failed to start the install');
    return data.data;
  },

  /** Stop the offline sky map install under way. */
  stopSkyMapInstall: async (): Promise<void> => {
    const apiInstance = await getApi();
    await apiInstance.post('/sky-maps/install/stop');
  },

  /** Delete an installed offline sky map's files from the server. */
  removeSkyMap: async (folder: string): Promise<SkyMapsView> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.delete<ApiResponse<SkyMapsView>>(
      `/sky-maps/installed/${encodeURIComponent(folder)}`
    );
    if (!data.data) throw new Error(data.error || 'Failed to remove the map');
    return data.data;
  },

  /** Move a map left under the cache folder into the offline sky maps folder. */
  moveSkyMap: async (folder: string): Promise<SkyMapsView> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<SkyMapsView>>(
      `/sky-maps/installed/${encodeURIComponent(folder)}/move`
    );
    if (!data.data) throw new Error(data.error || 'Failed to move the map');
    return data.data;
  },

  /** Stop the download of ONNX Runtime or a Seiza model under way. */
  stopNoiseModelDownload: async (): Promise<void> => {
    const apiInstance = await getApi();
    await apiInstance.post('/tools/noise-model/download/stop');
  },

  validateAstrometryCatalogs: async (): Promise<AstrometryValidationReport> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<AstrometryValidationReport>>(
      '/astrometry/catalogs/validate'
    );
    if (!data.data) throw new Error(data.error || 'Failed to validate Seiza catalogs');
    return data.data;
  },

  getCatalogInstallStatus: async (): Promise<CatalogInstallStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<CatalogInstallStatus>>(
      '/astrometry/catalogs/install'
    );
    if (!data.data) throw new Error(data.error || 'Failed to get catalog install status');
    return data.data;
  },

  installCatalogs: async (preset: CatalogInstallPreset): Promise<CatalogInstallStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<CatalogInstallStatus>>(
      '/astrometry/catalogs/install',
      { preset }
    );
    if (!data.data) throw new Error(data.error || 'Failed to start catalog installation');
    return data.data;
  },

  /** What Seiza publishes of Gaia DR4 for a picture that touches the sky
   *  cells `cells`, and what of it the server lacks. The server reads
   *  Seiza's inventory; nothing is downloaded. */
  checkGaiaDr4Offer: async (cells: number[]): Promise<GaiaDr4Offer> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<GaiaDr4Offer>>(
      '/astrometry/catalogs/gaia-dr4/offer',
      { cells }
    );
    if (!data.data) throw new Error(data.error || 'Failed to check Gaia DR4');
    return data.data;
  },

  /** Install what Seiza publishes of Gaia DR4 for a picture that touches
   *  the sky cells `cells`, in the server's catalog folder. */
  installGaiaDr4: async (cells: number[]): Promise<CatalogInstallStatus> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.post<ApiResponse<CatalogInstallStatus>>(
      '/astrometry/catalogs/install',
      { preset: 'gaia_dr4', gaia_dr4_cells: cells }
    );
    if (!data.data) throw new Error(data.error || 'Failed to start the Gaia DR4 installation');
    return data.data;
  },

  /** Stop the star catalog installation under way. Catalogs installed
   *  before stay. */
  stopCatalogInstall: async (): Promise<void> => {
    const apiInstance = await getApi();
    await apiInstance.post('/astrometry/catalogs/install/stop');
  },

  /** Comets whose names contain `query`, brightest first. */
  searchComets: async (query: string, signal?: AbortSignal): Promise<CometMatch[]> => {
    const apiInstance = await getApi();
    const { data } = await apiInstance.get<ApiResponse<CometMatch[]>>(
      '/comets', { params: { q: query }, signal }
    );
    if (!data.data) throw new Error(data.error || 'Comet search failed');
    return data.data;
  },
};
