// Generated from the server's Rust types by src/server/api_types.rs.
// Do not edit: change the Rust type, then run
//   PSF_GUARD_WRITE_API_TYPES=1 cargo test -p psf-guard --lib api_types

/**
 * An install's state, for Settings and the job line.
 */
export type SkyMapInstallProgress = {
  running: boolean;
  /**
   * The set being installed, or the last one.
   */
  set?: string;
  message: string;
  bytes_completed?: number;
  bytes_total?: number;
  error?: string;
  started_at?: number;
  finished_at?: number;
};

/**
 * One set N.I.N.A. publishes, as Settings lists it.
 */
export type SkyMapSet = {
  key: string;
  name: string;
  covers: string;
  licence?: string;
  /**
   * The download's size.
   */
  bytes: number;
  /**
   * The free space an install needs while it runs.
   */
  room_needed: number;
  installed: boolean;
};

/**
 * One installed map.
 */
export type InstalledSkyMap = {
  /**
   * The survey layer's id in Framing.
   */
  id: string;
  /**
   * The map's folder name, which removes or moves it.
   */
  folder: string;
  name: string;
  attribution: string;
  tiles: number;
  bytes: number;
  /**
   * The published set it is, when it is one.
   */
  set?: string;
  /**
   * It is still under the cache folder, where maps were installed
   * before they had a folder of their own.
   */
  in_cache: boolean;
};

/**
 * What Settings › Offline sky maps shows.
 */
export type SkyMapsView = {
  /**
   * The folder maps are installed in. A server path: absent for a caller
   * who may not manage the server.
   */
  folder?: string;
  /**
   * The folder used when none is chosen.
   */
  default_folder?: string;
  /**
   * A folder is chosen in Settings.
   */
  chosen: boolean;
  /**
   * Free space on the folder's volume, when it can be read.
   */
  free_bytes?: number;
  sets: Array<SkyMapSet>;
  installed: Array<InstalledSkyMap>;
  /**
   * The survey pictures fetched online and kept under the cache.
   */
  cutouts_bytes: number;
  install: SkyMapInstallProgress;
};

/**
 * What a sharpen model's card gives a run: the shares it was trained to
 * be asked for. They are the defaults and the ranges of the step's
 * settings, and the card's hash covers them.
 */
export type SharpenModelCard = {
  /**
   * The share of its width each star is brought to when a step leaves
   * the setting out.
   */
  stars: number;
  /**
   * The share everything that is not a star is brought to when a step
   * leaves the setting out.
   */
  rest: number;
  /**
   * The sharpest share the model was trained to be asked for.
   */
  sharpest: number;
};

/**
 * What a star removal model's card gives a run: the share of the halos it
 * keeps in the starless image when a step leaves the setting out.
 */
export type StarlessModelCard = {
  /**
   * The share of the bright stars' halos left in the starless image,
   * from 0 to 1. The rest leaves with the stars.
   */
  halos: number;
};

/**
 * Everything that decides a run's pixels besides the image and the
 * step's settings: the model, by its card's hash, Seiza's output version,
 * the backend and the graph's precision. A worker offers it, a task
 * demands it, and a result's cache identity includes it.
 */
export type NoiseModelIdentity = {
  /**
   * The model's name, such as `noise-v1-d33` or `sharpen-v1-s102`.
   */
  model: string;
  /**
   * The SHA-256 of the model's card, which covers its graphs.
   */
  card_sha256: string;
  /**
   * `seiza_model::OUTPUT_VERSION` of the build that runs it.
   */
  output_version: string;
  /**
   * The backend, as Seiza spells it: `cpu`, `coreml-gpu`, and so on.
   */
  backend: string;
  /**
   * The graph's precision: `f32` or `f16`.
   */
  precision: string;
  /**
   * The version of the ONNX Runtime that runs it, such as `1.31.1`.
   * Another release can round differently, so its results are not this
   * one's.
   */
  runtime: string;
  /**
   * What the card of a sharpen model gives a run. Absent for the other
   * models.
   */
  sharpen?: SharpenModelCard;
  /**
   * What the card of a star removal model gives a run. Absent for the
   * other models. An identity with neither card is the noise model's.
   */
  starless?: StarlessModelCard;
  /**
   * The star catalog and the object catalog a star removal reads, each
   * by its file's name, size and the time it was written, or `none`.
   * A run lists the image's stars and galaxies from them, so another
   * catalog, or none, gives other pixels. Absent for the other models.
   */
  catalogs?: string;
};

/**
 * One model on this machine.
 */
export type NoiseModelState = {
  /**
   * The installed model's name.
   */
  model?: string;
  /**
   * Why there is no usable model.
   */
  problem?: string;
  /**
   * What the next run uses, when the model and ONNX Runtime are usable.
   */
  identity?: NoiseModelIdentity;
};

export type NoiseModelBackend = {
  backend: string;
  /**
   * Why it cannot run here; absent when it can.
   */
  unavailable?: string;
  /**
   * Whether PSF Guard picks it. Seiza picks only backends it has
   * measured on this kind of hardware.
   */
  automatic: boolean;
  /**
   * Whether it runs only when the settings ask for it:
   * [`Config::both_engines`].
   */
  by_setting?: boolean;
};

