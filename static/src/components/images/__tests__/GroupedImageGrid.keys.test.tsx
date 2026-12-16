import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { createMemoryRouter, MemoryRouter, RouterProvider, useLocation } from 'react-router-dom';
import { useState } from 'react';
import { flushSync } from 'react-dom';
import { http, HttpResponse } from 'msw';
import { server } from '../../../test/msw-server';
import GroupedImageGrid from '../GroupedImageGrid';

const image = (id: number) => ({
  id,
  project_id: 1,
  project_name: 'Bubble',
  project_display_name: 'Bubble',
  target_id: 42,
  target_name: 'Bubble Nebula',
  acquired_date: Date.parse('2026-10-01T20:00:00Z') / 1000 + id * 3600,
  filter_name: 'HA',
  grading_status: 0,
  reject_reason: null,
  metadata: { FileName: `${id}.fits` },
  filesystem_path: `/images/${id}.fits`,
});

function Where() {
  return <output data-testid="where">{useLocation().pathname}</output>;
}

function mount(route: string) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  render(
    <QueryClientProvider client={queryClient}>
      <MemoryRouter initialEntries={[route]}>
        <GroupedImageGrid />
        <Where />
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

const card = (id: number) => document.querySelector(`[data-image-id="${id}"]`)!;

describe('GroupedImageGrid Enter and Space', () => {
  const originalScrollIntoView = Element.prototype.scrollIntoView;
  beforeEach(() => {
    Element.prototype.scrollIntoView = () => {};
    server.use(
      http.get('/api/db/:dbId/images', () =>
        HttpResponse.json({ success: true, error: null, status: 'ready', data: [image(1), image(2)] })),
    );
    // The grid's keys listen only on the live grid route.
    window.location.hash = '#/grid';
  });
  afterEach(() => {
    Element.prototype.scrollIntoView = originalScrollIntoView;
    window.location.hash = '';
  });

  it('leaves Enter and Space to a focused button, and still acts on the current card', async () => {
    mount('/grid?db=c925&project=1');
    await waitFor(() => expect(card(2)).toBeTruthy());
    fireEvent.click(card(2).querySelector('.image-card')!);
    await waitFor(() => expect(card(2)).toHaveClass('current-selection'));
    expect(card(2)).toHaveClass('multi-selected');

    // Enter and Space on View press View, not the grid.
    const view = screen.getByRole('button', { name: /^View/ });
    view.focus();
    fireEvent.keyDown(view, { key: ' ', code: 'Space' });
    expect(card(2)).toHaveClass('multi-selected');
    fireEvent.keyDown(view, { key: 'Enter', code: 'Enter' });
    expect(screen.getByTestId('where')).toHaveTextContent('/grid');

    view.blur();
    fireEvent.keyDown(document, { key: ' ', code: 'Space' });
    await waitFor(() => expect(card(2)).not.toHaveClass('multi-selected'));
    fireEvent.keyDown(document, { key: 'Enter', code: 'Enter' });
    await waitFor(() => expect(screen.getByTestId('where')).toHaveTextContent('/detail/2'));
  });

  it('acts on the card the last arrow key moved to when the page redraws before it shows the move', async () => {
    // React Router has a cursor move at once and React draws it in a
    // transition. A redraw before then still has the URL from before the
    // move; a key pressed after that redraw must act on the new card.
    let redraw = () => {};
    function Page() {
      const [, setTick] = useState(0);
      redraw = () => flushSync(() => setTick(tick => tick + 1));
      return <GroupedImageGrid />;
    }
    const router = createMemoryRouter(
      [{ path: '/grid', element: <Page /> }, { path: '/detail/:id', element: <Where /> }],
      { initialEntries: ['/grid?db=rig-a&project=1'] },
    );
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
    render(
      <QueryClientProvider client={queryClient}>
        <RouterProvider router={router} />
      </QueryClientProvider>,
    );
    await waitFor(() => expect(card(1)).toHaveClass('current-selection'));
    await waitFor(() => expect(router.state.location.search).toContain('current=1'));

    // Events as the browser sends them, with no wait between: nothing
    // lets React draw the move before the next key.
    const press = (key: string, code: string) =>
      document.dispatchEvent(new KeyboardEvent('keydown', { key, code, bubbles: true }));
    press('ArrowRight', 'ArrowRight');
    expect(router.state.location.search).toContain('current=2');
    redraw();
    press(' ', 'Space');
    await waitFor(() => expect(router.state.location.search).toContain('selected=2'));

    press('ArrowLeft', 'ArrowLeft');
    redraw();
    press('Enter', 'Enter');
    await waitFor(() => expect(router.state.location.pathname).toBe('/detail/1'));
  });
});
