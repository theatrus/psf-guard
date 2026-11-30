import { useCallback, useEffect, useRef, useState } from 'react';
import { registerPending } from './previewPoll';
import type { GenerationProgress, PreviewDescriptor } from '../api/types';

export type AsyncImageState = 'loading' | 'ready' | 'generating' | 'error';

export interface AsyncImageResult {
  /** Feed this to `<img src>` (carries a cache-buster after a reload). */
  src: string;
  state: AsyncImageState;
  /** Sanitized terminal message returned by the generation-status endpoint. */
  error?: string;
  /** The HTTP status when the server refused the status request itself. */
  refused?: number;
  /** What the server is doing while it generates, from the shared poller,
   *  for an artifact whose status says. */
  progress?: GenerationProgress;
  onLoad: () => void;
  onError: () => void;
}

interface AsyncImageRecord {
  baseSrc: string;
  state: AsyncImageState;
  reloadTick: number;
  error?: string;
  refused?: number;
  progress?: GenerationProgress;
}

function sameProgress(a: GenerationProgress | undefined, b: GenerationProgress | undefined): boolean {
  return a?.stage === b?.stage && a?.detail === b?.detail && a?.percent === b?.percent;
}

/**
 * Optimistic image loading with batched poll-on-error.
 *
 * - Renders `src` directly, so a cache hit loads instantly with zero extra
 *   requests (the common case once pre-generation has run).
 * - On error — a 202 "generating" from the server, or a transient failure —
 *   it joins the shared batch poller (`previewPoll`) and reports
 *   `state: 'generating'`. When the artifact becomes ready it bumps a
 *   cache-buster and reloads (now a fast 200); a terminal failure reports
 *   `state: 'error'`.
 */
export function useAsyncImage(
  dbId: string | null | undefined,
  src: string,
  descriptor?: PreviewDescriptor
): AsyncImageResult {
  const [record, setRecord] = useState<AsyncImageRecord>(() => ({
    baseSrc: src,
    state: 'loading',
    reloadTick: 0,
  }));
  const unregisterRef = useRef<null | (() => void)>(null);
  // Latest descriptor without making `onError` depend on its object identity.
  const descRef = useRef(descriptor);
  descRef.current = descriptor;

  // Reset when the underlying src changes (new image / size / stars toggle).
  useEffect(() => {
    setRecord((current) =>
      current.baseSrc === src
        ? current
        : { baseSrc: src, state: 'loading', reloadTick: 0, error: undefined }
    );
    return () => {
      unregisterRef.current?.();
      unregisterRef.current = null;
    };
  }, [src]);

  const onLoad = useCallback(() => {
    unregisterRef.current?.();
    unregisterRef.current = null;
    setRecord((current) => ({
      baseSrc: src,
      state: 'ready',
      reloadTick: current.baseSrc === src ? current.reloadTick : 0,
      error: undefined,
    }));
  }, [src]);

  const onError = useCallback(() => {
    unregisterRef.current?.();
    if (!dbId || !descRef.current) {
      unregisterRef.current = null;
      setRecord((current) => ({
        baseSrc: src,
        state: 'error',
        reloadTick: current.baseSrc === src ? current.reloadTick : 0,
        error: undefined,
      }));
      return;
    }
    setRecord((current) => ({
      baseSrc: src,
      state: 'generating',
      reloadTick: current.baseSrc === src ? current.reloadTick : 0,
      error: undefined,
    }));
    unregisterRef.current = registerPending(dbId, descRef.current, {
      onReady: () => {
        unregisterRef.current = null;
        setRecord((current) => ({
          baseSrc: src,
          state: 'loading',
          reloadTick: (current.baseSrc === src ? current.reloadTick : 0) + 1,
          error: undefined,
        })); // force <img> to re-fetch (now cached)
      },
      onError: (message, refused) => {
        unregisterRef.current = null;
        setRecord((current) => ({
          baseSrc: src,
          state: 'error',
          reloadTick: current.baseSrc === src ? current.reloadTick : 0,
          error: message,
          refused,
        }));
      },
      onProgress: (progress) => {
        setRecord((current) =>
          current.baseSrc !== src || current.state !== 'generating' || sameProgress(current.progress, progress)
            ? current
            : { ...current, progress });
      },
    });
  }, [dbId, src]);

  const state = record.baseSrc === src ? record.state : 'loading';
  const reloadTick = record.baseSrc === src ? record.reloadTick : 0;
  const current = record.baseSrc === src ? record : undefined;
  const displaySrc =
    reloadTick > 0 ? withParam(src, 'v', String(reloadTick)) : src;
  return {
    src: displaySrc,
    state,
    error: current?.error,
    refused: current?.refused,
    progress: current?.state === 'generating' ? current.progress : undefined,
    onLoad,
    onError,
  };
}

function withParam(url: string, key: string, value: string): string {
  const sep = url.includes('?') ? '&' : '?';
  return `${url}${sep}${key}=${encodeURIComponent(value)}`;
}
