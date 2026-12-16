import { render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import type { Image } from '../../../api/types';
import { GradingStatus } from '../../../api/types';
import ImageCard from '../ImageCard';

const image = {
  id: 7,
  project_id: 1,
  project_name: 'Project',
  project_display_name: 'Project',
  target_id: 1,
  target_name: 'Alpha M44',
  acquired_date: 1_750_000_000,
  filter_name: 'B',
  grading_status: GradingStatus.Rejected,
  reject_reason: 'Clouds over the eastern half of the frame',
  metadata: { HFR: 2.4, DetectedStars: 520 },
  filesystem_path: null,
} as unknown as Image;

const card = (props: Partial<Parameters<typeof ImageCard>[0]> = {}) => render(
  <ImageCard dbId="db" image={image} isSelected={false} onClick={() => {}} onDoubleClick={() => {}}
    selectionEffects={false} qualityPresentation="compact" {...props} />
);

describe('ImageCard text', () => {
  it('puts filter, time, HFR and stars in one row of four cells', () => {
    const { container } = card();
    const cells = [...container.querySelectorAll('.image-facts > span')];
    expect(cells.map(cell => cell.classList[0])).toEqual(['image-filter', 'image-date', 'stat-hfr', 'stat-stars']);
    expect(cells[0]).toHaveTextContent('B');
    expect(cells[2]).toHaveTextContent('HFR 2.40');
    expect(cells[3]).toHaveTextContent('★520');
    // The full date stays one hover away.
    expect(cells[1].getAttribute('title')).toBe(new Date(1_750_000_000 * 1000).toLocaleString());
  });

  it('dates a frame with its year, and marks one from another year', () => {
    const { container } = card();
    const date = container.querySelector('.image-date')!;
    const taken = new Date(1_750_000_000 * 1000);
    expect(date.querySelector('.date-day')).toHaveTextContent(String(taken.getFullYear()));
    expect(date.classList.contains('is-other-year')).toBe(taken.getFullYear() !== new Date().getFullYear());
    const now = Math.floor(Date.now() / 1000);
    const { container: recent } = card({ image: { ...image, acquired_date: now } });
    const today = recent.querySelector('.image-date')!;
    expect(today.classList.contains('is-other-year')).toBe(false);
    expect(today.querySelector('.date-day')).toHaveTextContent(String(new Date().getFullYear()));
  });

  it('keeps the status to one strip, with the whole reason in its title', () => {
    const { container } = card();
    const status = container.querySelector('.image-status')!;
    expect(status).toHaveTextContent('Rejected · Clouds over the eastern half of the frame');
    expect(status).toHaveAttribute('title', 'Rejected: Clouds over the eastern half of the frame');
  });

  it('names the target only when asked to', () => {
    card();
    expect(screen.getByRole('heading', { name: 'Alpha M44' })).toBeInTheDocument();
  });

  it('leaves the target out when the view shows only one', () => {
    card({ showTarget: false });
    expect(screen.queryByRole('heading', { name: 'Alpha M44' })).not.toBeInTheDocument();
  });

  it('draws no empty signals row in the compact card', () => {
    const { container } = card();
    expect(container.querySelector('.image-signals')).toBeEmptyDOMElement();
  });
});

describe('ImageCard preview shape', () => {
  const preview = (frame_size?: Image['frame_size']) =>
    card({ image: { ...image, frame_size } }).container.querySelector<HTMLElement>('.image-preview')!;

  it('takes the frame\'s own shape, so a square or 4:3 sensor fills its card', () => {
    expect(preview({ width: 3200, height: 3200 }).style.aspectRatio).toBe('1 / 1');
    expect(preview({ width: 4096, height: 3072 }).style.aspectRatio).toBe('1.3333333333333333 / 1');
  });

  it('keeps the 3:2 from the stylesheet until the size is known', () => {
    expect(preview().style.aspectRatio).toBe('');
  });

  it('takes the optical area\'s shape when the frame\'s rig hides overscan', () => {
    const shaped = preview({
      width: 9600,
      height: 6422,
      visible: { x: 24, y: 0, width: 9576, height: 6388 },
    });
    expect(shaped.style.aspectRatio).toBe(`${9576 / 6388} / 1`);
    expect(shaped.style.overflow).toBe('hidden');
  });

  it('holds an odd ROI between a portrait 3:5 and a 5:2 strip', () => {
    expect(preview({ width: 6000, height: 500 }).style.aspectRatio).toBe('2.5 / 1');
    expect(preview({ width: 500, height: 6000 }).style.aspectRatio).toBe('0.6 / 1');
  });
});

describe('ImageCard simplified', () => {
  // The stylesheet decides by the width of the card's slot (`.card-slot` in
  // styles/images.css); the card carries the class for the cards its view chose. The
  // browser test in image-grid.spec.ts checks the widths.
  it('carries the class for the cards its view chose, and none when off', () => {
    const cardClass = (simplify?: 'off' | 'small' | 'medium' | 'all') =>
      card({ simplify }).container.querySelector('.image-card')!.className;
    expect(cardClass()).not.toMatch(/simplify-/);
    expect(cardClass('off')).not.toMatch(/simplify-/);
    expect(cardClass('off')).not.toMatch(/\s{2}/);
    expect(cardClass('small')).toMatch(/\bsimplify-small\b/);
    expect(cardClass('medium')).toMatch(/\bsimplify-medium\b/);
    expect(cardClass('all')).toMatch(/\bsimplify-all\b/);
  });

  it('puts a grade dot before the filter, for when the status line is hidden', () => {
    const { container } = card({ simplify: 'small' });
    const dot = container.querySelector('.image-filter .grade-dot')!;
    expect(dot).toHaveClass('status-rejected');
    expect(dot).toHaveAttribute('aria-label', 'Rejected');
  });

  it('holds the room of its frame\'s shape while off screen', () => {
    const { container } = card({ image: { ...image, frame_size: { width: 4096, height: 3072 } } });
    expect(container.querySelector<HTMLElement>('.image-card')!.style.getPropertyValue('--card-preview-ratio'))
      .toBe(String(4096 / 3072));
  });
});