/**
 * What this machine has, for Settings and the worker's `status` command.
 * The noise model's state is in `model`, `model_problem` and `identity`,
 * where it was before there was a second model.
 */
export type NoiseModelInstalled = {
  /**
   * ONNX Runtime's library, when one is on disk.
   */
  runtime_path?: string;
  /**
   * The version the library reports, once it is open.
   */
  runtime_version?: string;
  /**
   * Why there is no usable ONNX Runtime.
   */
  runtime_problem?: string;
  /**
   * The installed noise model's name.
   */
  model?: string;
  /**
   * Why there is no usable noise model.
   */
  model_problem?: string;
  /**
   * What the next noise model run uses, when both are usable.
   */
  identity?: NoiseModelIdentity;
  /**
   * The sharpen model on this machine.
   */
  sharpen: NoiseModelState;
  /**
   * The star removal model's state.
   */
  starless: NoiseModelState;
  /**
   * Each backend Seiza knows, and why it cannot run here.
   */
  backends?: Array<NoiseModelBackend>;
  /**
   * Whether this machine can run a model on the GPU and the Neural
   * Engine at once, so Settings can offer it. Known once ONNX Runtime
   * is open.
   */
  both_engines_available?: boolean;
  /**
   * The folder the downloads go to.
   */
  folder: string;
};

/**
 * What a download fetches.
 */
export type NoiseModelDownloadPart = "runtime" | "model" | "sharpen_model";

/**
 * A download's state, for Settings and the job line.
 */
export type NoiseModelDownloadProgress = {
  running: boolean;
  /**
   * The part being fetched now.
   */
  part?: NoiseModelDownloadPart;
  message: string;
  bytes_completed?: number;
  bytes_total?: number;
  error?: string;
  started_at?: number;
  finished_at?: number;
};

/**
 * What this server has installed for Seiza's models, and the download
 * under way: one part of `GET /api/tools/processing`.
 */
export type SeizaNoiseModel = {
  /**
   * ONNX Runtime, the noise model and the sharpen model on this server.
   */
  installed: NoiseModelInstalled;
  /**
   * The ONNX Runtime path a person set, when one is set.
   */
  onnxruntime?: string;
  /**
   * The ONNX Runtime release PSF Guard downloads for this server, or
   * absent when it has none for this kind of computer.
   */
  runtime_download?: string;
  /**
   * Whether ONNX Runtime is inside the macOS app this server runs from.
   * The app then uses that library and no other.
   */
  runtime_in_app?: boolean;
  /**
   * The saved choice to run a model on the GPU and the Neural Engine at
   * once. `installed.both_engines_available` is whether this server can.
   */
  both_engines?: boolean;
  download: NoiseModelDownloadProgress;
};

/**
 * What a step does. The order here is the order a chain runs them.
 */
export type ProcessingCategory = "background" | "sharpen" | "denoise" | "star_removal";

/**
 * Whether a provider can run a step now.
 */
export type ProviderReadiness = "ready" | "not_licensed" | "not_installed" | "excluded";

/**
 * What fixes a provider no machine offers.
 */
export type ProcessingRemedy = "install_rc_astro" | "license" | "download_noise_model" | "download_sharpen_model" | "install_graxpert" | "change_placement" | "run_in_psf_studio";

/**
 * One provider's state, as `GET /api/tools/processing` lists it.
 */
export type ProcessingProvider = {
  category: ProcessingCategory;
  provider: string;
  name: string;
  state: ProviderReadiness;
  /**
   * Why it cannot run, with what a person does about it.
   */
  reason?: string;
  /**
   * The kind of action that fixes it, for the controls.
   */
  remedy?: ProcessingRemedy;
  /**
   * The version the next run would use, for a person to read.
   */
  version?: string;
  /**
   * The schema the next run would use.
   */
  schema?: import('../../api/types/astrometry').ExternalToolSchema;
  /**
   * Whether this server has it.
   */
  this_server: boolean;
  /**
   * The connected workers that have it, by name.
   */
  workers: Array<string>;
};

/**
 * What `GET /api/tools/processing` reports: every provider of a
 * processing step with its state, so the UI builds its pickers and
 * controls from the contract the run will use. `GET /api/tools/rc-astro`
 * gives the same answer: the fields before `providers` are the ones it
 * had while RC-Astro's tools were the only providers, and still mean
 * RC-Astro alone.
 */
export type ProcessingCapabilities = {
  /**
   * Whether this server or a connected worker has rc-astro.
   */
  available: boolean;
  executable?: string;
  /**
   * The schema of each provider a machine has.
   */
  tools: Array<import('../../api/types/astrometry').ExternalToolSchema>;
  /**
   * Whether this server has rc-astro.
   */
  this_server: boolean;
  /**
   * The connected workers that have rc-astro, by name.
   */
  workers: Array<string>;
  /**
   * For each provider, the connected workers that take it, by name. A
   * provider no worker takes runs on this server.
   */
  tool_workers: { [key in string]: Array<string> };
  error?: string;
  /**
   * Every provider, in the order a chain runs their categories.
   */
  providers: Array<ProcessingProvider>;
  /**
   * What this server has installed for Seiza's models, and the download
   * under way.
   */
  seiza: SeizaNoiseModel;
};
