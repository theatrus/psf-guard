// Generated from the server's Rust types by crates/guard/server/src/tests/api_types.rs.
// Do not edit: change the Rust type, then run
//   PSF_GUARD_WRITE_API_TYPES=1 cargo test -p psf-guard --lib api_types

/**
 * Where a site's forecast comes from.
 */
export type ForecastProvider = "open_meteo" | "met_norway";

/**
 * One step of a forecast: cloud cover, in percent, and the air at 2 m,
 * from `start_ms` to `end_ms` (an hour, or six hours further out for some
 * providers).
 */
export type ForecastHour = {
  start_ms: number;
  end_ms: number;
  cloud_total: number;
  cloud_low: number | null;
  cloud_mid: number | null;
  cloud_high: number | null;
  /**
   * Air temperature, °C.
   */
  temperature_celsius?: number | null;
  /**
   * Dew point, °C.
   */
  dew_point_celsius?: number | null;
  /**
   * Relative humidity, percent.
   */
  humidity_percent?: number | null;
};

export type WeatherValues = {
  cloud_percent: number | null;
  temperature_celsius: number | null;
  dew_point_celsius: number | null;
  humidity_percent: number | null;
  pressure_hpa: number | null;
  rain_mm_per_hour: number | null;
  sky_brightness_lux: number | null;
  sky_quality_mag_arcsec2: number | null;
  sky_temperature_celsius: number | null;
  seeing_arcsec: number | null;
  wind_direction_degrees: number | null;
  wind_speed_m_s: number | null;
  wind_gust_m_s: number | null;
};

export type WeatherSample = {
  sample_id: string;
  profile_id: string;
  /**
   * When NINA delivered these values, not a claimed sensor observation time.
   */
  reported_at_ms: number;
  source_name: string;
  /**
   * SHA-256 of NINA's device identity; no connection string or API key.
   */
  source_key: string;
  connected: boolean;
  values: WeatherValues;
};

export type WeatherObservation = {
  rig_id: string;
  sample: WeatherSample;
  received_at_ms: number;
};

export type CloudState = "clear" | "cloudy" | "dewy" | "unknown";

export type CloudAssessment = {
  state: CloudState;
  reason: string;
  /**
   * Lifetime from response generation, reduced by the client round trip.
   */
  valid_for_ms: number;
};

export type WeatherForecast = {
  provider: ForecastProvider;
  attribution: string;
  fetched_at_ms: number;
  expires_at_ms: number;
  hour: ForecastHour | null;
  fresh: boolean;
};

export type RigWeather = {
  rig_id: string;
  site_id: string | null;
  evaluated_at_ms: number;
  cloud_threshold_percent: number;
  dew_limit_celsius: number | null;
  reported: WeatherObservation | null;
  forecast: WeatherForecast | null;
  reported_cloud: CloudAssessment;
  forecast_conditions: CloudAssessment;
};
