import { screen, within } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import type { LanguageCode } from '../../src/data/model/LanguageCode';
import type { StorageStatus } from '../../src/data/model/StorageStatus';
import type { User } from '../../src/data/model/User';
import { RecompilerrTestTags } from '../../src/util/RecompilerrTestTags';
import { FakeAuthRepository } from '../fakes/FakeAuthRepository';
import { FakeGameRepository } from '../fakes/FakeGameRepository';
import { FakeSettingsRepository } from '../fakes/FakeSettingsRepository';
import { FakeUserRepository } from '../fakes/FakeUserRepository';
import { renderWithProviders } from '../fakes/renderWithProviders';

const GIB = 1024 ** 3;
const T = RecompilerrTestTags;

const ADMIN_USER: User = {
  id: 'u-admin',
  username: 'admin',
  display_name: 'Admin',
  initials: 'AD',
  role: 'ADMIN',
  active: true,
};

function renderStorage(storage: StorageStatus, lang: LanguageCode = 'en') {
  const settingsRepository = new FakeSettingsRepository();
  settingsRepository.serverStatus = {
    ...settingsRepository.serverStatus,
    storage,
  };
  renderWithProviders({
    container: {
      authRepository: new FakeAuthRepository({ initialUser: ADMIN_USER }),
      gameRepository: new FakeGameRepository(),
      settingsRepository,
      userRepository: new FakeUserRepository([ADMIN_USER]),
    },
    initialEntries: ['/settings/storage'],
    lang,
  });
}

function segmentWidthPercent(bar: HTMLElement, segmentId: string): number {
  const seg = bar.querySelector(`[data-segment="${segmentId}"]`) as HTMLElement | null;
  if (!seg) return 0;
  return Number.parseFloat(seg.style.width);
}

