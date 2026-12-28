import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { MemoryRouter } from 'react-router-dom';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { FinishedPictureView } from '../../../api/types';
import FinishedPictures from '../FinishedPictures';
import { wcsOf } from '../placement';
import { recallSkyView } from '../../sky/skyViewMemory';

const api = vi.hoisted(() => ({
  getFinishedPictures: vi.fn(),
  addFinishedPicture: vi.fn(),
  replaceFinishedPicture: vi.fn(),
  addStudioFinishedPicture: vi.fn(),
  placeFinishedPicture: vi.fn(),
  removeFinishedPicture: vi.fn(),
  getStudioDocuments: vi.fn(),
}));
const access = vi.hoisted(() => ({ canWrite: true }));
vi.mock('../../../api/client', () => ({ apiClient: api }));
const coverage = vi.hoisted(() => ({ rows: [] as unknown[] }));
vi.mock('../../../hooks/useDatabases', () => ({ useMergedSkyCoverage: () => ({ data: coverage.rows, isLoading: false, isError: false }) }));
vi.mock('../../../auth/access', () => ({ useAccess: () => access }));

const image = { url: '/image', width: 1200, height: 800, full_width: 6000, full_height: 4000 };
const picture = (patch: Partial<FinishedPictureView> = {}): FinishedPictureView => ({
  id: 'one', catalog: 'rig', project_id: 1, project: 'guid', projects: [{ catalog: 'rig', project_id: 1 }], name: 'Final',
  added_at: 1_790_000_000, added_by: 'me', image, file: { name: 'Final.jpg', bytes: 9, url: '/file' }, ...patch,
});
const byStars = (away_deg?: number) => ({
  wcs: wcsOf({ ra: 10, dec: 40, width: 3, turn: 0, mirrored: false }, image),
  placed: { by: 'stars' as const, matched_stars: 42, rms_arcsec: 0.8, away_deg },
});
const show = () => render(
  <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
    <MemoryRouter><FinishedPictures dbId="rig" projectId={1} /></MemoryRouter>
  </QueryClientProvider>,
);

describe('Finished pictures', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    access.canWrite = true;
    api.getFinishedPictures.mockResolvedValue([picture({ place: byStars() })]);
  });

  it("lists the project's own pictures", async () => {
    api.getFinishedPictures.mockResolvedValue([picture({ place: byStars() }), picture({ id: 'two', project_id: 2, name: 'Other' })]);
    show();
    expect(await screen.findByText('Final')).toBeInTheDocument();
    expect(screen.queryByText('Other')).toBeNull();
    expect(screen.getByText('Placed by 42 stars')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Place by stars' })).toBeNull();
  });

  it('shows nothing to a viewer of a project without pictures', async () => {
    access.canWrite = false;
    api.getFinishedPictures.mockResolvedValue([]);
    const { container } = show();
    await waitFor(() => expect(api.getFinishedPictures).toHaveBeenCalled());
    expect(container).toBeEmptyDOMElement();
  });

  it('adds a file and shows why it failed', async () => {
    api.addFinishedPicture.mockRejectedValue(new Error('A finished picture is a JPEG, PNG or TIFF file'));
    show();
    const file = new File(['x'], 'final.gif');
    fireEvent.change(screen.getByLabelText('Picture file to add'), { target: { files: [file] } });
    expect(await screen.findByRole('alert')).toHaveTextContent('A finished picture is a JPEG, PNG or TIFF file');
    expect(api.addFinishedPicture).toHaveBeenCalledWith({ catalog: 'rig', project_id: 1 }, file, expect.any(Function));
  });

  it('tells when PSF Studio has a newer revision, until it is copied', async () => {
    const studio = (revision: number) => picture({ place: byStars(), studio: { document_id: 'doc', revision, left_out: [] } });
    api.getStudioDocuments.mockResolvedValue([{ id: 'other', revision: 9 }, { id: 'doc', revision: 4 }]);
    api.getFinishedPictures.mockResolvedValue([studio(3)]);
    api.addStudioFinishedPicture.mockImplementation(async () => { api.getFinishedPictures.mockResolvedValue([studio(4)]); });
    show();
    expect(await screen.findByText(/This is a copy of revision 3\. Revision 4 is newer\. Click Update to copy it\./)).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Update' }));
    await waitFor(() => expect(screen.queryByText(/This is a copy of revision/)).toBeNull());
    expect(api.addStudioFinishedPicture).toHaveBeenCalledWith({ catalog: 'rig', project_id: 1, document_id: 'doc', replaces: 'one' });
  });

  it('explains a place that was not found, or is far from the project', async () => {
    api.getFinishedPictures.mockResolvedValue([
      picture({ problem: 'Its stars match no part of the sky.' }),
      picture({ id: 'two', name: 'Far', place: byStars(31.25) }),
    ]);
    show();
    expect(await screen.findByText('Its stars match no part of the sky.')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Place by hand' })).toBeInTheDocument();
    expect(screen.getByText(/31\.3° from this project's nearest target/)).toBeInTheDocument();
  });

  it('copies a PSF Studio picture again in place of its copy', async () => {
    api.getFinishedPictures.mockResolvedValue([picture({ place: byStars(), studio: { document_id: 'doc', left_out: [] } })]);
    api.addStudioFinishedPicture.mockResolvedValue(picture());
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Update' }));
    await waitFor(() => expect(api.addStudioFinishedPicture).toHaveBeenCalledWith({
      catalog: 'rig', project_id: 1, document_id: 'doc', replaces: 'one',
    }));
  });

  it('turns the Sky to the picture', async () => {
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Show on Sky' }));
    expect(recallSkyView()).toMatchObject({ showPictures: true, acceptedOnly: false, asOfNight: null });
    expect(recallSkyView().zoom).toBeCloseTo(33.3, 1);
    expect(recallSkyView().centerLon).toBeCloseTo(10, 3);
  });

  it("places a picture by hand against the project's fields", async () => {
    api.getFinishedPictures.mockResolvedValue([picture()]);
    coverage.rows = [{
      db_id: 'rig',
      targets: [{ id: 5, project_id: 1, name: 'Panel', ra_deg: 10, dec_deg: 40, footprint: { width_deg: 2, height_deg: 1, rotation_deg: 0 }, preview: null }],
    }];
    api.placeFinishedPicture.mockResolvedValue(picture());
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Place by hand' }));
    const map = await screen.findByLabelText("The picture over the project's fields");
    expect(map.querySelectorAll('.place-picture-field')).toHaveLength(1);
    fireEvent.keyDown(map, { key: 'ArrowUp' });
    fireEvent.change(screen.getByLabelText(/Width/), { target: { value: '1.5' } });
    fireEvent.click(screen.getByLabelText('Mirrored'));
    fireEvent.click(screen.getByRole('button', { name: 'Save place' }));
    await waitFor(() => expect(api.placeFinishedPicture).toHaveBeenCalled());
    const [id, { wcs, width, height }] = api.placeFinishedPicture.mock.calls[0];
    expect([id, width, height]).toEqual(['one', 1200, 800]);
    expect(wcs.crval1).toBeCloseTo(10, 1);
    expect(wcs.crval2).toBeGreaterThan(40);
    expect(Math.sqrt(-(wcs.cd11 * wcs.cd22 - wcs.cd12 * wcs.cd21)) * 1200).toBeCloseTo(1.5, 6);
  });

  it('asks before it removes a picture', async () => {
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false);
    show();
    fireEvent.click(await screen.findByRole('button', { name: 'Remove' }));
    expect(confirm).toHaveBeenCalled();
    expect(api.removeFinishedPicture).not.toHaveBeenCalled();
  });
});
