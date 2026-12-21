import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, expect, it, vi } from 'vitest';
import { providerCatalog, settingsState } from '../test/appFixtures';
import ProviderDetails from './ProviderDetails.svelte';
import { ProviderCatalogIndex } from './metrics';

afterEach(cleanup);

it('keeps periods accessible without a trend and removes the rows when all are hidden', async () => {
  const catalog = new ProviderCatalogIndex({
    ...providerCatalog,
    profileProviderIds: ['codex@1234abcd'],
  });
  const settings = structuredClone(settingsState.settings);
  const metrics = settings.providers[0].metrics;
  for (const metric of metrics) metric.enabled = metric.id === 'codex.today';
  const onToggle = vi.fn();
  const onMove = vi.fn();
  const onMenu = vi.fn();
  const { rerender } = render(ProviderDetails, {
    id: 'codex',
    catalog,
    settings,
    reducedMotion: true,
    open: false,
    onToggle,
    onReorderStart: vi.fn(),
    onReorderEnd: vi.fn(),
    onMenu,
    onMove,
  });
  expect(screen.queryByText('Usage Trend')).not.toBeInTheDocument();
  await fireEvent.click(screen.getByRole('button', { name: 'Show Codex usage details' }));
  expect(onToggle).toHaveBeenCalledOnce();
  await rerender({ open: true });
  expect(screen.getByText('Today')).toBeVisible();
  expect(screen.getByText('No data')).toBeVisible();
  expect(screen.queryByText('Yesterday')).not.toBeInTheDocument();
  await fireEvent.contextMenu(screen.getByText('Today'));
  expect(onMenu).toHaveBeenCalledWith(expect.anything(), 'codex.today');
  await fireEvent.keyDown(screen.getByRole('button', { name: 'Move Today' }), {
    altKey: true,
    key: 'ArrowUp',
  });
  expect(onMove).toHaveBeenCalledWith('codex.today', 'section:alwaysVisible');

  const hidden = structuredClone(settings);
  for (const metric of hidden.providers[0].metrics) metric.enabled = false;
  await rerender({ settings: hidden });
  expect(screen.queryByRole('region')).not.toBeInTheDocument();
});
