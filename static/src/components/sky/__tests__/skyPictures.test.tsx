import { fireEvent, render, screen } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import type { FinishedPictureView } from '../../../api/types';
import { wcsOf } from '../../finishedPictures/placement';
import SkyMap from '../SkyMap';
import { pictureParts } from '../skyImages';
import type { ShownTarget } from '../skyModel';
import { dayAdded, shownPictures, type PlacedPicture } from '../skyPictures';

const image = { url: '/api/finished-pictures/one/image?file=drawn-1.jpg', width: 1200, height: 800, full_width: 1200, full_height: 800 };
const picture = (patch: Partial<FinishedPictureView> = {}): FinishedPictureView => ({
  id: 'one', catalog: 'rig', project_id: 1, project: 'guid', projects: [{ catalog: 'rig', project_id: 1 }], name: 'Final',
  added_at: new Date(2026, 8, 24, 12).getTime() / 1000, added_by: 'me', image,
  place: { wcs: wcsOf({ ra: 10, dec: 40, width: 3, turn: 0, mirrored: false }, image), placed: { by: 'hand' } },
  ...patch,
});
const target = (id: number, projectId: number, ra: number): ShownTarget => ({
  target: {
    id, key: `rig:${id}`, db_id: 'rig', db_name: 'Rig', project_id: projectId, project_name: 'Project', name: `Panel ${id}`,
    ra_deg: ra, dec_deg: 40, footprint: { width_deg: 1, height_deg: 1, rotation_deg: 0, source: 'header' },
    preview: { url: `/stack-${id}`, width: 100, height: 100, kind: 'mono' },
  },
  seconds: 60, frames: 1, nights: 1, byFilter: [{ filter: 'Ha', seconds: 60 }], perNight: [['2026-09-01', 60]],
  firstNight: '2026-09-01', lastNight: '2026-09-01',
} as unknown as ShownTarget);

describe('which finished pictures the Sky shows', () => {
  it('shows a placed picture with any target of its projects, the newest on top', () => {
    const older = picture({ id: 'older', added_at: 5 });
    expect(shownPictures([picture(), older], [target(1, 1, 10)], null).map(({ id }) => id)).toEqual(['older', 'one']);
    expect(shownPictures([picture()], [target(1, 2, 10)], null)).toEqual([]);
    expect(shownPictures([picture({ place: undefined })], [target(1, 1, 10)], null)).toEqual([]);
  });

  it('shows a picture once the timeline reaches the day it was added', () => {
    expect(dayAdded(picture())).toBe('2026-09-24');
    expect(shownPictures([picture()], [target(1, 1, 10)], '2026-09-23')).toEqual([]);
    expect(shownPictures([picture()], [target(1, 1, 10)], '2026-09-24')).toHaveLength(1);
  });
});

describe('a picture on the map', () => {
  it('is drawn in parts that follow the bend of the map', () => {
    const { wcs } = picture().place!;
    const flat = pictureParts(wcs, 1200, 800, ([ra, dec]) => ({ x: -ra, y: -dec }), 100)!;
    expect(flat).toHaveLength(6);
    expect(pictureParts(wcs, 1200, 800, () => null, 100)).toBeNull();
    // Across the seam, one side of a part is at the other end of the map.
    expect(pictureParts(wcs, 1200, 800, ([ra]) => ({ x: ra > 10 ? 0 : 900, y: 0 }), 100)).toBeNull();
  });

  const map = (zoom: number, pictures: PlacedPicture[]) => render(
    <SkyMap
      targets={[target(1, 1, 10), target(2, 1, 13), target(3, 2, 10.2)]}
      frame="equatorial" mode="aitoff" showBackdrop={false} showStacks pictures={pictures}
      initialZoom={zoom} initialCenter={{ lon: 10, lat: 40 }} onOpen={vi.fn()}
    />,
  ).container;

  it('covers the stacks of its project under it, and no others', () => {
    const container = map(20, [picture() as PlacedPicture]);
    expect(container.querySelector('[data-picture="Final"] use')).not.toBeNull();
    const stacks = [...container.querySelectorAll('.sky-stacks image')].map((node) => node.getAttribute('href'));
    // Panel 2 is beside the picture, and target 3 is of another project.
    expect(stacks).toEqual(['/stack-2', '/stack-3']);
    fireEvent.mouseEnter(container.querySelector('[data-target="Panel 1"]')!);
    expect(screen.getByRole('tooltip')).toHaveTextContent(/Finished picture: Final, added/);
  });

  it('is drawn only when zoomed, as the stacks are', () => {
    expect(map(1, [picture() as PlacedPicture]).querySelector('.sky-pictures')).toBeNull();
  });
});
