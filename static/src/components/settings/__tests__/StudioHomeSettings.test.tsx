import type { ReactNode } from 'react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { describe, expect, it } from 'vitest';
import { server } from '../../../test/msw-server';
import StudioHomeSettings from '../StudioHomeSettings';
import type { StudioHome, StudioHomeMovePreview } from '../../../api/types';

function wrapper() {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  return function Wrapper({ children }: { children: ReactNode }) {
    return <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>;
  };
}

const ok = <T,>(data: T) => HttpResponse.json({ success: true, data, error: null });

const DEFAULT_FOLDER = '/srv/psf-guard/studio-documents/test';

const home: StudioHome = {
  folder: DEFAULT_FOLDER,
  default_folder: DEFAULT_FOLDER,
  is_default: true,
  usage: { pictures: 3, revisions: 12, exports: 2, files: 7, bytes: 155_189_248 },
  can_change: true,
};

const preview: StudioHomeMovePreview = {
  from: DEFAULT_FOLDER,
  to: '/tank/studio',
  pictures: 3,
  files: 22,
  bytes: 155_189_248,
  already_there: 0,
  conflicts: 0,
  conflicting_files: [],
  free_bytes: 500 * 1024 ** 3,
  enough_space: true,
};

function show(shown: StudioHome) {
  server.use(http.get('/api/db/test/studio-home', () => ok(shown)));
  render(<StudioHomeSettings dbId="test" />, { wrapper: wrapper() });
}

