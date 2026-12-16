import { afterEach, describe, it, expect, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { MemoryRouter, useLocation } from 'react-router-dom';
import type { ReactNode } from 'react';
import { http, HttpResponse } from 'msw';
import { server } from '../../../test/msw-server';
import SequenceView from '../SequenceView';
import { getDisplayPreferences, setDisplayPreferences } from '../../../hooks/useDisplayPreferences';
import normalFixture from '../../../__fixtures__/sequence-analysis-normal.json';
import cloudsFixture from '../../../__fixtures__/sequence-analysis-clouds.json';
import multiSessionFixture from '../../../__fixtures__/sequence-analysis-multi-session.json';
import emptyFixture from '../../../__fixtures__/sequence-analysis-empty.json';

const multiSessionRollup = {
  target_id: multiSessionFixture.data.sequences[0].target_id,
  target_name: multiSessionFixture.data.sequences[0].target_name,
  filter_name: multiSessionFixture.data.sequences[0].filter_name,
  session_start: multiSessionFixture.data.sequences[0].session_start,
  session_end: multiSessionFixture.data.sequences[1].session_end,
  image_count: 10,
  unavailable_image_count: 0,
  images: [
    ...multiSessionFixture.data.sequences[0].images.map(image => (
      image.image_id === 201 ? { ...image, quality_score: 0.42 } : image
    )),
    ...multiSessionFixture.data.sequences[1].images,
  ].map(image => ({
    image_id: image.image_id,
    quality_score: image.quality_score,
    normalized_metrics: image.normalized_metrics,
    details: image.details,
  })),
  summary: {
    excellent_count: 4,
    good_count: 5,
    fair_count: 0,
    poor_count: 1,
    bad_count: 0,
    cloud_events_detected: 0,
    focus_drift_detected: false,
    tracking_issues_detected: false,
    out_of_target_count: 0,
    plate_solve_failed_count: 0,
    satellite_risk_count: 0,
  },
};

// Mock images data that aligns with the normal fixture's image IDs
const mockImages = normalFixture.data.sequences[0].images.map((img, i) => ({
  id: img.image_id,
  project_id: 1,
  project_name: 'Test Project',
  project_display_name: 'Test Project',
  target_id: 1,
  target_name: 'M42',
  acquired_date: 1705352400 + i * 300,
  filter_name: 'L',
  grading_status: 0,
  reject_reason: null,
  // HFR 2.0 to 2.9 and stars 1000 down to 550, in card order.
  metadata: {
    FileName: `image_${img.image_id}.fits`,
    HFR: Number((2 + i * 0.1).toFixed(2)),
    DetectedStars: 1000 - i * 50,
  },
  filesystem_path: `/images/image_${img.image_id}.fits`,
}));

const mockTargets = [
  { id: 1, name: 'M42', ra: 83.82, dec: -5.39, active: true, image_count: 10, accepted_count: 5, rejected_count: 0, has_files: true },
  { id: 2, name: 'NGC7000', ra: 314.0, dec: 44.0, active: true, image_count: 10, accepted_count: 8, rejected_count: 0, has_files: true },
];

function createWrapper(initialRoute = '/sequence?db=test&project=1&target=1') {
  const queryClient = new QueryClient({
    defaultOptions: {
      queries: {
        retry: false,
        gcTime: 0,
      },
    },
  });
  return function Wrapper({ children }: { children: ReactNode }) {
    return (
      <QueryClientProvider client={queryClient}>
        <MemoryRouter initialEntries={[initialRoute]}>
          {children}
        </MemoryRouter>
      </QueryClientProvider>
    );
  };
}

function setupDefaultHandlers() {
  server.use(
    http.get('/api/db/:dbId/analysis/sequence', () => {
      return HttpResponse.json(normalFixture);
    }),
    http.get('/api/db/:dbId/projects/:projectId/targets', () => {
      return HttpResponse.json({
        success: true,
        data: mockTargets,
        error: null,
        status: 'ready',
      });
    }),
    http.get('/api/db/:dbId/images', () => {
      return HttpResponse.json({
        success: true,
        data: mockImages,
        error: null,
        status: 'ready',
      });
    }),
    http.get('/api/db/:dbId/images/:imageId', () => {
      return HttpResponse.json({
        success: true,
        data: mockImages[0],
        error: null,
        status: 'ready',
      });
    }),
    http.put('/api/db/:dbId/images/:imageId/grade', () => {
      return HttpResponse.json({
        success: true,
        data: null,
        error: null,
        status: 'ready',
      });
    }),
    http.post('/api/db/:dbId/images/grade', async ({ request }) => {
      const body = await request.json() as { updates: Array<{ image_id: number }> };
      return HttpResponse.json({
        success: true,
        data: {
          updated: body.updates.length,
          previous: body.updates.map((u) => ({
            image_id: u.image_id,
            status: 'pending',
            reason: null,
          })),
        },
        error: null,
        status: 'ready',
      });
    }),
  );
}

describe('SequenceView: rendering states', () => {
  it('shows empty state when no project is selected', () => {
    render(<SequenceView />, { wrapper: createWrapper('/sequence?db=test') });
    expect(screen.getByText('Select a project to analyze image sequences')).toBeInTheDocument();
  });

  it('shows target selection when project is selected but no target', () => {
    server.use(
      http.get('/api/db/:dbId/projects/:projectId/targets', () => {
        return HttpResponse.json({
          success: true,
          data: mockTargets,
          error: null,
          status: 'ready',
        });
      }),
      http.get('/api/db/:dbId/images', () => {
        return HttpResponse.json({
          success: true,
          data: [],
          error: null,
          status: 'ready',
        });
      }),
    );

    render(<SequenceView />, { wrapper: createWrapper('/sequence?db=test&project=1') });
    expect(screen.getByText('Sequence Analysis')).toBeInTheDocument();
    expect(screen.getByText(/Select a target/)).toBeInTheDocument();
  });

  it('shows available targets as buttons', async () => {
    server.use(
      http.get('/api/db/:dbId/projects/:projectId/targets', () => {
        return HttpResponse.json({
          success: true,
          data: mockTargets,
          error: null,
          status: 'ready',
        });
      }),
      http.get('/api/db/:dbId/images', () => {
        return HttpResponse.json({
          success: true,
          data: [],
          error: null,
          status: 'ready',
        });
      }),
    );

    render(<SequenceView />, { wrapper: createWrapper('/sequence?db=test&project=1') });

    await waitFor(() => {
      expect(screen.getByText('M42')).toBeInTheDocument();
    });
    expect(screen.getByText('NGC7000')).toBeInTheDocument();
  });

  it('opens the only target in a project', async () => {
    server.use(
      http.get('/api/db/:dbId/projects/:projectId/targets', () => {
        return HttpResponse.json({
          success: true,
          data: [mockTargets[0]],
          error: null,
          status: 'ready',
        });
      }),
      http.get('/api/db/:dbId/images', () => {
        return HttpResponse.json({
          success: true,
          data: mockImages,
          error: null,
          status: 'ready',
        });
      }),
      http.get('/api/db/:dbId/analysis/sequence', () => {
        return HttpResponse.json(normalFixture);
      }),
    );
    let search = '';
    function LocationProbe() {
      search = useLocation().search;
      return null;
    }

    const Wrapper = createWrapper('/sequence?db=test&project=1');
    render(
      <Wrapper>
        <SequenceView />
        <LocationProbe />
      </Wrapper>
    );

    await waitFor(() => {
      expect(new URLSearchParams(search).get('target')).toBe('1');
    });
    expect((await screen.findAllByText('82')).length).toBeGreaterThan(0);
  });

  it('uses the current Grid image to choose a target', async () => {
    const selectedImageId = multiSessionFixture.data.sequences[1].images[1].image_id;
    const selectedImage = {
      ...mockImages[0],
      id: selectedImageId,
      target_id: 2,
      target_name: 'NGC7000',
    };
    server.use(
      http.get('/api/db/:dbId/projects/:projectId/targets', () => {
        return HttpResponse.json({
          success: true,
          data: mockTargets,
          error: null,
          status: 'ready',
        });
      }),
      http.get('/api/db/:dbId/images', () => {
        return HttpResponse.json({
          success: true,
          data: [...mockImages, selectedImage],
          error: null,
          status: 'ready',
        });
      }),
      http.get('/api/db/:dbId/analysis/sequence', () => {
        return HttpResponse.json(multiSessionFixture);
      }),
    );
    let search = '';
    function LocationProbe() {
      search = useLocation().search;
      return null;
    }

    const Wrapper = createWrapper(`/sequence?db=test&project=1&current=${selectedImageId}`);
    render(
      <Wrapper>
        <SequenceView />
        <LocationProbe />
      </Wrapper>
    );

    await waitFor(() => {
      expect(new URLSearchParams(search).get('target')).toBe('2');
    });
    expect(new URLSearchParams(search).get('current')).toBe(String(selectedImageId));
    const tabs = await screen.findAllByRole('button', { name: /L · .* \(5\)/ });
    expect(tabs[1]).toHaveAttribute('aria-pressed', 'true');
    expect(document.querySelector(`[data-card-image-id="${selectedImageId}"]`)).toHaveClass(
      'current-selection'
    );
  });

  it('clicking a target card keeps the db/project context (no blank analysis)', async () => {
    setupDefaultHandlers();

    // Probe the live router location so we can assert the URL after navigation.
    let search = '';
    function LocationProbe() {
      search = useLocation().search;
      return null;
    }

    const Wrapper = createWrapper('/sequence?db=test&project=1');
    render(
      <Wrapper>
        <SequenceView />
        <LocationProbe />
      </Wrapper>
    );

    // From the target-selection screen, click into a target's analysis.
    const card = await screen.findByText('M42');
    await userEvent.click(card);

    // The db slug (and project/target) must survive the navigation — dropping
    // ?db= is what stranded the user on a blank analysis view.
    await waitFor(() => {
      const params = new URLSearchParams(search);
      expect(params.get('db')).toBe('test');
      expect(params.get('project')).toBe('1');
      expect(params.get('target')).toBe('1'); // M42 = id 1
    });
  });

  it('shows loading state while analyzing', async () => {
    // Use a delayed response to catch the loading state
    server.use(
      http.get('/api/db/:dbId/analysis/sequence', async () => {
        await new Promise(resolve => setTimeout(resolve, 100));
        return HttpResponse.json(normalFixture);
      }),
      http.get('/api/db/:dbId/projects/:projectId/targets', () => {
        return HttpResponse.json({
          success: true,
          data: mockTargets,
          error: null,
          status: 'ready',
        });
      }),
      http.get('/api/db/:dbId/images', () => {
        return HttpResponse.json({
          success: true,
          data: mockImages,
          error: null,
          status: 'ready',
        });
      }),
    );

    render(<SequenceView />, { wrapper: createWrapper('/sequence?db=test&project=1&target=1') });

    expect(screen.getByText('Analyzing image sequences...')).toBeInTheDocument();
  });

  it('shows error state on analysis failure', async () => {
    server.use(
      http.get('/api/db/:dbId/analysis/sequence', () => {
        return HttpResponse.json(
          { success: false, data: null, error: 'Target not found', status: null },
          { status: 400 },
        );
      }),
      http.get('/api/db/:dbId/projects/:projectId/targets', () => {
        return HttpResponse.json({
          success: true,
          data: mockTargets,
          error: null,
          status: 'ready',
        });
      }),
      http.get('/api/db/:dbId/images', () => {
        return HttpResponse.json({
          success: true,
          data: mockImages,
          error: null,
          status: 'ready',
        });
      }),
    );

    render(<SequenceView />, { wrapper: createWrapper('/sequence?db=test&project=1&target=1') });

    await waitFor(() => {
      expect(screen.getByText(/Failed to analyze sequence/)).toBeInTheDocument();
    });
  });

  it('shows empty state when no sequences found', async () => {
    server.use(
      http.get('/api/db/:dbId/analysis/sequence', () => {
        return HttpResponse.json(emptyFixture);
      }),
      http.get('/api/db/:dbId/projects/:projectId/targets', () => {
        return HttpResponse.json({
          success: true,
          data: mockTargets,
          error: null,
          status: 'ready',
        });
      }),
      http.get('/api/db/:dbId/images', () => {
        return HttpResponse.json({
          success: true,
          data: mockImages,
          error: null,
          status: 'ready',
        });
      }),
    );

    render(<SequenceView />, { wrapper: createWrapper('/sequence?db=test&project=1&target=1') });

    await waitFor(() => {
      expect(screen.getByText(/No sequences found/)).toBeInTheDocument();
    });
  });
});

describe('SequenceView: quality display', () => {
  it('renders summary bar with quality counts', async () => {
    setupDefaultHandlers();

    render(<SequenceView />, { wrapper: createWrapper('/sequence?db=test&project=1&target=1') });

    await waitFor(() => {
      expect(screen.getByText('3 at 90–100')).toBeInTheDocument();
    }, { timeout: 3000 });
    expect(screen.getByText('4 at 70–89')).toBeInTheDocument();
    expect(screen.getByText('3 at 50–69')).toBeInTheDocument();
  }, 10000);

  it('renders image cards with quality badges', async () => {
    setupDefaultHandlers();

    render(<SequenceView />, { wrapper: createWrapper('/sequence?db=test&project=1&target=1') });

    await waitFor(() => {
      // Quality badges show percentage (e.g., "82" for 0.82)
      expect(screen.getAllByText('82').length).toBeGreaterThan(0);
    });
    // The night chip renders beside the badge even when both show the
    // same value: chips never appear or vanish between views.
    expect(document.querySelectorAll('.score-chip').length).toBeGreaterThan(0);
  });

  it('renders timeline text without non-uniform SVG scaling', async () => {
    setupDefaultHandlers();

    render(<SequenceView />, { wrapper: createWrapper('/sequence?db=test&project=1&target=1') });

    const timeline = await screen.findByRole('img', { name: 'Capture sequence comparison scores' });
    expect(timeline).not.toHaveAttribute('preserveAspectRatio', 'none');
    expect(timeline).toHaveAttribute('width', '400');
    expect(timeline).toHaveAttribute('height', '120');
  });

  it('marks each bar with its frame grade', async () => {
    setupDefaultHandlers();
    server.use(
      http.get('/api/db/:dbId/images', () => HttpResponse.json({
        success: true,
        data: mockImages.map(image => {
          if (image.id === 2) return { ...image, grading_status: 1 };
          if (image.id === 3) return { ...image, grading_status: 2, reject_reason: 'Clouds' };
          return image;
        }),
        error: null,
        status: 'ready',
      })),
    );

    render(<SequenceView />, { wrapper: createWrapper('/sequence?db=test&project=1&target=1') });

    await waitFor(() => {
      expect(document.querySelectorAll('.sequence-grade-mark')).toHaveLength(10);
    });
    const mark = (id: number) =>
      document.querySelector(`.sequence-grade-mark[data-grade-image-id="${id}"]`);
    expect(mark(2)).toHaveAttribute('data-grade', 'accepted');
    expect(mark(2)).toHaveAttribute('fill', 'var(--color-success)');
    expect(mark(3)).toHaveAttribute('data-grade', 'rejected');
    expect(mark(3)).toHaveAttribute('fill', 'var(--color-error)');
    expect(mark(1)).toHaveAttribute('data-grade', 'pending');
    // The bar's tooltip leads with the grade.
    const barTitle = (id: number) => document.querySelector(
      `.sequence-timeline rect[data-image-id="${id}"] title`,
    )?.textContent;
    expect(barTitle(3)).toMatch(/^Rejected: Clouds\. /);
    expect(barTitle(2)).toMatch(/^Accepted\. /);
    expect(barTitle(1)).toMatch(/^Pending\. /);
  });

  it('keeps grade marks under their bars and clear of their neighbours', async () => {
    const frames = 300;
    const template = normalFixture.data.sequences[0];
    const images = Array.from({ length: frames }, (_, i) => ({
      ...template.images[i % template.images.length],
      image_id: i + 1,
    }));
    setupDefaultHandlers();
    server.use(
      http.get('/api/db/:dbId/analysis/sequence', () => HttpResponse.json({
        ...normalFixture,
        data: {
          ...normalFixture.data,
          sequences: [{ ...template, image_count: frames, images }],
        },
      })),
      http.get('/api/db/:dbId/images', () => HttpResponse.json({
        success: true,
        data: images.map((image, i) => ({
          ...mockImages[0],
          id: image.image_id,
          grading_status: i % 3,
        })),
        error: null,
        status: 'ready',
      })),
    );

    render(<SequenceView />, { wrapper: createWrapper('/sequence?db=test&project=1&target=1') });

    await waitFor(() => {
      expect(document.querySelectorAll('.sequence-grade-mark')).toHaveLength(frames);
    });
    const timeline = screen.getByRole('img', { name: 'Capture sequence comparison scores' });
    expect(timeline).toHaveAttribute('height', '120');
    const box = (element: Element) => {
      const x = Number(element.getAttribute('x'));
      const y = Number(element.getAttribute('y'));
      return {
        left: x,
        right: x + Number(element.getAttribute('width')),
        top: y,
        bottom: y + Number(element.getAttribute('height')),
      };
    };
    const bars = [...document.querySelectorAll('.sequence-timeline rect[data-image-id]')].map(box);
    const marks = [...document.querySelectorAll('.sequence-grade-mark')].map(box);
    marks.forEach((mark, i) => {
      const bar = bars[i];
      expect(mark.top).toBeGreaterThan(bar.bottom);
      expect(mark.bottom).toBeLessThanOrEqual(120);
      expect(mark.right - mark.left).toBeLessThanOrEqual(bar.right - bar.left + 1e-9);
      expect((mark.left + mark.right) / 2).toBeCloseTo((bar.left + bar.right) / 2, 6);
      if (i > 0) expect(mark.left).toBeGreaterThanOrEqual(marks[i - 1].right - 1e-9);
    });
  });

  it('shows cloud event badges when clouds are detected', async () => {
    server.use(
      http.get('/api/db/:dbId/analysis/sequence', () => {
        return HttpResponse.json(cloudsFixture);
      }),
      http.get('/api/db/:dbId/projects/:projectId/targets', () => {
        return HttpResponse.json({
          success: true,
          data: mockTargets,
          error: null,
          status: 'ready',
        });
      }),
      http.get('/api/db/:dbId/images', () => {
        return HttpResponse.json({
          success: true,
          data: mockImages,
          error: null,
          status: 'ready',
        });
      }),
    );

    render(<SequenceView />, { wrapper: createWrapper('/sequence?db=test&project=1&target=1') });

    await waitFor(() => {
      expect(screen.getByText(/cloud event/i)).toBeInTheDocument();
    });
  });

  it("lists a suspect pill's frames and goes to one without changing the selection", async () => {
    server.use(
      http.get('/api/db/:dbId/analysis/sequence', () => HttpResponse.json(cloudsFixture)),
      http.get('/api/db/:dbId/projects/:projectId/targets', () =>
        HttpResponse.json({ success: true, data: mockTargets, error: null, status: 'ready' })),
      http.get('/api/db/:dbId/images', () =>
        HttpResponse.json({ success: true, data: mockImages, error: null, status: 'ready' })),
    );
    const user = userEvent.setup();
    render(<SequenceView />, { wrapper: createWrapper('/sequence?db=test&project=1&target=1') });

    const pill = await screen.findByRole('button', { name: '2 cloud events' });
    expect(pill).toHaveAttribute('aria-expanded', 'false');
    await user.click(pill);
    expect(pill).toHaveAttribute('aria-expanded', 'true');
    const list = screen.getByRole('region', { name: 'Likely clouds' });
    expect(list).toHaveTextContent('2 frames');
    const frames = within(list).getAllByRole('button').filter(button => button.classList.contains('sequence-issue-frame'));
    expect(frames).toHaveLength(2);

    await user.click(frames[1]);
    await waitFor(() => expect(document.querySelector('[data-card-image-id="105"]')!.closest('.sequence-image-card'))
      .toHaveClass('current-selection'));
    expect(frames[1]).toHaveAttribute('aria-current', 'true');
    expect(document.querySelectorAll('.sequence-image-card.selected')).toHaveLength(0);

    // The pill closes its list again.
    await user.click(pill);
    expect(screen.queryByRole('region', { name: 'Likely clouds' })).not.toBeInTheDocument();

    // Space on the focused pill presses it, and leaves the frame unselected.
    pill.focus();
    await user.keyboard(' ');
    expect(pill).toHaveAttribute('aria-expanded', 'true');
    expect(document.querySelectorAll('.sequence-image-card.selected')).toHaveLength(0);
    const reopened = screen.getByRole('region', { name: 'Likely clouds' });
    within(reopened).getAllByRole('button')
      .filter(button => button.classList.contains('sequence-issue-frame'))
      .forEach(button => expect(button).toHaveAccessibleName(/, score \d+$/));

    // × closes the list and hands focus back to the pill.
    await user.click(screen.getByRole('button', { name: 'Close the list' }));
    expect(pill).toHaveFocus();
  });

  it('shows category labels on cloud-affected images', async () => {
    server.use(
      http.get('/api/db/:dbId/analysis/sequence', () => {
        return HttpResponse.json(cloudsFixture);
      }),
      http.get('/api/db/:dbId/projects/:projectId/targets', () => {
        return HttpResponse.json({
          success: true,
          data: mockTargets,
          error: null,
          status: 'ready',
        });
      }),
      http.get('/api/db/:dbId/images', () => {
        return HttpResponse.json({
          success: true,
          data: mockImages,
          error: null,
          status: 'ready',
        });
      }),
    );

    render(<SequenceView />, { wrapper: createWrapper('/sequence?db=test&project=1&target=1') });

    await waitFor(() => {
      // formatCategory converts "likely_clouds" to "Likely Clouds"
      const labels = screen.getAllByText('Likely Clouds');
      expect(labels.length).toBeGreaterThanOrEqual(1);
    });
  });
});

describe('SequenceView: interactions', () => {
  it('toggles image selection on click', async () => {
    setupDefaultHandlers();
    const user = userEvent.setup();

    render(<SequenceView />, { wrapper: createWrapper('/sequence?db=test&project=1&target=1') });

    await waitFor(() => {
      expect(screen.getAllByText('82').length).toBeGreaterThan(0);
    });

    // Find image cards and click one
    const cards = document.querySelectorAll('.sequence-image-card');
    expect(cards.length).toBeGreaterThan(0);

    await user.click(cards[0]);

    // After clicking, the card should have the 'selected' class
    expect(cards[0].classList.contains('selected')).toBe(true);

    // Click again to deselect
    await user.click(cards[0]);
    expect(cards[0].classList.contains('selected')).toBe(false);
  });

  it('changes thumbnail size and keeps it in the URL', async () => {
    setupDefaultHandlers();
    let search = '';
    function LocationProbe() {
      search = useLocation().search;
      return null;
    }

    const Wrapper = createWrapper('/sequence?db=test&project=1&target=1');
    render(
      <Wrapper>
        <SequenceView />
        <LocationProbe />
      </Wrapper>
    );

    await screen.findAllByText('82');
    const size = screen.getByLabelText('Size');
    expect(size).toHaveValue('150');

    fireEvent.change(size, { target: { value: '500' } });

    await waitFor(() => {
      expect(new URLSearchParams(search).get('size')).toBe('500');
    });
    expect(document.querySelector('.sequence-strip')).toHaveStyle({
      gridTemplateColumns: 'repeat(auto-fill, minmax(min(500px, 100%), 1fr))',
    });
    expect(screen.getByText('500px')).toBeInTheDocument();
  });

  it('moves the cursor with arrows and toggles selection with Space', async () => {
    setupDefaultHandlers();

    render(<SequenceView />, { wrapper: createWrapper('/sequence?db=test&project=1&target=1') });

    await waitFor(() => {
      expect(document.querySelectorAll('.sequence-image-card')).toHaveLength(10);
    });
    const cards = document.querySelectorAll('.sequence-image-card');
    await waitFor(() => expect(cards[0]).toHaveClass('current-selection'));

    fireEvent.keyDown(document, { key: ' ', code: 'Space' });
    expect(cards[0]).toHaveClass('selected');

    fireEvent.keyDown(document, { key: 'ArrowRight', code: 'ArrowRight' });
    await waitFor(() => expect(cards[1]).toHaveClass('current-selection'));
    expect(cards[0]).toHaveClass('selected');

    fireEvent.keyDown(document, { key: ' ', code: 'Space' });
    expect(cards[1]).toHaveClass('selected');

    fireEvent.keyDown(document, { key: 'ArrowLeft', code: 'ArrowLeft' });
    await waitFor(() => expect(cards[0]).toHaveClass('current-selection'));
  });

  it('selects a range with Shift-click', async () => {
    setupDefaultHandlers();

    render(<SequenceView />, { wrapper: createWrapper('/sequence?db=test&project=1&target=1') });

    await waitFor(() => {
      expect(document.querySelectorAll('.sequence-image-card')).toHaveLength(10);
    });
    const cards = document.querySelectorAll('.sequence-image-card');
    fireEvent.click(cards[2], { shiftKey: true });

    await waitFor(() => {
      expect(document.querySelectorAll('.sequence-image-card.selected')).toHaveLength(3);
    });
    expect(cards[0]).toHaveClass('selected');
    expect(cards[1]).toHaveClass('selected');
    expect(cards[2]).toHaveClass('selected');

    fireEvent.click(cards[1], { shiftKey: true });
    await waitFor(() => {
      expect(document.querySelectorAll('.sequence-image-card.selected')).toHaveLength(2);
    });
    expect(cards[2]).not.toHaveClass('selected');
  });

  it('selects a range with Shift-click in the quality chart', async () => {
    setupDefaultHandlers();

    render(<SequenceView />, { wrapper: createWrapper('/sequence?db=test&project=1&target=1') });

    await waitFor(() => {
      expect(document.querySelectorAll('.sequence-timeline rect[data-image-id]')).toHaveLength(10);
    });
    const bars = document.querySelectorAll('.sequence-timeline rect[data-image-id]');
    fireEvent.click(bars[0]);
    fireEvent.click(bars[2], { shiftKey: true });

    await waitFor(() => {
      expect(document.querySelectorAll('.sequence-image-card.selected')).toHaveLength(3);
    });
  });

  it('selects images below threshold', async () => {
    setupDefaultHandlers();
    const user = userEvent.setup();

    render(<SequenceView />, { wrapper: createWrapper('/sequence?db=test&project=1&target=1') });

    await waitFor(() => {
      expect(screen.getByLabelText('Select frames')).toBeInTheDocument();
    });

    // The default cutoff of 50 selects none of the fixture's frames (all
    // score 70 or more), so move it to 80.
    const slider = screen.getByLabelText('Score cutoff');
    // fireEvent is more reliable for range inputs than userEvent
    const { fireEvent } = await import('@testing-library/react');
    fireEvent.change(slider, { target: { value: '80' } });

    await user.selectOptions(screen.getByLabelText('Select frames'), 'below-cutoff');

    // Images with quality_score < 0.80: IDs 3 (0.75), 5 (0.70), 7 (0.77), 10 (0.72)
    // After selecting, the review action should appear with the selected count.
    await waitFor(() => {
      expect(screen.getByText('4 selected')).toBeInTheDocument();
      expect(screen.getByText('Review rejection')).toBeInTheDocument();
    });
  });

  it('selects and marks the lights the calibration library serves poorly', async () => {
    setupDefaultHandlers();
    server.use(
      http.get('/api/db/:dbId/calibration-health/lights', () => HttpResponse.json({ success: true, error: null, status: 'ready', data: {
        lights: [
          { image_id: 2, level: 'poor', codes: ['cannot_calibrate'] },
          { image_id: 4, level: 'poor', codes: ['thin_dark'] },
          { image_id: 6, level: 'check', codes: ['old_flats'] },
        ],
        stale_projects: [],
        running: false,
      } })),
    );
    const user = userEvent.setup();

    render(<SequenceView />, { wrapper: createWrapper('/sequence?db=test&project=1&target=1') });

    await waitFor(() => expect(screen.getAllByTestId('calibration-chip')).toHaveLength(3));
    await user.selectOptions(screen.getByLabelText('Select frames'), 'poor-calibration');
    await waitFor(() => expect(screen.getByText('2 selected')).toBeInTheDocument());
  });

  it('holds the Poor calibration choice while the project\'s marks are stale', async () => {
    setupDefaultHandlers();
    server.use(
      http.get('/api/db/:dbId/calibration-health/lights', () => HttpResponse.json({ success: true, error: null, status: 'ready', data: {
        lights: [
          { image_id: 2, level: 'poor', codes: ['cannot_calibrate'] },
          { image_id: 4, level: 'poor', codes: ['thin_dark'] },
        ],
        stale_projects: [1],
        running: false,
      } })),
    );

    render(<SequenceView />, { wrapper: createWrapper('/sequence?db=test&project=1&target=1') });

    // The marks still show; the rule that leads to a reject waits.
    await waitFor(() => expect(screen.getAllByTestId('calibration-chip')).toHaveLength(2));
    const option = screen.getByRole('option', { name: 'Poor calibration (updating)' });
    expect(option).toBeDisabled();
    fireEvent.change(screen.getByLabelText('Select frames'), { target: { value: 'poor-calibration' } });
    expect(screen.queryByText(/[1-9] selected/)).not.toBeInTheDocument();
    expect(screen.queryByText('Review rejection')).not.toBeInTheDocument();
  });

  it('uses a selection preset as the base for the next Shift-click range', async () => {
    setupDefaultHandlers();
    const user = userEvent.setup();

    render(<SequenceView />, { wrapper: createWrapper('/sequence?db=test&project=1&target=1') });

    await waitFor(() => {
      expect(document.querySelectorAll('.sequence-image-card')).toHaveLength(10);
    });
    const cards = document.querySelectorAll('.sequence-image-card');
    fireEvent.click(cards[0]);
    fireEvent.click(cards[8]);

    fireEvent.change(screen.getByLabelText('Score cutoff'), { target: { value: '80' } });
    await user.selectOptions(screen.getByLabelText('Select frames'), 'below-cutoff');
    await waitFor(() => expect(screen.getByText('4 selected')).toBeInTheDocument());

    fireEvent.click(cards[9], { shiftKey: true });

    await waitFor(() => expect(screen.getByText('5 selected')).toBeInTheDocument());
    expect(cards[0]).not.toHaveClass('selected');
    expect(cards[2]).toHaveClass('selected');
    expect(cards[4]).toHaveClass('selected');
    expect(cards[6]).toHaveClass('selected');
    expect(cards[8]).toHaveClass('selected');
    expect(cards[9]).toHaveClass('selected');
  });

  it('shows "Select Clouded" button and selects cloud runs', async () => {
    server.use(
      http.get('/api/db/:dbId/analysis/sequence', () => {
        return HttpResponse.json(cloudsFixture);
      }),
      http.get('/api/db/:dbId/projects/:projectId/targets', () => {
        return HttpResponse.json({
          success: true,
          data: mockTargets,
          error: null,
          status: 'ready',
        });
      }),
      http.get('/api/db/:dbId/images', () => {
        return HttpResponse.json({
          success: true,
          data: mockImages,
          error: null,
          status: 'ready',
        });
      }),
    );

    const user = userEvent.setup();

    render(<SequenceView />, { wrapper: createWrapper('/sequence?db=test&project=1&target=1') });

    await waitFor(() => {
      expect(screen.getByLabelText('Select frames')).toBeInTheDocument();
    });

    await user.selectOptions(screen.getByLabelText('Select frames'), 'clouded');

    // The cloud fixture has 2 consecutive cloud images (IDs 104, 105)
    // selectCloudedSequence selects runs of >= 2 bad images
    await waitFor(() => {
      expect(screen.getByText('2 selected')).toBeInTheDocument();
      expect(screen.getByText('Review rejection')).toBeInTheDocument();
    });
  });

  it('clears selection when Clear button is clicked', async () => {
    server.use(
      http.get('/api/db/:dbId/analysis/sequence', () => {
        return HttpResponse.json(cloudsFixture);
      }),
      http.get('/api/db/:dbId/projects/:projectId/targets', () => {
        return HttpResponse.json({
          success: true,
          data: mockTargets,
          error: null,
          status: 'ready',
        });
      }),
      http.get('/api/db/:dbId/images', () => {
        return HttpResponse.json({
          success: true,
          data: mockImages,
          error: null,
          status: 'ready',
        });
      }),
    );

    const user = userEvent.setup();

    render(<SequenceView />, { wrapper: createWrapper('/sequence?db=test&project=1&target=1') });

    await waitFor(() => {
      expect(screen.getByLabelText('Select frames')).toBeInTheDocument();
    });

    // Select clouded images first
    await user.selectOptions(screen.getByLabelText('Select frames'), 'clouded');

    await waitFor(() => {
      expect(screen.getByText('Review rejection')).toBeInTheDocument();
    });

    // Click Clear
    await user.click(screen.getByRole('button', { name: 'Clear' }));

    // Reject button should disappear after clearing
    await waitFor(() => {
      expect(screen.queryByText('Review rejection')).not.toBeInTheDocument();
    });
  });
});

describe('SequenceView: selection rules', () => {
  // Normal fixture scores, in card order: 0.82 0.88 0.75 0.91 0.70 0.85
  // 0.77 0.90 0.83 0.72.
  function renderWithLocation(route = '/sequence?db=test&project=1&target=1') {
    const location = { search: '' };
    function LocationProbe() {
      location.search = useLocation().search;
      return null;
    }
    const Wrapper = createWrapper(route);
    render(
      <Wrapper>
        <SequenceView />
        <LocationProbe />
      </Wrapper>
    );
    return () => new URLSearchParams(location.search);
  }

  async function cards() {
    await waitFor(() => {
      expect(document.querySelectorAll('.sequence-image-card')).toHaveLength(10);
    });
    return document.querySelectorAll('.sequence-image-card');
  }

  it('keeps the rule on and selects again when the cutoff moves', async () => {
    setupDefaultHandlers();
    const user = userEvent.setup();
    const params = renderWithLocation();
    await cards();

    const cutoff = screen.getByLabelText('Score cutoff');
    fireEvent.change(cutoff, { target: { value: '80' } });
    expect(screen.getByRole('option', { name: 'Below the cutoff (4)' })).toBeInTheDocument();
    await user.selectOptions(screen.getByLabelText('Select frames'), 'below-cutoff');
    await waitFor(() => expect(screen.getByText('4 selected')).toBeInTheDocument());
    await waitFor(() => expect(params().get('selectRule')).toBe('below-cutoff'));
    expect(params().get('cutoff')).toBe('0.80');
    expect(screen.getByLabelText('Select frames')).toHaveValue('below-cutoff');
    expect(screen.getByRole('button', { name: 'Stop rule' })).toBeInTheDocument();
    expect(document.querySelector('.sequence-selection-bar')).toHaveTextContent('Rule: Below the cutoff');

    // No reselecting: the rule answers again for each cutoff.
    fireEvent.change(cutoff, { target: { value: '75' } });
    await waitFor(() => expect(screen.getByText('2 selected')).toBeInTheDocument());
    fireEvent.change(cutoff, { target: { value: '85' } });
    await waitFor(() => expect(screen.getByText('6 selected')).toBeInTheDocument());
    expect(params().get('selectRule')).toBe('below-cutoff');
  });

  it('keeps frames clicked by hand when the cutoff moves', async () => {
    setupDefaultHandlers();
    const user = userEvent.setup();
    renderWithLocation();
    const strip = await cards();

    fireEvent.change(screen.getByLabelText('Score cutoff'), { target: { value: '80' } });
    await user.selectOptions(screen.getByLabelText('Select frames'), 'below-cutoff');
    await waitFor(() => expect(screen.getByText('4 selected')).toBeInTheDocument());

    // Out by hand: 0.70. In by hand: 0.82.
    fireEvent.click(strip[4]);
    fireEvent.click(strip[0]);
    await waitFor(() => expect(screen.getByText('4 selected')).toBeInTheDocument());
    expect(document.querySelector('.sequence-selection-bar')).toHaveTextContent('2 changed by hand');

    fireEvent.change(screen.getByLabelText('Score cutoff'), { target: { value: '85' } });
    // The rule adds 0.83; 0.70 stays out and 0.82 stays in.
    await waitFor(() => expect(screen.getByText('5 selected')).toBeInTheDocument());
    expect(strip[0]).toHaveClass('selected');
    expect(strip[4]).not.toHaveClass('selected');
    expect(strip[8]).toHaveClass('selected');
    expect(screen.getByLabelText('Select frames')).toHaveValue('below-cutoff');
  });

  it('stops the rule but keeps its frames, and Clear empties both', async () => {
    setupDefaultHandlers();
    const user = userEvent.setup();
    const params = renderWithLocation();
    await cards();

    const cutoff = screen.getByLabelText('Score cutoff');
    fireEvent.change(cutoff, { target: { value: '80' } });
    await user.selectOptions(screen.getByLabelText('Select frames'), 'below-cutoff');
    await waitFor(() => expect(screen.getByText('4 selected')).toBeInTheDocument());

    await user.click(screen.getByRole('button', { name: 'Stop rule' }));
    await waitFor(() => expect(params().get('selectRule')).toBeNull());
    expect(screen.getByLabelText('Select frames')).toHaveValue('');
    fireEvent.change(cutoff, { target: { value: '90' } });
    await waitFor(() => expect(params().get('cutoff')).toBe('0.90'));
    expect(screen.getByText('4 selected')).toBeInTheDocument();

    await user.selectOptions(screen.getByLabelText('Select frames'), 'below-cutoff');
    await waitFor(() => expect(screen.getByText('8 selected')).toBeInTheDocument());
    await user.click(screen.getByRole('button', { name: 'Clear' }));
    await waitFor(() => expect(params().get('selectRule')).toBeNull());
    expect(params().get('selected')).toBeNull();
    expect(screen.getByText('0 selected')).toBeInTheDocument();
  });

  it('keeps the rule on after a reject, and an undo does not select the frames again', async () => {
    setupDefaultHandlers();
    const words = ['pending', 'accepted', 'rejected'];
    const grades = new Map<number, number>(mockImages.map(image => [image.id, 0]));
    const rejected = () => [...grades.values()].filter(grade => grade === 2).length;
    server.use(
      http.get('/api/db/:dbId/images', () => HttpResponse.json({
        success: true,
        data: mockImages.map(image => ({ ...image, grading_status: grades.get(image.id) })),
        error: null,
        status: 'ready',
      })),
      http.post('/api/db/:dbId/images/grade', async ({ request }) => {
        const body = await request.json() as { updates: Array<{ image_id: number; status: string }> };
        const previous = body.updates.map(update => ({
          image_id: update.image_id,
          status: words[grades.get(update.image_id) ?? 0],
          reason: null,
        }));
        body.updates.forEach(update => grades.set(update.image_id, words.indexOf(update.status)));
        return HttpResponse.json({
          success: true,
          data: { updated: body.updates.length, previous },
          error: null,
          status: 'ready',
        });
      }),
    );
    const user = userEvent.setup();
    const params = renderWithLocation();
    await cards();

    fireEvent.change(screen.getByLabelText('Score cutoff'), { target: { value: '80' } });
    await user.selectOptions(screen.getByLabelText('Select frames'), 'below-cutoff');
    await waitFor(() => expect(screen.getByText('4 selected')).toBeInTheDocument());

    await user.click(screen.getByText('Review rejection'));
    await user.click(screen.getByText(/Reject selected \(4\)/));
    await waitFor(() => expect(rejected()).toBe(4));

    // The rule stays on with nothing selected, and counts what is left.
    await waitFor(() => expect(screen.getByText('0 selected')).toBeInTheDocument());
    expect(params().get('selectRule')).toBe('below-cutoff');
    expect(screen.getByLabelText('Select frames')).toHaveValue('below-cutoff');
    await waitFor(() => expect(screen.getByRole('option', { name: 'Below the cutoff (0)' })).toBeInTheDocument());
    expect(document.querySelector('.sequence-selection-bar')).not.toHaveTextContent('changed by hand');

    // An undo brings the frames back to the count, not into the selection.
    await user.click(document.querySelector<HTMLButtonElement>('.undo-button')!);
    await waitFor(() => expect(rejected()).toBe(0));
    await waitFor(() => expect(screen.getByRole('option', { name: 'Below the cutoff (4)' })).toBeInTheDocument());
    // Let the rule answer the change before looking.
    await act(() => new Promise(resolve => setTimeout(resolve, 100)));
    expect(screen.getByText('0 selected')).toBeInTheDocument();
    await user.click(document.querySelector<HTMLButtonElement>('.redo-button')!);
    await waitFor(() => expect(rejected()).toBe(4));
    await waitFor(() => expect(screen.getByRole('option', { name: 'Below the cutoff (0)' })).toBeInTheDocument());

    // A higher cutoff picks the next frames, not the rejected ones.
    fireEvent.change(screen.getByLabelText('Score cutoff'), { target: { value: '85' } });
    await waitFor(() => expect(screen.getByText('2 selected')).toBeInTheDocument());
  });

  it('opens with the rule the URL holds, and keeps a selection it carries', async () => {
    setupDefaultHandlers();
    renderWithLocation('/sequence?db=test&project=1&target=1&cutoff=0.80&selectRule=below-cutoff');
    await cards();
    await waitFor(() => expect(screen.getByText('4 selected')).toBeInTheDocument());
    expect(screen.getByLabelText('Score cutoff')).toHaveValue('80');
    expect(screen.getByLabelText('Select frames')).toHaveValue('below-cutoff');
  });

  it('cuts by HFR over the readings on screen, and the rule follows', async () => {
    setupDefaultHandlers();
    const user = userEvent.setup();
    const params = renderWithLocation();
    await cards();

    await user.selectOptions(screen.getByLabelText('Cutoff measure'), 'hfr');
    await waitFor(() => expect(params().get('cutoffBy')).toBe('hfr'));
    const slider = screen.getByLabelText('HFR cutoff');
    expect(slider).toHaveAttribute('min', '2');
    expect(slider).toHaveAttribute('max', '2.9');
    // The default sits 30% over the sharp frames' 10th percentile, 2.09.
    expect(slider).toHaveValue('2.72');
    expect(document.querySelector('.sequence-timeline svg')).toHaveAttribute('data-metric', 'hfr');

    fireEvent.change(slider, { target: { value: '2.65' } });
    // Kept as a share of the sharp frames' 10th-percentile HFR, 2.09.
    await waitFor(() => expect(params().get('hfrCutoff')).toBe('1.2679'));
    expect(screen.getByRole('option', { name: 'HFR above the cutoff (3)' })).toBeInTheDocument();
    await user.selectOptions(screen.getByLabelText('Select frames'), 'below-cutoff');
    await waitFor(() => expect(screen.getByText('3 selected')).toBeInTheDocument());
    const strip = document.querySelectorAll('.sequence-image-card');
    expect(strip[9]).toHaveClass('below-threshold');
    expect(strip[0]).not.toHaveClass('below-threshold');

    // Stars count fewer as worse; the rule selects again in the new measure.
    await user.selectOptions(screen.getByLabelText('Cutoff measure'), 'stars');
    fireEvent.change(screen.getByLabelText('Stars cutoff'), { target: { value: '720' } });
    await waitFor(() => expect(screen.getByText('4 selected')).toBeInTheDocument());
    expect(document.querySelector('.sequence-selection-bar')).toHaveTextContent('Rule: Fewer stars than the cutoff');

    // Back to the score: its slider runs 0 to 100, and the others keep theirs.
    await user.selectOptions(screen.getByLabelText('Cutoff measure'), 'score');
    await waitFor(() => expect(params().get('cutoffBy')).toBeNull());
    expect(screen.getByLabelText('Score cutoff')).toHaveAttribute('max', '100');
    expect(params().get('hfrCutoff')).toBe('1.2679');
    // 720 of the 90th-percentile 955 stars.
    expect(params().get('starCutoff')).toBe('0.7539');
  });

  it('marks where the frames cross into another hour without moving a card', async () => {
    setupDefaultHandlers();
    server.use(http.get('/api/db/:dbId/images', () => HttpResponse.json({
      success: true,
      // Ten minutes apart over an hour and a half.
      data: mockImages.map((image, i) => ({ ...image, acquired_date: 1705352400 + i * 600 })),
      error: null,
      status: 'ready',
    })));
    renderWithLocation();
    await cards();
    await waitFor(() => {
      expect(document.querySelectorAll(".sequence-strip > .time-slot[data-time-break='hour']").length)
        .toBeGreaterThan(0);
    });
    expect(document.querySelectorAll(".sequence-strip > .time-slot[data-time-break='night']")).toHaveLength(0);
    expect(document.querySelectorAll('.sequence-strip > .time-slot')).toHaveLength(10);
    expect(document.querySelector('.time-break-label')?.textContent).toMatch(/^\d\d:00$/);
  });

  it('draws nights, nights only, or no marks as the View panel chooses', async () => {
    setupDefaultHandlers();
    server.use(http.get('/api/db/:dbId/images', () => HttpResponse.json({
      success: true,
      // Ten minutes apart, crossing an hour; the server names two nights.
      data: mockImages.map((image, i) => ({
        ...image,
        acquired_date: 1705352400 + i * 600,
        night: i < 5 ? '2024-01-15' : '2024-01-16',
      })),
      error: null,
      status: 'ready',
    })));
    const before = getDisplayPreferences();
    try {
      const user = userEvent.setup();
      renderWithLocation();
      await cards();
      const marks = (kind: string) =>
        document.querySelectorAll(`.sequence-strip > .time-slot[data-time-break='${kind}']`).length;
      // The night the image list names, not the catalog's split.
      await waitFor(() => expect(marks('night')).toBe(1));
      expect(document.querySelectorAll('.sequence-strip > .time-slot')[5]).toHaveAttribute('data-time-break', 'night');
      expect(marks('hour')).toBeGreaterThan(0);

      await user.selectOptions(screen.getByLabelText('Marks'), 'nights');
      expect(getDisplayPreferences().timeMarks).toBe('nights');
      await waitFor(() => expect(marks('hour')).toBe(0));
      expect(marks('night')).toBe(1);

      await user.selectOptions(screen.getByLabelText('Marks'), 'off');
      await waitFor(() => expect(marks('night')).toBe(0));
      expect(document.querySelector('.time-break-label')).toBeNull();
    } finally {
      setDisplayPreferences(before);
    }
  });

  it('splits nights at the catalog\'s quiet hours when the View panel asks, through its link', async () => {
    setupDefaultHandlers();
    const asked: (string | null)[] = [];
    server.use(http.get('/api/db/:dbId/images', ({ request }) => {
      asked.push(new URL(request.url).searchParams.get('nights'));
      return HttpResponse.json({ success: true, data: mockImages, error: null, status: 'ready' });
    }));
    const user = userEvent.setup();
    const params = renderWithLocation();
    await cards();
    const choice = screen.getByLabelText('Nights end');
    expect(choice).toHaveValue('rig');
    expect([...choice.querySelectorAll('option')].map((option) => option.textContent))
      .toEqual(["At each rig's noon (setting)", 'Same time for all rigs']);
    expect(asked.every((value) => value === null)).toBe(true);

    await user.selectOptions(choice, 'catalog');
    // The frames stay on screen while the new nights load.
    expect(document.querySelectorAll('.sequence-image-card')).toHaveLength(10);
    await waitFor(() => expect(params().get('nights')).toBe('catalog'));
    await waitFor(() => expect(asked).toContain('catalog'));
    expect(choice).toHaveClass('is-set');
    expect(screen.getByRole('button', { name: /View \(nights: same for all rigs\)/ })).toBeInTheDocument();

    // The setting's own choice clears the link.
    await user.selectOptions(choice, 'rig');
    await waitFor(() => expect(params().get('nights')).toBeNull());
  });

  it('keeps the clicks a reloaded URL carries', async () => {
    setupDefaultHandlers();
    renderWithLocation('/sequence?db=test&project=1&target=1&cutoff=0.80&selectRule=below-cutoff&selected=1,3,7,10');
    const strip = await cards();
    await waitFor(() => expect(screen.getByText('4 selected')).toBeInTheDocument());
    expect(strip[0]).toHaveClass('selected');
    expect(strip[4]).not.toHaveClass('selected');
    expect(document.querySelector('.sequence-selection-bar')).toHaveTextContent('2 changed by hand');
  });
});

describe('SequenceView: multi-session', () => {
  function setupMultiSessionHandlers(rollup = multiSessionRollup) {
    server.use(
      http.get('/api/db/:dbId/analysis/sequence', () => {
        return HttpResponse.json({
          ...multiSessionFixture,
          data: {
            ...multiSessionFixture.data,
            target_filter_rollups: [rollup],
          },
        });
      }),
      http.get('/api/db/:dbId/projects/:projectId/targets', () => {
        return HttpResponse.json({
          success: true,
          data: mockTargets,
          error: null,
          status: 'ready',
        });
      }),
      http.get('/api/db/:dbId/images', () => {
        return HttpResponse.json({
          success: true,
          data: [],
          error: null,
          status: 'ready',
        });
      }),
    );
  }

  it('reports frames without enough matching capture settings', async () => {
    setupMultiSessionHandlers({
      ...multiSessionRollup,
      unavailable_image_count: 2,
    });

    render(<SequenceView />, { wrapper: createWrapper('/sequence?db=test&project=1&target=2') });

    expect(await screen.findByText(
      /2 not comparable across sessions/,
    )).toBeInTheDocument();
  });

  it('renders sequence tabs for multiple sessions', async () => {
    setupMultiSessionHandlers();

    render(<SequenceView />, { wrapper: createWrapper('/sequence?db=test&project=1&target=2') });

    await waitFor(() => {
      // Each tab shows the filter, session time, and image count.
      const tabs = screen.getAllByRole('button', { name: /L · .* \(5\)/ });
      expect(tabs).toHaveLength(2);
      const year = new Date(
        multiSessionFixture.data.sequences[0].session_start * 1000,
      ).getFullYear();
      expect(tabs[0]).toHaveTextContent(String(year));
      // Only the all-sessions tab is marked out from the sessions, and it
      // starts the filter's row.
      tabs.forEach(tab => expect(tab).not.toHaveClass('sequence-tab-all-sessions'));
      tabs.forEach(tab => expect(tab).not.toHaveClass('sequence-tab-filter-start'));
    });
    const allSessions = screen.getByRole('button', { name: 'L · All sessions (10)' });
    expect(allSessions).toHaveAttribute('aria-pressed', 'true');
    expect(allSessions).toHaveClass('sequence-tab-all-sessions');
    expect(allSessions).toHaveClass('sequence-tab-filter-start');
  });

  it('compares all stack candidates without replacing session scores', async () => {
    setupMultiSessionHandlers();
    const user = userEvent.setup();

    render(<SequenceView />, { wrapper: createWrapper('/sequence?db=test&project=1&target=2') });

    const rollupTab = await screen.findByRole('button', { name: 'L · All sessions (10)' });
    expect(rollupTab).toHaveAttribute('aria-pressed', 'true');
    expect(document.querySelectorAll('.sequence-image-card')).toHaveLength(10);
    expect(screen.getByText('Stack comparison · matching capture settings across all sessions')).toBeInTheDocument();
    expect(document.querySelector('[data-card-image-id="201"] .quality-badge')).toHaveTextContent('42');

    await user.selectOptions(screen.getByLabelText('Select frames'), 'below-cutoff');
    await user.click(screen.getByRole('button', { name: 'Review rejection' }));
    expect(screen.getByRole('dialog')).toHaveTextContent('Image 201 · score 42');
    await user.click(screen.getByRole('button', { name: 'Cancel' }));

    const sessionTabs = screen.getAllByRole('button', { name: /L · .* \(5\)/ });
    await user.click(sessionTabs[0]);
    expect(document.querySelectorAll('.sequence-image-card')).toHaveLength(5);
    expect(document.querySelector('[data-card-image-id="201"] .quality-badge')).toHaveTextContent('78');
    expect(screen.getByText('Session comparison · one capture run')).toBeInTheDocument();
  });

  it('switches between sequences when tabs are clicked', async () => {
    setupMultiSessionHandlers();

    const user = userEvent.setup();

    render(<SequenceView />, { wrapper: createWrapper('/sequence?db=test&project=1&target=2') });

    await waitFor(() => {
      const tabs = screen.getAllByRole('button', { name: /L · .* \(5\)/ });
      expect(tabs).toHaveLength(2);
    });

    const tabs = screen.getAllByRole('button', { name: /L · .* \(5\)/ });

    // The all-session stack comparison is active by default.
    expect(screen.getByRole('button', { name: 'L · All sessions (10)' })).toHaveAttribute('aria-pressed', 'true');
    expect(tabs[0]).toHaveAttribute('aria-pressed', 'false');

    // Click second tab
    await user.click(tabs[1]);

    // Second tab should now be active
    expect(tabs[1]).toHaveAttribute('aria-pressed', 'true');
    expect(tabs[0]).toHaveAttribute('aria-pressed', 'false');
  });

  it('keeps cross-session selections visible and reviews all of them', async () => {
    setupMultiSessionHandlers();
    const gradedImageIds: string[] = [];
    server.use(
      http.post('/api/db/:dbId/images/grade', async ({ request }) => {
        const body = await request.json() as { updates: Array<{ image_id: number }> };
        body.updates.forEach((u) => gradedImageIds.push(String(u.image_id)));
        return HttpResponse.json({
          success: true,
          data: {
            updated: body.updates.length,
            previous: body.updates.map((u) => ({
              image_id: u.image_id,
              status: 'pending',
              reason: null,
            })),
          },
          error: null,
          status: 'ready',
        });
      }),
    );
    const user = userEvent.setup();

    render(<SequenceView />, { wrapper: createWrapper('/sequence?db=test&project=1&target=2') });

    const tabs = await screen.findAllByRole('button', { name: /L · .* \(5\)/ });
    let cards = document.querySelectorAll('.sequence-image-card');
    await user.click(cards[0]);
    expect(tabs[0].querySelector('.sequence-tab-selection-count')).toHaveTextContent('1');

    await user.click(tabs[1]);
    cards = document.querySelectorAll('.sequence-image-card');
    await user.click(cards[0]);

    expect(document.querySelectorAll('.sequence-tab-selection-count')).toHaveLength(3);
    expect(screen.getByText('2 selected')).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Review rejection' }));
    await user.click(screen.getByRole('button', { name: 'Reject selected (2)' }));
    await waitFor(() => expect(gradedImageIds).toHaveLength(2));
    expect(gradedImageIds).toEqual(expect.arrayContaining([
      String(multiSessionFixture.data.sequences[0].images[0].image_id),
      String(multiSessionFixture.data.sequences[1].images[0].image_id),
    ]));
  });

  it('restores a URL selection across session tabs', async () => {
    setupMultiSessionHandlers();
    const firstImageId = multiSessionFixture.data.sequences[0].images[0].image_id;
    const secondImageId = multiSessionFixture.data.sequences[1].images[0].image_id;

    render(<SequenceView />, {
      wrapper: createWrapper(
        `/sequence?db=test&project=1&target=2&current=${secondImageId}`
        + `&selected=${firstImageId},${secondImageId}`
      ),
    });

    await screen.findAllByRole('button', { name: /L · .* \(5\)/ });
    expect(document.querySelectorAll('.sequence-tab-selection-count')).toHaveLength(3);
    expect(screen.getByText('2 selected')).toBeInTheDocument();
    expect(document.querySelector('.sequence-image-card.selected')).toHaveAttribute(
      'data-card-image-id',
      String(secondImageId),
    );
  });

  it('stores the active image and return view when opening Detail', async () => {
    setupMultiSessionHandlers();
    const user = userEvent.setup();
    let pathname = '';
    let search = '';
    function LocationProbe() {
      const location = useLocation();
      pathname = location.pathname;
      search = location.search;
      return null;
    }

    const Wrapper = createWrapper('/sequence?db=test&project=1&target=2');
    render(
      <Wrapper>
        <SequenceView />
        <LocationProbe />
      </Wrapper>
    );

    const tabs = await screen.findAllByRole('button', { name: /L · .* \(5\)/ });
    await user.click(tabs[1]);

    await waitFor(() => {
      const params = new URLSearchParams(search);
      expect(params.get('current')).toBe('211');
    });

    const cards = document.querySelectorAll('.sequence-image-card');
    expect(cards).toHaveLength(5);
    await user.dblClick(cards[1]);

    await waitFor(() => {
      const params = new URLSearchParams(search);
      expect(pathname).toBe('/detail/212');
      expect(params.get('returnTo')).toBe('sequence');
      expect(params.get('current')).toBe('212');
    });
  });

  it('restores a session from URL state', async () => {
    setupMultiSessionHandlers();

    render(<SequenceView />, {
      wrapper: createWrapper(
        '/sequence?db=test&project=1&target=2&current=212'
      ),
    });

    const tabs = await screen.findAllByRole('button', { name: /L · .* \(5\)/ });
    expect(tabs[1]).toHaveAttribute('aria-pressed', 'true');
    expect(document.querySelectorAll('.sequence-image-card')[1]).toHaveClass(
      'current-selection'
    );
  });
});

describe('SequenceView: batch operations', () => {
  it('calls grade API when rejecting selected images', async () => {
    server.use(
      http.get('/api/db/:dbId/analysis/sequence', () => {
        return HttpResponse.json(cloudsFixture);
      }),
      http.get('/api/db/:dbId/projects/:projectId/targets', () => {
        return HttpResponse.json({
          success: true,
          data: mockTargets,
          error: null,
          status: 'ready',
        });
      }),
      http.get('/api/db/:dbId/images', () => {
        return HttpResponse.json({
          success: true,
          data: mockImages,
          error: null,
          status: 'ready',
        });
      }),
      http.get('/api/db/:dbId/images/:imageId', () => {
        return HttpResponse.json({
          success: true,
          data: mockImages[0],
          error: null,
          status: 'ready',
        });
      }),
    );

    const gradeRequests: Array<{ updates: Array<{ image_id: number; status: string }> }> = [];
    server.use(
      http.post('/api/db/:dbId/images/grade', async ({ request }) => {
        const body = await request.json() as { updates: Array<{ image_id: number; status: string }> };
        gradeRequests.push(body);
        return HttpResponse.json({
          success: true,
          data: {
            updated: body.updates.length,
            previous: body.updates.map((u) => ({
              image_id: u.image_id,
              status: 'pending',
              reason: null,
            })),
          },
          error: null,
          status: 'ready',
        });
      }),
    );

    const user = userEvent.setup();

    render(<SequenceView />, { wrapper: createWrapper('/sequence?db=test&project=1&target=1') });

    await waitFor(() => {
      expect(screen.getByLabelText('Select frames')).toBeInTheDocument();
    });

    // Select clouded images
    await user.selectOptions(screen.getByLabelText('Select frames'), 'clouded');

    await waitFor(() => {
      expect(screen.getByText('2 selected')).toBeInTheDocument();
    });

    // Open review, verify that no grade has been written yet, then confirm.
    await user.click(screen.getByText('Review rejection'));
    expect(screen.getByRole('dialog', { name: /Review 2 selected frames/ })).toBeInTheDocument();
    expect(gradeRequests).toHaveLength(0);
    await user.click(screen.getByText(/Reject selected \(2\)/));

    // One batch request carries both frames.
    await waitFor(() => {
      expect(gradeRequests.length).toBe(1);
    });
    expect(gradeRequests[0].updates).toHaveLength(2);
    gradeRequests[0].updates.forEach(update => {
      expect(update.status).toBe('rejected');
    });
  });

  it('moves a grade mark when the frame is rejected, undone and redone', async () => {
    setupDefaultHandlers();
    const words = ['pending', 'accepted', 'rejected'];
    const grades = new Map<number, number>(mockImages.map(image => [image.id, 1]));
    server.use(
      http.get('/api/db/:dbId/images', () => HttpResponse.json({
        success: true,
        data: mockImages.map(image => ({ ...image, grading_status: grades.get(image.id) })),
        error: null,
        status: 'ready',
      })),
      http.post('/api/db/:dbId/images/grade', async ({ request }) => {
        const body = await request.json() as { updates: Array<{ image_id: number; status: string }> };
        const previous = body.updates.map(update => ({
          image_id: update.image_id,
          status: words[grades.get(update.image_id) ?? 0],
          reason: null,
        }));
        body.updates.forEach(update => grades.set(update.image_id, words.indexOf(update.status)));
        return HttpResponse.json({
          success: true,
          data: { updated: body.updates.length, previous },
          error: null,
          status: 'ready',
        });
      }),
    );
    const user = userEvent.setup();

    render(<SequenceView />, { wrapper: createWrapper('/sequence?db=test&project=1&target=1') });

    const mark = () => document.querySelector('.sequence-grade-mark[data-grade-image-id="4"]');
    await waitFor(() => expect(mark()).toHaveAttribute('data-grade', 'accepted'));

    fireEvent.click(document.querySelector('.sequence-timeline rect[data-image-id="4"]')!);
    await user.click(await screen.findByText('Review rejection'));
    await user.click(screen.getByText(/Reject selected \(1\)/));
    await waitFor(() => expect(mark()).toHaveAttribute('data-grade', 'rejected'));
    expect(mark()).toHaveAttribute('fill', 'var(--color-error)');

    await user.click(document.querySelector<HTMLButtonElement>('.undo-button')!);
    await waitFor(() => expect(mark()).toHaveAttribute('data-grade', 'accepted'));

    await user.click(document.querySelector<HTMLButtonElement>('.redo-button')!);
    await waitFor(() => expect(mark()).toHaveAttribute('data-grade', 'rejected'));
  });

  it('offers one action that scans pixels and refreshes sequence scores', async () => {
    setupDefaultHandlers();
    let scanRequests = 0;
    server.use(
      http.get('/api/db/:dbId/analysis/quality-scan', ({ request }) => {
        const scoped = new URL(request.url).searchParams.has('target_id');
        return HttpResponse.json({
          success: true,
          data: {
            started: false,
            progress: {
              running: false,
              target_id: null,
              filter_name: null,
              total: 0,
              processed: 0,
              skipped_cached: 0,
              errors: 0,
              current_file: null,
              last_error: null,
              stage: 'idle',
            },
            cached_count: 0,
            ...(scoped ? {
              scope: {
                target_id: 1,
                filter_name: null,
                total_frames: 2,
                pending_frames: 1,
                new_frames: 0,
                outdated_frames: 1,
                needs_analysis: true,
              },
            } : {}),
          },
          error: null,
          status: 'ready',
        });
      }),
      http.post('/api/db/:dbId/analysis/quality-scan', () => {
        scanRequests += 1;
        return HttpResponse.json({
          success: true,
          data: {
            started: false,
            progress: {
              running: false,
              target_id: null,
              filter_name: null,
              total: 0,
              processed: 0,
              skipped_cached: 0,
              errors: 0,
              current_file: null,
              last_error: null,
              stage: 'idle',
            },
            cached_count: 0,
          },
          error: null,
          status: 'ready',
        });
      }),
    );
    const user = userEvent.setup();

    render(<SequenceView />, { wrapper: createWrapper('/sequence?db=test&project=1&target=1') });

    const analyzeQuality = await screen.findByRole('button', { name: 'Analyze Quality' });
    expect(analyzeQuality).toHaveAttribute(
      'title',
      'Update 1 frame for the current quality model.',
    );
    expect(screen.queryByRole('button', { name: 'Re-analyze' })).not.toBeInTheDocument();

    await user.click(analyzeQuality);
    await waitFor(() => expect(scanRequests).toBe(1));
  });
});

describe('SequenceView: solved pointing and the docked chart', () => {
  // Every frame of the normal fixture with a solved centre; the third is
  // off target, so its point is drawn large.
  const pointingFixture = {
    ...normalFixture,
    data: {
      sequences: normalFixture.data.sequences.map(sequence => ({
        ...sequence,
        images: sequence.images.map((image, index) => ({
          ...image,
          flags: index === 2 ? ['off_target'] : [],
          pointing: {
            pixel_solved: true,
            solve_failed: false,
            image_quality_evidence: true,
            expected_target: true,
            flags: index === 2 ? ['off_target'] : [],
            east_offset_arcsec: index === 2 ? 240 : index * 3 - 12,
            north_offset_arcsec: index === 2 ? -180 : 8 - index * 2,
          },
        })),
      })),
    },
  };

  function renderPointing(route = '/sequence?db=test&project=1&target=1') {
    setupDefaultHandlers();
    server.use(http.get('/api/db/:dbId/analysis/sequence', () => HttpResponse.json(pointingFixture)));
    const location = { search: '' };
    function LocationProbe() {
      location.search = useLocation().search;
      return null;
    }
    const Wrapper = createWrapper(route);
    render(
      <Wrapper>
        <SequenceView />
        <LocationProbe />
      </Wrapper>
    );
    return () => new URLSearchParams(location.search);
  }

  afterEach(() => {
    window.localStorage.removeItem('psf-guard.sequence-pointing-collapsed');
    vi.unstubAllGlobals();
  });

  it('goes to a frame from its pointing dot, by click or by key', async () => {
    const user = userEvent.setup();
    const params = renderPointing();

    const chart = await screen.findByRole('group', { name: 'Solved pointing offsets' });
    const dots = within(chart).getAllByRole('button');
    expect(dots).toHaveLength(10);
    // Each dot names its frame's time and offset.
    const third = within(chart).getByRole('button', { name: /: 240 arcsec east, 180 arcsec south$/ });
    expect(third).toHaveAttribute('data-pointing-image-id', '3');
    // The chart is one tab stop, on the cursor's frame.
    await waitFor(() => expect(params().get('current')).toBe('1'));
    expect(dots.filter(dot => dot.getAttribute('tabindex') === '0')).toHaveLength(1);
    expect(chart.querySelector('[data-pointing-image-id="1"]')).toHaveAttribute('aria-current', 'true');

    await user.click(third);
    await waitFor(() => expect(params().get('current')).toBe('3'));
    expect(document.querySelector('[data-card-image-id="3"]')!.closest('.sequence-image-card'))
      .toHaveClass('current-selection');
    expect(third).toHaveAttribute('aria-current', 'true');
    expect(third).toHaveAttribute('tabindex', '0');
    // Going to a frame leaves the selection as it was.
    expect(document.querySelectorAll('.sequence-image-card.selected')).toHaveLength(0);

    // Enter on a focused dot goes to its frame; Space does too, without
    // selecting the frame under the cursor.
    const fifth = chart.querySelector<SVGGElement>('[data-pointing-image-id="5"]')!;
    fifth.focus();
    await user.keyboard('{Enter}');
    await waitFor(() => expect(params().get('current')).toBe('5'));
    const seventh = chart.querySelector<SVGGElement>('[data-pointing-image-id="7"]')!;
    seventh.focus();
    await user.keyboard(' ');
    await waitFor(() => expect(params().get('current')).toBe('7'));
    expect(document.querySelectorAll('.sequence-image-card.selected')).toHaveLength(0);
  });

  it('moves focus to the tab stop when the cursor reaches a frame with no solve', async () => {
    const user = userEvent.setup();
    const params = renderPointing();
    // The second frame has no solved centre, so no dot.
    server.use(http.get('/api/db/:dbId/analysis/sequence', () => HttpResponse.json({
      ...pointingFixture,
      data: {
        sequences: pointingFixture.data.sequences.map(sequence => ({
          ...sequence,
          images: sequence.images.map(image => (image.image_id === 2 ? { ...image, pointing: undefined } : image)),
        })),
      },
    })));
    const chart = await screen.findByRole('group', { name: 'Solved pointing offsets' });
    await waitFor(() => expect(within(chart).getAllByRole('button')).toHaveLength(9));
    await waitFor(() => expect(params().get('current')).toBe('1'));
    const first = chart.querySelector<SVGGElement>('[data-pointing-image-id="1"]')!;
    const third = chart.querySelector<SVGGElement>('[data-pointing-image-id="3"]')!;

    await user.click(third);
    await waitFor(() => expect(params().get('current')).toBe('3'));
    expect(third).toHaveFocus();
    fireEvent.keyDown(document.activeElement!, { key: 'ArrowLeft', code: 'ArrowLeft' });
    await waitFor(() => expect(params().get('current')).toBe('2'));
    // Not left on the third frame's dot, where Enter would go back to it.
    await waitFor(() => expect(first).toHaveFocus());
    expect(first).toHaveAttribute('tabindex', '0');
  });

  it('folds the pointing chart and remembers the choice', async () => {
    const user = userEvent.setup();
    renderPointing();

    const toggle = await screen.findByRole('button', { name: 'Solved pointing' });
    expect(toggle).toHaveAttribute('aria-expanded', 'true');
    expect(screen.getByRole('group', { name: 'Solved pointing offsets' })).toBeInTheDocument();

    await user.click(toggle);
    expect(toggle).toHaveAttribute('aria-expanded', 'false');
    expect(screen.queryByRole('group', { name: 'Solved pointing offsets' })).not.toBeInTheDocument();
    expect(screen.getByText('10 solved frames · 1 with pointing issues')).toBeInTheDocument();
    expect(window.localStorage.getItem('psf-guard.sequence-pointing-collapsed')).toBe('true');

    // A fresh view opens folded.
    cleanup();
    renderPointing();
    const again = await screen.findByRole('button', { name: 'Solved pointing' });
    expect(again).toHaveAttribute('aria-expanded', 'false');
    await user.click(again);
    expect(again).toHaveAttribute('aria-expanded', 'true');
    expect(window.localStorage.getItem('psf-guard.sequence-pointing-collapsed')).toBe('false');
  });

  it('starts open when storage refuses to be read', async () => {
    const getItem = vi.spyOn(Storage.prototype, 'getItem').mockImplementation(() => {
      throw new Error('denied');
    });
    try {
      renderPointing();
      const toggle = await screen.findByRole('button', { name: 'Solved pointing' });
      expect(toggle).toHaveAttribute('aria-expanded', 'true');
    } finally {
      getItem.mockRestore();
    }
  });

  it('docks the summary and the chart under the toolbar while the strip scrolls', async () => {
    const observers: Array<{ callback: IntersectionObserverCallback; options?: IntersectionObserverInit; target?: Element }> = [];
    vi.stubGlobal('IntersectionObserver', class {
      record: (typeof observers)[number];
      constructor(callback: IntersectionObserverCallback, options?: IntersectionObserverInit) {
        this.record = { callback, options };
        observers.push(this.record);
      }
      observe(target: Element) { this.record.target = target; }
      disconnect() {}
      unobserve() {}
      takeRecords() { return []; }
    });
    renderPointing();

    await screen.findByText('3 at 90–100');
    const dock = document.querySelector<HTMLElement>('.toolbar-dock')!;
    // The summary, its pills and the chart are in the dock; the pointing
    // chart and the strip pass under it.
    expect(dock.querySelector('.sequence-summary-bar')).not.toBeNull();
    expect(dock.querySelector('.sequence-timeline')).not.toBeNull();
    expect(dock.querySelector('.pointing-scatter')).toBeNull();
    expect(dock.querySelector('.sequence-strip')).toBeNull();
    expect(dock.previousElementSibling).toHaveClass('toolbar-dock-sentinel');
    expect(dock).not.toHaveAttribute('data-docked');

    const observer = observers.at(-1)!;
    expect(observer.target).toBe(dock.previousElementSibling);
    const report = (top: number, isIntersecting: boolean) => act(() => {
      observer.callback([{
        isIntersecting,
        boundingClientRect: { top } as DOMRectReadOnly,
        rootBounds: { top: 0 } as DOMRectReadOnly,
      } as IntersectionObserverEntry], {} as IntersectionObserver);
    });
    report(-40, false);
    expect(dock).toHaveAttribute('data-docked', 'true');
    report(20, true);
    expect(dock).not.toHaveAttribute('data-docked');
  });
});
