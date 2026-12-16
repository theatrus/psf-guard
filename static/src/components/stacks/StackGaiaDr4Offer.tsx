import { useEffect, useRef, useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { apiClient } from '../../api/client';
import { formatBytes } from '../../utils/byteSize';

const INSTALL_QUERY_KEY = ['astrometry', 'catalog-install'] as const;

/**
 * Gaia DR4 for one picture, on its calibration line. Seiza publishes Gaia
 * DR4 to magnitude 20 one sky cell at a time. Check Gaia DR4 reads what
 * Seiza publishes for the picture's cell, the Download button shows the
 * size before anything is downloaded, and the server installs the files as
 * a job that the job line lists and can stop.
 */
export default function StackGaiaDr4Offer({ cells }: { cells: number[] }) {
  const queryClient = useQueryClient();
  const check = useMutation({ mutationFn: () => apiClient.checkGaiaDr4Offer(cells) });
  // Whether this card started the installation it follows.
  const [following, setFollowing] = useState(false);
  const install = useMutation({
    mutationFn: () => apiClient.installGaiaDr4(cells),
    onSuccess: (status) => {
      queryClient.setQueryData(INSTALL_QUERY_KEY, status);
      setFollowing(true);
    },
  });
  // The installation is read only once this card has started one, so a
  // page of cards asks the server nothing until a person clicks.
  const installStatus = useQuery({
    queryKey: INSTALL_QUERY_KEY,
    queryFn: apiClient.getCatalogInstallStatus,
    enabled: following,
    refetchInterval: (query) => (query.state.data?.progress.running ? 1000 : false),
    refetchIntervalInBackground: true,
  });
  const progress = following ? installStatus.data?.progress : undefined;
  const ours = progress?.preset === 'gaia_dr4';
  const running = progress?.running ?? false;
  const installed = ours && !running && progress?.phase === 'complete';

  // The catalogs the server calibrates against changed, so every preview's
  // state is read again: a color preview is then out of date and can be
  // rebuilt.
  const refreshed = useRef(false);
  useEffect(() => {
    if (!installed || refreshed.current) return;
    refreshed.current = true;
    queryClient.invalidateQueries({ queryKey: ['astrometry', 'capabilities'] });
    queryClient.invalidateQueries({ queryKey: ['db'] });
  }, [installed, queryClient]);

  const checkButton = (
    <button
      type="button"
      title="See what Seiza publishes of Gaia DR4 for this part of the sky"
      disabled={check.isPending}
      onClick={() => {
        setFollowing(false);
        check.mutate();
      }}
    >
      Check Gaia DR4
    </button>
  );

  if (running && ours) {
    const size = progress?.bytes_total
      ? ` ${formatBytes(progress.bytes_completed ?? 0)} of ${formatBytes(progress.bytes_total)}`
      : '';
    return <span role="status">{progress?.message}{size}</span>;
  }
  if (running) {
    return <span role="status">Another catalog is installing. Check Gaia DR4 again when it has finished.</span>;
  }
  if (installed || check.data?.state === 'installed') {
    return <span role="status">Gaia DR4 is installed for this part of the sky. Build the preview again to calibrate against it.</span>;
  }
  if (ours && progress?.phase === 'error') {
    return (
      <>
        <span role="status">Gaia DR4 was not installed: {progress.error ?? progress.message}</span>
        {checkButton}
      </>
    );
  }
  if (install.isError) {
    return (
      <>
        <span role="status">Gaia DR4 was not installed: {install.error.message}</span>
        {checkButton}
      </>
    );
  }
  if (check.isPending) return <span role="status">Checking Gaia DR4…</span>;
  if (check.isError) {
    return (
      <>
        <span role="status">Gaia DR4 could not be checked: {check.error.message}</span>
        {checkButton}
      </>
    );
  }
  if (check.data?.state === 'download') {
    return (
      <button
        type="button"
        title="Install Gaia DR4 for this part of the sky in the server's catalog folder"
        disabled={install.isPending}
        onClick={() => install.mutate()}
      >
        Download Gaia DR4 ({formatBytes(check.data.bytes)})
      </button>
    );
  }
  if (check.data?.state === 'not_published') {
    return <span role="status">Seiza has not published Gaia DR4 for this part of the sky yet.</span>;
  }
  if (check.data?.state === 'crosses_cells') {
    return <span role="status">This picture crosses the edge of a Gaia DR4 sky cell, so Gaia DR4 cannot calibrate it yet.</span>;
  }
  return checkButton;
}