describe('Settings → Storage → Server disk breakdown', () => {
  it('shows real disk usage, an Other segment, and accurate fill on a nearly full disk without worker', async () => {
    renderStorage({
      total_bytes: 123 * GIB,
      roms_bytes: 40 * GIB,
      builds_bytes: 20 * GIB,
      cache_bytes: 5.4 * GIB,
      other_bytes: 48.4 * GIB,
      free_bytes: 9.2 * GIB,
      roms_same_disk: true,
      builds_same_disk: true,
      work_same_disk: true,
      data_dir: '/data',
      roms_dir: '/data/roms',
      builds_dir: '/data/builds',
      work_dir: '/data/work',
    });

    const summary = await screen.findByTestId(T.MAIN_SETTINGS_STORAGE_DISK_SUMMARY);
    expect(summary).toHaveTextContent('113.8 GB / 123.0 GB (93%)');

    const bar = screen.getByTestId(T.MAIN_SETTINGS_STORAGE_DISK_BAR);
    const totalFilledPct =
      segmentWidthPercent(bar, 'roms') +
      segmentWidthPercent(bar, 'builds') +
      segmentWidthPercent(bar, 'cache') +
      segmentWidthPercent(bar, 'other');
    expect(totalFilledPct).toBeCloseTo((113.8 / 123) * 100, 1);
    expect(bar.querySelector('[data-segment="worker"]')).toBeNull();

    const legend = screen.getByTestId(T.MAIN_SETTINGS_STORAGE_DISK_LEGEND);
    expect(legend).toHaveTextContent('Original ROMs 40.0 GB');
    expect(legend).toHaveTextContent('Portable builds 20.0 GB');
    expect(legend).toHaveTextContent('Cache 5.4 GB');
    expect(legend).toHaveTextContent('Other 48.4 GB');
    expect(legend).toHaveTextContent('Free 9.2 GB');
    expect(legend.querySelector('[data-legend="worker"]')).toBeNull();

    expect(screen.queryByTestId(T.MAIN_SETTINGS_STORAGE_WORKER_DISK)).not.toBeInTheDocument();
    expect(screen.getByTestId(T.MAIN_SETTINGS_STORAGE_PATHS)).not.toHaveTextContent(
      'Build worker directory',
    );

    const banner = screen.getByTestId(T.MAIN_SETTINGS_STORAGE_LOW_SPACE_BANNER);
    expect(banner).toHaveAttribute('data-tone', 'warning');
    expect(banner).toHaveTextContent('9.2 GB');
  });

  it('displays Build worker explicitly as its own segment, legend item, and path on the same disk', async () => {
    renderStorage({
      total_bytes: 123 * GIB,
      roms_bytes: 40 * GIB,
      builds_bytes: 20 * GIB,
      cache_bytes: 5.4 * GIB,
      worker_bytes: 18 * GIB,
      other_bytes: 30.4 * GIB,
      free_bytes: 9.2 * GIB,
      roms_same_disk: true,
      builds_same_disk: true,
      work_same_disk: true,
      worker_same_disk: true,
      worker_total_bytes: 123 * GIB,
      worker_free_bytes: 9.2 * GIB,
      worker_min_free_bytes: 5 * GIB,
      data_dir: '/data',
      roms_dir: '/data/roms',
      builds_dir: '/data/builds',
      work_dir: '/data/work',
      worker_dir: '/worker',
    });

    const summary = await screen.findByTestId(T.MAIN_SETTINGS_STORAGE_DISK_SUMMARY);
    expect(summary).toHaveTextContent('113.8 GB / 123.0 GB (93%)');

    const bar = screen.getByTestId(T.MAIN_SETTINGS_STORAGE_DISK_BAR);
    expect(segmentWidthPercent(bar, 'worker')).toBeCloseTo((18 / 123) * 100, 1);
    expect(segmentWidthPercent(bar, 'other')).toBeCloseTo((30.4 / 123) * 100, 1);
    const totalFilledPct =
      segmentWidthPercent(bar, 'roms') +
      segmentWidthPercent(bar, 'builds') +
      segmentWidthPercent(bar, 'cache') +
      segmentWidthPercent(bar, 'worker') +
      segmentWidthPercent(bar, 'other');
    expect(totalFilledPct).toBeCloseTo((113.8 / 123) * 100, 1);

    const legend = screen.getByTestId(T.MAIN_SETTINGS_STORAGE_DISK_LEGEND);
    expect(legend).toHaveTextContent('Cache 5.4 GB');
    expect(legend).toHaveTextContent('Build worker 18.0 GB');
    expect(legend).toHaveTextContent('Other 30.4 GB');
    expect(legend).toHaveTextContent('Free 9.2 GB');

    const paths = screen.getByTestId(T.MAIN_SETTINGS_STORAGE_PATHS);
    expect(paths).toHaveTextContent('Build worker directory');
    expect(paths).toHaveTextContent('/worker');

    // Near worker minimum (9.2 GB < 2 * 5.0 GB) triggers a warning banner citing 5.0 GB
    const banner = screen.getByTestId(T.MAIN_SETTINGS_STORAGE_LOW_SPACE_BANNER);
    expect(banner).toHaveAttribute('data-tone', 'warning');
    expect(banner).toHaveTextContent('5.0 GB');
  });

  it('shows a danger alert when free space falls below RECOMPILERR_WORKER_MIN_FREE_GB', async () => {
    renderStorage({
      total_bytes: 120 * GIB,
      roms_bytes: 40 * GIB,
      builds_bytes: 20 * GIB,
      cache_bytes: 5 * GIB,
      worker_bytes: 20 * GIB,
      other_bytes: 31.5 * GIB,
      free_bytes: 3.5 * GIB,
      worker_same_disk: true,
      worker_total_bytes: 120 * GIB,
      worker_free_bytes: 3.5 * GIB,
      worker_min_free_bytes: 5 * GIB,
      data_dir: '/data',
      roms_dir: '/data/roms',
      builds_dir: '/data/builds',
      work_dir: '/data/work',
      worker_dir: '/worker',
    });

    const alert = await screen.findByRole('alert');
    expect(alert).toHaveAttribute('data-tone', 'danger');
    expect(alert).toHaveTextContent('3.5 GB');
    expect(alert).toHaveTextContent('5.0 GB');
  });

  it('renders a dedicated Build worker disk bar without distorting /data when mounted separately', async () => {
    renderStorage({
      total_bytes: 100 * GIB,
      roms_bytes: 30 * GIB,
      builds_bytes: 10 * GIB,
      cache_bytes: 2 * GIB,
      other_bytes: 8 * GIB,
      free_bytes: 50 * GIB,
      roms_same_disk: true,
      builds_same_disk: true,
      work_same_disk: true,
      worker_bytes: 150 * GIB,
      worker_total_bytes: 200 * GIB,
      worker_free_bytes: 4 * GIB,
      worker_other_bytes: 46 * GIB,
      worker_same_disk: false,
      worker_min_free_bytes: 5 * GIB,
      data_dir: '/data',
      roms_dir: '/data/roms',
      builds_dir: '/data/builds',
      work_dir: '/data/work',
      worker_dir: '/mnt/nvme/worker',
    });

    // Main /data disk stays clean at 50% and does NOT include worker segment
    expect(await screen.findByTestId(T.MAIN_SETTINGS_STORAGE_DISK_SUMMARY)).toHaveTextContent(
      '50.0 GB / 100.0 GB (50%)',
    );
    const mainBar = screen.getByTestId(T.MAIN_SETTINGS_STORAGE_DISK_BAR);
    expect(mainBar.querySelector('[data-segment="worker"]')).toBeNull();
    expect(
      segmentWidthPercent(mainBar, 'roms') +
        segmentWidthPercent(mainBar, 'builds') +
        segmentWidthPercent(mainBar, 'cache') +
        segmentWidthPercent(mainBar, 'other'),
    ).toBeCloseTo(50, 1);

    // Separate worker disk shows its own usage bar (196 GB / 200 GB = 98%)
    const workerDisk = screen.getByTestId(T.MAIN_SETTINGS_STORAGE_WORKER_DISK);
    expect(workerDisk).toHaveTextContent('Build worker disk');
    expect(workerDisk).toHaveTextContent('196.0 GB / 200.0 GB (98%)');
    expect(workerDisk).toHaveTextContent('Build worker 150.0 GB');
    expect(workerDisk).toHaveTextContent('Other 46.0 GB');
    expect(workerDisk).toHaveTextContent('Free 4.0 GB');

    const workerBar = within(workerDisk).getByTestId(T.MAIN_SETTINGS_STORAGE_WORKER_BAR);
    expect(segmentWidthPercent(workerBar, 'worker')).toBeCloseTo(75, 1);
    expect(segmentWidthPercent(workerBar, 'other')).toBeCloseTo(23, 1);

    // Low space alert fires for the worker disk even though /data has 50 GB free
    const alert = screen.getByRole('alert');
    expect(alert).toHaveTextContent('Build worker disk');
    expect(alert).toHaveTextContent('4.0 GB');
    expect(alert).toHaveTextContent('5.0 GB');

    expect(screen.getByTestId(T.MAIN_SETTINGS_STORAGE_PATHS)).toHaveTextContent('/mnt/nvme/worker');
  });

  it('does not distort /data bar when ROMs live on a separate disk', async () => {
    renderStorage({
      total_bytes: 100 * GIB,
      roms_bytes: 300 * GIB,
      builds_bytes: 10 * GIB,
      cache_bytes: 5 * GIB,
      other_bytes: 25 * GIB,
      free_bytes: 60 * GIB,
      roms_same_disk: false,
      builds_same_disk: true,
      work_same_disk: true,
      data_dir: '/data',
      roms_dir: '/mnt/hdd/roms',
      builds_dir: '/data/builds',
      work_dir: '/data/work',
    });

    const mainBar = await screen.findByTestId(T.MAIN_SETTINGS_STORAGE_DISK_BAR);
    expect(mainBar.querySelector('[data-segment="roms"]')).toBeNull();
    expect(
      segmentWidthPercent(mainBar, 'builds') +
        segmentWidthPercent(mainBar, 'cache') +
        segmentWidthPercent(mainBar, 'other'),
    ).toBeCloseTo(40, 1);
    expect(screen.getByTestId(T.MAIN_SETTINGS_STORAGE_DISK_LEGEND)).toHaveTextContent(
      'Original ROMs 300.0 GB (separate disk)',
    );
  });

  it('scales bar segments proportionally on compressed or sparse filesystems so free space stays visible', async () => {
    renderStorage({
      total_bytes: 100 * GIB,
      roms_bytes: 50 * GIB,
      builds_bytes: 40 * GIB,
      cache_bytes: 10 * GIB,
      other_bytes: 0,
      free_bytes: 20 * GIB,
      roms_same_disk: true,
      builds_same_disk: true,
      work_same_disk: true,
      data_dir: '/data',
      roms_dir: '/data/roms',
      builds_dir: '/data/builds',
      work_dir: '/data/work',
    });

    const mainBar = await screen.findByTestId(T.MAIN_SETTINGS_STORAGE_DISK_BAR);
    const totalFilledPct =
      segmentWidthPercent(mainBar, 'roms') +
      segmentWidthPercent(mainBar, 'builds') +
      segmentWidthPercent(mainBar, 'cache');
    expect(totalFilledPct).toBeCloseTo(80, 1);
  });

  it('translates Build worker, Other, worker disk, and warnings in Spanish', async () => {
    renderStorage(
      {
        total_bytes: 100 * GIB,
        roms_bytes: 20 * GIB,
        builds_bytes: 10 * GIB,
        cache_bytes: 2 * GIB,
        other_bytes: 18 * GIB,
        free_bytes: 50 * GIB,
        worker_bytes: 80 * GIB,
        worker_total_bytes: 100 * GIB,
        worker_free_bytes: 3 * GIB,
        worker_other_bytes: 17 * GIB,
        worker_same_disk: false,
        worker_min_free_bytes: 5 * GIB,
        data_dir: '/data',
        roms_dir: '/data/roms',
        builds_dir: '/data/builds',
        work_dir: '/data/work',
        worker_dir: '/worker',
      },
      'es',
    );

    expect(await screen.findByTestId(T.MAIN_SETTINGS_STORAGE_DISK_LEGEND)).toHaveTextContent(
      'Otros 18.0 GB',
    );
    const workerDisk = screen.getByTestId(T.MAIN_SETTINGS_STORAGE_WORKER_DISK);
    expect(workerDisk).toHaveTextContent('Disco del worker de compilación');
    expect(workerDisk).toHaveTextContent('Worker de compilación 80.0 GB');
    expect(screen.getByTestId(T.MAIN_SETTINGS_STORAGE_PATHS)).toHaveTextContent(
      'Directorio del worker',
    );
    expect(screen.getByRole('alert')).toHaveTextContent('disco del worker de compilación');
  });
});
