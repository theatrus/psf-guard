import { useNavigateNow } from './useNavigateNow';
import { useMemo, useCallback } from 'react';
import { useQuery } from '@tanstack/react-query';
import { useLocation } from 'react-router-dom';
import { apiClient } from '../api/client';
import {
  CALIBRATION_FOCUS_PARAM,
  useDbProjectTarget,
  useGridState,
  useImageOrder,
  useLatestSearchParams,
} from './useUrlState';
import type { Image } from '../api/types';
import { imageGroupKey, resolveExpandedGroups } from '../utils/imageGrouping';
import { useGridGroups } from './useGridGroups';
import { useProjectMosaic } from './useProjectMosaic';
import {
  imageDetailClosePath,
  imageDetailPath,
  imageDetailReturnView,
} from '../utils/imageDetailRoutes';
import { useFrameQuery } from './useFrameQuery';
import { keepAcrossNightSplit, useNightSplit } from './useNightSplit';

/**
 * Hook for navigating between images in the current context
 */
export function useImageNavigation(currentImageId?: number) {
  const location = useLocation();
  // Each move hands the keyboard to the view it opens; see useNavigateNow.
  const navigate = useNavigateNow();
  // Each move starts from the URL as it stands, so a write made in the
  // same moment, such as a grade's or a selection's, goes with it.
  const latestParams = useLatestSearchParams();
  const { dbId, projectId, targetId, mosaic: mosaicScope } = useDbProjectTarget();
  const { groupingMode, expandedGroups } = useGridState();
  const { order } = useImageOrder();
  // In a mosaic's scope the grid lists frames under their panels; walk
  // them the same way.
  const { data: projectMosaic } = useProjectMosaic(mosaicScope ? dbId : null, mosaicScope ? projectId : null);
  const mosaic = mosaicScope ? projectMosaic ?? null : null;
  // Fetch all images for navigation context
  // Nights as the view splits them, the server's setting or the link's.
  const nightSplit = useNightSplit();
  const { data: allImages = [] } = useQuery({
    queryKey: ['db', dbId, 'all-images', projectId, targetId, nightSplit.queryKey],
    queryFn: () =>
      apiClient.getAllImages(dbId!, {
        project_id: projectId ?? undefined,
        target_id: targetId || undefined,
        nights: nightSplit.override ?? undefined,
      }),
    enabled: !!dbId,
    // A new night split keeps the old frames on screen until its own
    // arrive, so the grid neither empties nor loses its place.
    placeholderData: keepAcrossNightSplit(['db', dbId, 'all-images', projectId, targetId]),
  });

  const { matches: filteredImages } = useFrameQuery(allImages);

  // The grid's own groups, in the order it shows them, by the same helper
  // and the same night boundary. Until a date grouping's boundary is in,
  // there is nothing to walk rather than a walk the grid does not show.
  const { groupsIn, ready: groupsReady } = useGridGroups(dbId, filteredImages, groupingMode, mosaic);
  const imageGroups = useMemo(
    () => groupsReady ? groupsIn(order) : [],
    [groupsIn, groupsReady, order],
  );

  const visibleExpandedGroups = useMemo(
    () => resolveExpandedGroups(imageGroups, groupingMode, expandedGroups),
    [imageGroups, groupingMode, expandedGroups],
  );

  // Create flat list respecting expanded groups (same as GroupedImageGrid)
  const flatImages = useMemo(() => {
    const result: Image[] = [];
    imageGroups.forEach((group) => {
      if (visibleExpandedGroups.has(imageGroupKey(group))) {
        result.push(...group.images);
      }
    });
    return result;
  }, [imageGroups, visibleExpandedGroups]);

  // Find current image index in the flat list
  const currentIndex = useMemo(() => {
    if (!currentImageId || flatImages.length === 0) return -1;
    return flatImages.findIndex(img => img.id === currentImageId);
  }, [currentImageId, flatImages]);

  const canGoPrevious = currentIndex > 0;
  const canGoNext = currentIndex >= 0 && currentIndex < flatImages.length - 1;

  const navigateToImageWithContext = useCallback((imageId: number, view: 'detail' | 'comparison' = 'detail') => {
    const searchParams = latestParams();
    const params = searchParams.toString();

    if (view === 'detail') {
      // A chosen calibration finding stays chosen from image to image.
      navigate(
        imageDetailPath(
          imageId,
          searchParams,
          imageDetailReturnView(searchParams),
          searchParams.get(CALIBRATION_FOCUS_PARAM) ?? undefined,
        ),
        { replace: true, state: location.state },
      );
    } else {
      // For comparison, we need both left and right image IDs
      const rightImageId = currentImageId === imageId ? 
        (canGoNext ? flatImages[currentIndex + 1]?.id : imageId) : imageId;
      navigate(`/compare/${imageId}/${rightImageId}?${params}`, { replace: true });
    }
  }, [navigate, latestParams, currentImageId, canGoNext, flatImages, currentIndex, location.state]);

  const goToNext = useCallback(() => {
    if (canGoNext && currentIndex >= 0) {
      const nextImage = flatImages[currentIndex + 1];
      navigateToImageWithContext(nextImage.id, 'detail');
    }
  }, [canGoNext, currentIndex, flatImages, navigateToImageWithContext]);

  const goToPrevious = useCallback(() => {
    if (canGoPrevious && currentIndex >= 0) {
      const prevImage = flatImages[currentIndex - 1];
      navigateToImageWithContext(prevImage.id, 'detail');
    }
  }, [canGoPrevious, currentIndex, flatImages, navigateToImageWithContext]);

  const goToGrid = useCallback(() => {
    const params = latestParams();
    params.delete(CALIBRATION_FOCUS_PARAM);
    navigate(`/grid?${params}`, { replace: true });
  }, [latestParams, navigate]);

  const closeDetail = useCallback(() => {
    navigate(imageDetailClosePath(latestParams()), {
      replace: true,
      state: location.state,
    });
  }, [latestParams, location.state, navigate]);

  return {
    canGoPrevious,
    canGoNext,
    currentIndex,
    totalImages: flatImages.length,
    goToNext,
    goToPrevious,
    goToGrid,
    closeDetail,
    navigateToImageWithContext,
    allImages: flatImages, // Return the grouped/filtered list for compatibility
  };
}