describe('StudioHomeSettings', () => {
  it('shows the folder in use, what it holds, and what is kept there', async () => {
    show(home);
    expect(await screen.findByText(DEFAULT_FOLDER)).toBeInTheDocument();
    expect(screen.getByText(/the default, beside PSF Guard's settings/)).toBeInTheDocument();
    expect(screen.getByText('3 pictures, 2 exports, 148 MB')).toBeInTheDocument();
    expect(screen.getByRole('group', { name: 'PSF Studio files' })).toBeInTheDocument();
    expect(screen.getByText(/each picture and its history/)).toBeInTheDocument();
    expect(screen.getByText(/Tile stores and tool\s+results are not kept there/)).toBeInTheDocument();
    const field = screen.getByRole('textbox', { name: 'Move PSF Studio files to:' });
    expect(field).toHaveAccessibleDescription(/never overwrites a file that is already there/);
    expect(field).toHaveAccessibleDescription(/any other file in the old folder stays there/);
    expect(field).toHaveAccessibleDescription(/cannot be an image folder/);
    // Nothing to preview until a folder is entered.
    expect(screen.getByRole('button', { name: 'Preview move' })).toBeDisabled();
    expect(screen.queryByRole('button', { name: 'Move files' })).not.toBeInTheDocument();
  });

  it('previews a move before it offers to move the files', async () => {
    const asked: unknown[] = [];
    let moved: unknown = null;
    server.use(
      http.post('/api/db/test/studio-home/preview', async ({ request }) => {
        asked.push(await request.json());
        return ok(preview);
      }),
      http.post('/api/db/test/studio-home/move', async ({ request }) => {
        moved = await request.json();
        return ok({
          ...home,
          move: {
            state: 'running', stage: 'copying', from: DEFAULT_FOLDER, to: '/tank/studio',
            done_files: 4, total_files: 22, done_bytes: 31_457_280, total_bytes: 155_189_248,
            stop_requested: false, can_undo: false,
          },
        } satisfies StudioHome);
      }),
    );
    show(home);
    const field = await screen.findByRole('textbox', { name: 'Move PSF Studio files to:' });
    fireEvent.change(field, { target: { value: ' /tank/studio ' } });
    fireEvent.click(screen.getByRole('button', { name: 'Preview move' }));
    expect(
      await screen.findByText(/The move would copy 22 files \(148 MB\) for 3 pictures from/),
    ).toBeInTheDocument();
    expect(asked).toEqual([{ folder: '/tank/studio' }]);
    expect(moved).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Move files' }));
    await waitFor(() => expect(moved).toEqual({ folder: '/tank/studio' }));
    expect(await screen.findByText(/Copying 4 of 22 files \(30 MB of 148 MB\)/)).toBeInTheDocument();
    expect(screen.getByRole('progressbar', { name: 'PSF Studio files copied' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Stop move' })).toBeEnabled();
    // The field is hidden while the files move.
    expect(screen.queryByRole('textbox', { name: 'Move PSF Studio files to:' })).not.toBeInTheDocument();
  });

  it('does not offer a move that would overwrite a file, and shows why a folder is refused', async () => {
    let answer: 'conflict' | 'refused' = 'conflict';
    server.use(http.post('/api/db/test/studio-home/preview', () => (answer === 'conflict'
      ? ok({ ...preview, files: 21, conflicts: 1, conflicting_files: ['0a0e/record.json'] })
      : HttpResponse.json({
        success: false,
        data: null,
        error: 'The folder /mnt/gone/studio cannot hold PSF Studio files: the server cannot create it (Permission denied)',
      }, { status: 400 }))));
    show(home);
    const field = await screen.findByRole('textbox', { name: 'Move PSF Studio files to:' });
    fireEvent.change(field, { target: { value: '/tank/studio' } });
    fireEvent.click(screen.getByRole('button', { name: 'Preview move' }));
    expect(await screen.findByText(/already holds 1 file with different contents/)).toBeInTheDocument();
    expect(screen.getByText('0a0e/record.json')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Move files' })).toBeDisabled();

    answer = 'refused';
    fireEvent.change(field, { target: { value: '/mnt/gone/studio' } });
    // Editing the folder discards the preview of the other folder.
    expect(screen.queryByRole('button', { name: 'Move files' })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Preview move' }));
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'The folder /mnt/gone/studio cannot hold PSF Studio files: the server cannot create it (Permission denied)',
    );
    expect(screen.queryByRole('button', { name: 'Move files' })).not.toBeInTheDocument();
  });

  it('offers to finish or undo a move that stopped part way', async () => {
    const calls: string[] = [];
    server.use(
      http.post('/api/db/test/studio-home/move', async ({ request }) => {
        calls.push(`move ${JSON.stringify(await request.json())}`);
        return ok({ ...home, folder: '/tank/studio', is_default: false });
      }),
      http.post('/api/db/test/studio-home/move/undo', () => {
        calls.push('undo');
        return ok({ ...home, last_note: 'Undid the move to /tank/studio: removed the 9 files it had copied.' });
      }),
    );
    show({
      ...home,
      move: {
        state: 'stopped', from: DEFAULT_FOLDER, to: '/tank/studio', done_files: 9, total_files: 0,
        done_bytes: 0, total_bytes: 0, stop_requested: false, can_undo: true,
      },
    });
    expect(await screen.findByText(/stopped after it copied 9 files/)).toBeInTheDocument();
    expect(screen.queryByRole('textbox', { name: 'Move PSF Studio files to:' })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Undo move' }));
    expect(await screen.findByText(/removed the 9 files it had copied/)).toBeInTheDocument();
    expect(calls).toEqual(['undo']);
    expect(screen.getByRole('textbox', { name: 'Move PSF Studio files to:' })).toBeInTheDocument();
  });

  it('finishes a stopped move to the folder it was going to', async () => {
    let moved: unknown = null;
    server.use(http.post('/api/db/test/studio-home/move', async ({ request }) => {
      moved = await request.json();
      return ok({ ...home, folder: '/tank/studio', is_default: false });
    }));
    show({
      ...home,
      move: {
        state: 'stopped', from: DEFAULT_FOLDER, to: '/tank/studio', done_files: 9, total_files: 0,
        done_bytes: 0, total_bytes: 0, stop_requested: false, can_undo: true,
      },
    });
    fireEvent.click(await screen.findByRole('button', { name: 'Finish move' }));
    await waitFor(() => expect(moved).toEqual({ folder: '/tank/studio' }));
    expect(await screen.findByText('/tank/studio')).toBeInTheDocument();
    // Another folder is in use, so a blank field moves back to the default.
    expect(screen.getByRole('button', { name: 'Preview move' })).toBeEnabled();
    expect(screen.getByText(/Leave the field blank to move the files back to/)).toBeInTheDocument();
  });

  it('shows why a chosen folder cannot be read instead of an empty folder', async () => {
    const missing =
      "This database's PSF Studio folder, /Volumes/Tank/studio, was not found, so nothing was read or saved. " +
      'If the folder is on an external or network drive, connect the drive and try again.';
    show({
      ...home,
      folder: '/Volumes/Tank/studio',
      is_default: false,
      usage: { pictures: 0, revisions: 0, exports: 0, files: 0, bytes: 0 },
      folder_error: missing,
    });
    expect(await screen.findByText(`Could not be read: ${missing}`)).toBeInTheDocument();
    expect(screen.queryByText('No pictures yet')).not.toBeInTheDocument();
  });

  it('shows the folder without the move control when the server does not allow choosing folders', async () => {
    show({ ...home, can_change: false });
    expect(await screen.findByText(DEFAULT_FOLDER)).toBeInTheDocument();
    expect(screen.getByText(/restart it with\s+--allow-database-management/)).toBeInTheDocument();
    expect(screen.queryByRole('textbox')).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Preview move' })).not.toBeInTheDocument();
  });
});
