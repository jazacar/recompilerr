import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import type { Game } from '../../src/data/model/Game';
import { I18nProvider } from '../../src/i18n/I18nContext';
import { GameDownloadBox } from '../../src/ui/main/gameDetail/components/GameDownloadBox';
import { RecompilerrTestTags } from '../../src/util/RecompilerrTestTags';

function makeGame(overrides: Partial<Game> = {}): Game {
  return {
    id: 'mario-odyssey',
    console_id: 'switch',
    title: 'Super Mario Odyssey',
    title_id: '0100000000010000',
    status: 'ready',
    progress: 100,
    phase_index: 5,
    updated_at: '2026-12-23T12:00:00Z',
    has_build: true,
    os_ready: { windows: true, linux: true, steamdeck: true, macos: false },
    builds: [],
    logs: [],
    ...overrides,
  };
}

function renderBox(props: {
  game?: Game;
  isAdmin?: boolean;
  enabledOs?: { windows: boolean; linux: boolean; steamdeck: boolean; macos: boolean };
  onDownload?: (os: string, gpu?: string) => void;
  onCompileTarget?: (os: string, gpu?: string) => void;
  onRecompile?: (gpu?: string) => void;
  onCompileMissing?: (gpu?: string) => void;
}) {
  const onDownload = props.onDownload ?? vi.fn();
  const onExportCloud = vi.fn();
  const onRecompile = props.onRecompile ?? vi.fn();
  const onCompileTarget = props.onCompileTarget ?? vi.fn();
  const onCompileMissing = props.onCompileMissing ?? vi.fn();
  return {
    onDownload,
    onExportCloud,
    onRecompile,
    onCompileTarget,
    onCompileMissing,
    ...render(
      <I18nProvider>
        <GameDownloadBox
          game={props.game ?? makeGame()}
          isAdmin={props.isAdmin ?? true}
          canExportCloud={false}
          isExportingCloud={false}
          enabledOs={props.enabledOs ?? { windows: true, linux: true, steamdeck: true, macos: false }}
          onDownload={onDownload}
          onExportCloud={onExportCloud}
          onRecompile={onRecompile}
          onCompileTarget={onCompileTarget}
          onCompileMissing={onCompileMissing}
        />
      </I18nProvider>,
    ),
  };
}

describe('GpuVendorSelector in GameDownloadBox', () => {
  it('renders all four GPU vendor options directly inside the selector group', () => {
    renderBox({});
    const group = screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_GPU_SELECTOR);
    expect(group).toBeInTheDocument();
    expect(screen.getByTestId(`${RecompilerrTestTags.MAIN_GAME_DETAIL_GPU_PREFIX}nvidia`)).toBeInTheDocument();
    expect(screen.getByTestId(`${RecompilerrTestTags.MAIN_GAME_DETAIL_GPU_PREFIX}amd_dedicated`)).toBeInTheDocument();
    expect(screen.getByTestId(`${RecompilerrTestTags.MAIN_GAME_DETAIL_GPU_PREFIX}amd_integrated`)).toBeInTheDocument();
    expect(screen.getByTestId(`${RecompilerrTestTags.MAIN_GAME_DETAIL_GPU_PREFIX}intel`)).toBeInTheDocument();
  });

  it('locks GPU selection to AMD Integrated when Steam Deck is selected', async () => {
    const user = userEvent.setup();
    renderBox({});

    await user.click(screen.getByTestId(`${RecompilerrTestTags.MAIN_GAME_DETAIL_OS_PREFIX}steamdeck`));

    expect(screen.getByTestId(`${RecompilerrTestTags.MAIN_GAME_DETAIL_GPU_PREFIX}amd_integrated`)).toHaveAttribute('aria-pressed', 'true');
    expect(screen.getByTestId(`${RecompilerrTestTags.MAIN_GAME_DETAIL_GPU_PREFIX}nvidia`)).toBeDisabled();
    expect(screen.getByTestId(`${RecompilerrTestTags.MAIN_GAME_DETAIL_GPU_PREFIX}amd_dedicated`)).toBeDisabled();
    expect(screen.getByTestId(`${RecompilerrTestTags.MAIN_GAME_DETAIL_GPU_PREFIX}intel`)).toBeDisabled();
  });

  it('passes selected GPU vendor when compiling a missing platform', async () => {
    const user = userEvent.setup();
    const onCompileTarget = vi.fn();
    renderBox({
      game: makeGame({
        has_build: false,
        status: 'uncompiled',
        os_ready: { windows: false, linux: false, steamdeck: false, macos: false },
      }),
      onCompileTarget,
    });

    await user.click(screen.getByTestId(`${RecompilerrTestTags.MAIN_GAME_DETAIL_OS_PREFIX}linux`));
    await user.click(screen.getByTestId(`${RecompilerrTestTags.MAIN_GAME_DETAIL_GPU_PREFIX}amd_dedicated`));
    await user.click(screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_COMPILE_TARGET));

    expect(onCompileTarget).toHaveBeenCalledWith('linux', 'amd_dedicated');
  });

  it('switches between download and compile when only another GPU build exists for the OS', async () => {
    const user = userEvent.setup();
    const onDownload = vi.fn();
    const onCompileTarget = vi.fn();
    renderBox({
      game: makeGame({
        os_ready: { windows: true, linux: false, steamdeck: false, macos: false },
        builds: [
          {
            id: 'b-nv',
            version: 'v1.0.0',
            commit_hash: 'abc123',
            target_os: 'windows',
            gpu_vendor: 'nvidia',
            is_current: true,
            size_bytes: 1024,
            created_at: '2026-12-23T12:00:00Z',
          },
        ],
      }),
      onDownload,
      onCompileTarget,
    });

    await user.click(screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_DOWNLOAD));
    expect(onDownload).toHaveBeenCalledWith('windows', 'nvidia');

    await user.click(screen.getByTestId(`${RecompilerrTestTags.MAIN_GAME_DETAIL_GPU_PREFIX}intel`));
    await user.click(screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_COMPILE_TARGET));
    expect(onCompileTarget).toHaveBeenCalledWith('windows', 'intel');
  });

  it('keeps legacy builds without gpu_vendor downloadable without passing a gpu filter', async () => {
    const user = userEvent.setup();
    const onDownload = vi.fn();
    renderBox({
      game: makeGame({
        os_ready: { windows: true, linux: false, steamdeck: false, macos: false },
        builds: [
          {
            id: 'b-legacy',
            version: 'v1.0.0',
            commit_hash: 'abc123',
            target_os: 'windows',
            is_current: true,
            size_bytes: 1024,
            created_at: '2026-12-23T12:00:00Z',
          },
        ],
      }),
      onDownload,
    });

    await user.click(screen.getByTestId(`${RecompilerrTestTags.MAIN_GAME_DETAIL_GPU_PREFIX}amd_integrated`));
    await user.click(screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BTN_DOWNLOAD));
    expect(onDownload).toHaveBeenCalledWith('windows', undefined);
  });
});
