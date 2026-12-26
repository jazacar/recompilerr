import { fireEvent, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import type { Game } from '../../src/data/model/Game';
import type { UpstreamProjectMetadata } from '../../src/data/model/UpstreamProjectMetadata';
import type { User } from '../../src/data/model/User';
import { RecompilerrTestTags } from '../../src/util/RecompilerrTestTags';
import { FakeAuthRepository } from '../fakes/FakeAuthRepository';
import { FakeGameRepository } from '../fakes/FakeGameRepository';
import { FakeSettingsRepository } from '../fakes/FakeSettingsRepository';
import { FakeUserRepository } from '../fakes/FakeUserRepository';
import { renderWithProviders } from '../fakes/renderWithProviders';

const ADMIN_USER: User = {
  id: 'u-admin',
  username: 'admin',
  display_name: 'Admin User',
  initials: 'AU',
  role: 'ADMIN',
  active: true,
};

const STANDARD_USER: User = {
  id: 'u-player',
  username: 'player',
  display_name: 'Player User',
  initials: 'PU',
  role: 'USER',
  active: true,
};

const SHARED_UPSTREAM: UpstreamProjectMetadata = {
  full_name: 'alice/zelda-recomp',
  html_url: 'https://github.com/alice/zelda-recomp',
  description: 'Static recompilation with unlocked 60 FPS and Vulkan renderer.',
  homepage: 'https://zelda-recomp.example.org',
  homepage_embeddable: true,
  language: 'C++',
  topics: ['static-recompilation', 'vulkan', 'sdl3'],
  license_spdx: 'MIT',
  stars: 3420,
  forks: 245,
  default_branch: 'main',
  latest_release_tag: 'v1.5.0',
  opengraph_image_url: 'https://opengraph.githubassets.com/1/alice/zelda-recomp',
  author: {
    login: 'alice',
    name: 'Alice Dev',
    account_type: 'User',
    avatar_url: 'https://github.com/alice.png',
    html_url: 'https://github.com/alice',
    bio: 'Graphics & recompilation engineer',
    blog: 'https://alice.example.org',
    location: null,
    company: null,
    twitter_username: 'alice_dev',
    social_links: [
      { provider: 'website', label: 'Website', url: 'https://alice.example.org' },
      { provider: 'twitter', label: 'X / Twitter', url: 'https://x.com/alice_dev' },
    ],
  },
  contributors: [
    {
      login: 'alice',
      avatar_url: 'https://github.com/alice.png',
      profile_url: 'https://github.com/alice',
      contributions: 410,
    },
    {
      login: 'bob',
      avatar_url: 'https://github.com/bob.png',
      profile_url: 'https://github.com/bob',
      contributions: 89,
    },
  ],
  funding_links: [
    {
      platform: 'github',
      label: 'GitHub Sponsors (@alice)',
      url: 'https://github.com/sponsors/alice',
    },
  ],
  community_links: [
    { provider: 'discord', label: 'Discord', url: 'https://discord.gg/recomp' },
  ],
  readme_html: '<h1>Zelda Recomp</h1><p>Native static recompilation for PC &amp; Steam Deck.</p>',
  fetched_at: '2026-12-25T10:00:00Z',
};

const LINUX_FORK_UPSTREAM: UpstreamProjectMetadata = {
  full_name: 'linux-crew/zelda-linux-fork',
  html_url: 'https://github.com/linux-crew/zelda-linux-fork',
  description: 'Linux-first Wayland & RADV Vulkan fork.',
  homepage: null,
  homepage_embeddable: false,
  language: 'Rust',
  topics: ['linux', 'radv', 'vulkan'],
  license_spdx: 'Apache-2.0',
  stars: 612,
  forks: 44,
  default_branch: 'main',
  latest_release_tag: 'v1.6.0-linux',
  opengraph_image_url: null,
  author: {
    login: 'linux-crew',
    name: 'Linux Port Crew',
    account_type: 'Organization',
    avatar_url: 'https://github.com/linux-crew.png',
    html_url: 'https://github.com/linux-crew',
    bio: 'Open-source Linux porters.',
    blog: null,
    location: null,
    company: null,
    twitter_username: null,
    social_links: [],
  },
  contributors: [],
  funding_links: [],
  community_links: [],
  readme_html: '<h1>Linux Fork</h1><p>Built specifically for Linux x86_64.</p>',
  fetched_at: '2026-12-25T10:00:00Z',
};

function makeUnifiedGame(): Game {
  return {
    id: 'game-unified',
    console_id: 'switch',
    title: 'Legend of Recomp',
    initials: 'LR',
    title_id: '0100111122223333',
    status: 'ready',
    progress: 100,
    phase_index: 5,
    updated_at: '2026-12-25T12:00:00Z',
    has_build: true,
    os_ready: { windows: true, linux: true, steamdeck: true, macos: false },
    repo: {
      name: 'alice/zelda-recomp',
      url: 'https://github.com/alice/zelda-recomp',
      commit_hash: 'abc1234',
      version: 'v1.5.0',
    },
    platform_repos: (['windows', 'linux', 'steamdeck'] as const).map((os) => ({
      target_os: os,
      status: 'found',
      repo: {
        name: 'alice/zelda-recomp',
        url: 'https://github.com/alice/zelda-recomp',
        commit_hash: 'abc1234',
        version: 'v1.5.0',
      },
      strategy: {
        deps: 'CMake, Ninja',
        command: 'opencode-agent',
        packaging: 'portable.zip',
      },
      selection_reason: 'Unified multi-platform repository',
      compatibility_note: null,
      improvements: ['60 FPS unlocked'],
      upstream: SHARED_UPSTREAM,
    })),
    builds: [
      {
        id: 'art-win',
        version: 'v1.5.0',
        commit_hash: 'abc1234',
        target_os: 'windows',
        size_bytes: 120_000_000,
        is_current: true,
        created_at: '2026-12-25T11:00:00Z',
        repo_name: 'alice/zelda-recomp',
        repo_url: 'https://github.com/alice/zelda-recomp',
      },
    ],
    logs: [],
  };
}

function makeDivergentGame(): Game {
  return {
    ...makeUnifiedGame(),
    id: 'game-divergent',
    os_ready: { windows: true, linux: true, steamdeck: false, macos: false },
    platform_repos: [
      {
        target_os: 'windows',
        status: 'found',
        repo: {
          name: 'alice/zelda-recomp',
          url: 'https://github.com/alice/zelda-recomp',
          commit_hash: 'abc1234',
          version: 'v1.5.0',
        },
        strategy: { deps: 'mingw', command: 'opencode-agent', packaging: 'win.zip' },
        selection_reason: 'Best Windows port',
        compatibility_note: null,
        improvements: ['DirectX/Vulkan'],
        upstream: SHARED_UPSTREAM,
      },
      {
        target_os: 'linux',
        status: 'found',
        repo: {
          name: 'linux-crew/zelda-linux-fork',
          url: 'https://github.com/linux-crew/zelda-linux-fork',
          commit_hash: 'def5678',
          version: 'v1.6.0-linux',
        },
        strategy: { deps: 'cargo', command: 'opencode-agent', packaging: 'linux.zip' },
        selection_reason: 'Active native Wayland Linux fork',
        compatibility_note: null,
        improvements: ['Native Wayland'],
        upstream: LINUX_FORK_UPSTREAM,
      },
      {
        target_os: 'steamdeck',
        status: 'no_project_found',
        repo: null,
        strategy: null,
        selection_reason: 'No Steam Deck release yet',
        compatibility_note: null,
        improvements: [],
        upstream: null,
      },
    ],
    builds: [
      {
        id: 'art-win',
        version: 'v1.5.0',
        commit_hash: 'abc1234',
        target_os: 'windows',
        size_bytes: 120_000_000,
        is_current: true,
        created_at: '2026-12-25T11:00:00Z',
        repo_name: 'alice/zelda-recomp',
        repo_url: 'https://github.com/alice/zelda-recomp',
      },
      {
        id: 'art-linux',
        version: 'v1.6.0-linux',
        commit_hash: 'def5678',
        target_os: 'linux',
        size_bytes: 115_000_000,
        is_current: true,
        created_at: '2026-12-25T11:30:00Z',
        repo_name: 'linux-crew/zelda-linux-fork',
        repo_url: 'https://github.com/linux-crew/zelda-linux-fork',
      },
    ],
  };
}

describe('UpstreamProjectShowcase & per-platform attribution', () => {
  it('renders unified showcase for consensus repos with author, funding, social links, README, and opt-in homepage preview', async () => {
    const gameRepo = new FakeGameRepository({ games: [makeUnifiedGame()] });
    renderWithProviders({
      initialEntries: ['/games/game-unified'],
      container: {
        authRepository: new FakeAuthRepository({ initialUser: ADMIN_USER }),
        gameRepository: gameRepo,
        settingsRepository: new FakeSettingsRepository(),
        userRepository: new FakeUserRepository(),
      },
    });

    const showcase = await screen.findByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_UPSTREAM_SHOWCASE);
    expect(showcase).toBeInTheDocument();
    expect(screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_HERO_CREDIT)).toHaveTextContent(
      'alice/zelda-recomp',
    );
    expect(screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_UPSTREAM_AUTHOR)).toHaveTextContent(
      'Alice Dev',
    );
    expect(screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_UPSTREAM_SOCIAL_BAR)).toHaveTextContent(
      'GitHub Sponsors (@alice)',
    );
    expect(screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_UPSTREAM_README)).toHaveTextContent(
      'Native static recompilation for PC & Steam Deck.',
    );

    // No multi-repo tabs when all platforms share one repo
    expect(
      screen.queryByTestId(`${RecompilerrTestTags.MAIN_GAME_DETAIL_UPSTREAM_TAB_PREFIX}windows`),
    ).not.toBeInTheDocument();

    // Opt-in sandboxed homepage iframe toggle
    fireEvent.click(screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_UPSTREAM_HOMEPAGE_TOGGLE));
    expect(
      screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_UPSTREAM_HOMEPAGE_FRAME),
    ).toBeInTheDocument();

    // Admin refresh metadata action
    fireEvent.click(screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_UPSTREAM_REFRESH_BTN));
    expect(gameRepo.refreshProjectCalls).toEqual(['game-unified']);
  });

  it('switches projects across divergent platforms and shows artifact provenance in BuildHistoryCard', async () => {
    const gameRepo = new FakeGameRepository({ games: [makeDivergentGame()] });
    renderWithProviders({
      initialEntries: ['/games/game-divergent'],
      container: {
        authRepository: new FakeAuthRepository({ initialUser: ADMIN_USER }),
        gameRepository: gameRepo,
        settingsRepository: new FakeSettingsRepository(),
        userRepository: new FakeUserRepository(),
      },
    });

    await screen.findByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_UPSTREAM_SHOWCASE);

    // Switch to Windows via platform tab -> displays Windows upstream project
    fireEvent.click(
      screen.getByTestId(`${RecompilerrTestTags.MAIN_GAME_DETAIL_UPSTREAM_TAB_PREFIX}windows`),
    );
    expect(screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_UPSTREAM_AUTHOR)).toHaveTextContent(
      'alice/zelda-recomp',
    );

    // Switch to Linux via platform tab -> displays divergent Linux fork
    fireEvent.click(
      screen.getByTestId(`${RecompilerrTestTags.MAIN_GAME_DETAIL_UPSTREAM_TAB_PREFIX}linux`),
    );
    expect(screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_UPSTREAM_AUTHOR)).toHaveTextContent(
      'linux-crew/zelda-linux-fork',
    );
    expect(screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_UPSTREAM_README)).toHaveTextContent(
      'Built specifically for Linux x86_64.',
    );

    // Switch to unmatched Steam Deck tab -> shows clean per-platform unmatched state
    fireEvent.click(
      screen.getByTestId(`${RecompilerrTestTags.MAIN_GAME_DETAIL_UPSTREAM_TAB_PREFIX}steamdeck`),
    );
    expect(
      screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_UPSTREAM_SHOWCASE),
    ).toHaveTextContent('No Steam Deck release yet');

    // Build history lists both source repositories
    const history = screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_BUILD_HISTORY);
    expect(history).toHaveTextContent('alice/zelda-recomp');
    expect(history).toHaveTextContent('linux-crew/zelda-linux-fork');
  });

  it('shows full UpstreamProjectShowcase to non-admin USER while hiding strategy UI and admin refresh button', async () => {
    // Even if strategy were present on the payload, non-admin UI must not render it
    // (server-side payload redaction is verified in backend Game::redact_for_user tests).
    const gameWithStrategy = makeUnifiedGame();
    const gameRepo = new FakeGameRepository({ games: [gameWithStrategy] });

    renderWithProviders({
      initialEntries: ['/games/game-unified'],
      container: {
        authRepository: new FakeAuthRepository({ initialUser: STANDARD_USER }),
        gameRepository: gameRepo,
        settingsRepository: new FakeSettingsRepository(),
        userRepository: new FakeUserRepository(),
      },
    });

    await screen.findByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_UPSTREAM_SHOWCASE);
    expect(screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_UPSTREAM_AUTHOR)).toHaveTextContent(
      'Alice Dev',
    );
    expect(
      screen.queryByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_UPSTREAM_REFRESH_BTN),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_STRATEGY_ACCORDION),
    ).not.toBeInTheDocument();
  });
});
