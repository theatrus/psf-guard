import { isAxiosError, type AxiosResponse } from 'axios';

/** The kind of refusal a failed request's answer gives, when it gives one:
 *  `changed` when a record changed since the page read it, `rig_mode` when
 *  the rig's mode does not take the request. */
export type ApiErrorCode = 'changed' | 'rig_mode';

/** The answer a request failed with, through the client's wrapping. */
function failedResponse(error: unknown): AxiosResponse | undefined {
  if (isAxiosError(error)) return error.response;
  return error instanceof Error && isAxiosError(error.cause) ? error.cause.response : undefined;
}

/** The HTTP status a request failed with, through the client's wrapping. */
export function httpStatus(error: unknown): number | undefined {
  return failedResponse(error)?.status;
}

/** The kind of refusal a request failed with, through the client's
 *  wrapping, so two refusals with one status can be told apart. */
export function apiErrorCode(error: unknown): ApiErrorCode | undefined {
  const data: unknown = failedResponse(error)?.data;
  const code = data && typeof data === 'object' && 'code' in data ? data.code : undefined;
  return code === 'changed' || code === 'rig_mode' ? code : undefined;
}
