import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Game } from '../../src/data/model/Game';
import type { GameLogEntry } from '../../src/data/model/GameLogEntry';
import type { LanguageCode } from '../../src/data/model/LanguageCode';
import type { User } from '../../src/data/model/User';
import { I18nProvider } from '../../src/i18n/I18nContext';
import { TerminalLogsConsole } from '../../src/ui/main/gameDetail/components/TerminalLogsConsole';
import { RecompilerrTestTags } from '../../src/util/RecompilerrTestTags';
import { FakeAuthRepository } from '../fakes/FakeAuthRepository';
import { FakeGameRepository } from '../fakes/FakeGameRepository';
import { FakeSettingsRepository } from '../fakes/FakeSettingsRepository';
import { FakeUserRepository } from '../fakes/FakeUserRepository';
import { renderWithProviders } from '../fakes/renderWithProviders';

const LINE_HEIGHT_PX = 20;
const VIEWPORT_HEIGHT_PX = 220;

const ADMIN_USER: User = {
  id: 'u-admin',
  username: 'admin',
  display_name: 'Carlos Méndez',
  initials: 'CM',
  role: 'ADMIN',
  active: true,
};

function makeLog(index: number, level: GameLogEntry['level'] = 'info'): GameLogEntry {
  const sec = String(index % 60).padStart(2, '0');
  const min = String(Math.floor(index / 60) % 60).padStart(2, '0');
  return {
    level,
    ts: `12:${min}:${sec}`,
    msg: `[line-${index}] Build output entry ${index}`,
  };
}

function makeLogs(count: number, startIndex = 0, level: GameLogEntry['level'] = 'info'): GameLogEntry[] {
  return Array.from({ length: count }, (_, offset) => makeLog(startIndex + offset, level));
}

function makeGame(overrides: Partial<Game> = {}): Game {
  return {
    id: 'zelda-botw',
    console_id: 'switch',
    title: 'The Legend of Zelda: Breath of the Wild',
    initials: 'ZB',
    title_id: '01007EF00011E000',
    status: 'recompiling',
    progress: 55,
    phase_index: 3,
    updated_at: '2026-12-25T10:00:00Z',
    has_build: false,
    os_ready: { windows: false, linux: false, macos: false },
    builds: [],
    logs: makeLogs(500),
    ...overrides,
  };
}

const origScrollHeight = Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'scrollHeight');
const origClientHeight = Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'clientHeight');
const origOffsetHeight = Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'offsetHeight');
const origOffsetTop = Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'offsetTop');
const origScrollIntoView = Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'scrollIntoView');
const origElementScrollTo = Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'scrollTo');
const origWindowScrollTo = Object.getOwnPropertyDescriptor(window, 'scrollTo');
const origMatchMedia = Object.getOwnPropertyDescriptor(window, 'matchMedia');

let layoutMode: 'full' | 'container-only' = 'full';
let customLineHeights = new Map<string, number>();

function getLineHeight(el: HTMLElement): number {
  const msg = el.querySelector('.log-line__msg')?.textContent ?? '';
  return customLineHeights.get(msg) ?? LINE_HEIGHT_PX;
}

function installLogLayoutMock() {
  Object.defineProperty(HTMLElement.prototype, 'clientHeight', {
    configurable: true,
    get(this: HTMLElement) {
      if (this.classList.contains('terminal-console__lines')) {
        return VIEWPORT_HEIGHT_PX;
      }
      return origClientHeight?.get ? origClientHeight.get.call(this) : 0;
    },
  });

  Object.defineProperty(HTMLElement.prototype, 'scrollHeight', {
    configurable: true,
    get(this: HTMLElement) {
      if (this.classList.contains('terminal-console__lines')) {
        let total = 0;
        for (const child of Array.from(this.children)) {
          total += getLineHeight(child as HTMLElement);
        }
        return total;
      }
      return origScrollHeight?.get ? origScrollHeight.get.call(this) : 0;
    },
  });

  Object.defineProperty(HTMLElement.prototype, 'offsetHeight', {
    configurable: true,
    get(this: HTMLElement) {
      if (layoutMode === 'full' && this.classList.contains('log-line')) {
        return getLineHeight(this);
      }
      return origOffsetHeight?.get ? origOffsetHeight.get.call(this) : 0;
    },
  });

  Object.defineProperty(HTMLElement.prototype, 'offsetTop', {
    configurable: true,
    get(this: HTMLElement) {
      if (layoutMode === 'full' && this.classList.contains('log-line') && this.parentElement) {
        let top = 0;
        for (const sibling of Array.from(this.parentElement.children)) {
          if (sibling === this) return top;
          top += getLineHeight(sibling as HTMLElement);
        }
      }
      return origOffsetTop?.get ? origOffsetTop.get.call(this) : 0;
    },
  });
}

function restoreDescriptor(
  target: object,
  key: PropertyKey,
  descriptor: PropertyDescriptor | undefined,
) {
  if (descriptor) {
    Object.defineProperty(target, key, descriptor);
  } else {
    delete (target as Record<PropertyKey, unknown>)[key];
  }
}

function mockReducedMotion(reduce: boolean) {
  Object.defineProperty(window, 'matchMedia', {
    configurable: true,
    writable: true,
    value: (query: string) => ({
      matches: query === '(prefers-reduced-motion: reduce)' ? reduce : false,
      media: query,
      onchange: null,
      addListener: () => undefined,
      removeListener: () => undefined,
      addEventListener: () => undefined,
      removeEventListener: () => undefined,
      dispatchEvent: () => false,
    }),
  });
}

function renderGameDetail(game: Game, options?: { lang?: LanguageCode; extraGames?: Game[] }) {
  const gameRepository = new FakeGameRepository({
    games: [game, ...(options?.extraGames ?? [])],
  });
  const result = renderWithProviders({
    container: {
      authRepository: new FakeAuthRepository({ initialUser: ADMIN_USER }),
      gameRepository,
      settingsRepository: new FakeSettingsRepository(),
      userRepository: new FakeUserRepository([ADMIN_USER]),
    },
    initialEntries: [`/games/${game.id}`],
    lang: options?.lang ?? 'en',
  });
  return { ...result, gameRepository };
}

describe('TerminalLogsConsole auto-scroll', () => {
  let scrollIntoViewSpy: ReturnType<typeof vi.fn>;
  let windowScrollToSpy: ReturnType<typeof vi.fn>;

  beforeEach(() => {
    layoutMode = 'full';
    customLineHeights = new Map();
    installLogLayoutMock();

    scrollIntoViewSpy = vi.fn();
    windowScrollToSpy = vi.fn();

    Object.defineProperty(HTMLElement.prototype, 'scrollIntoView', {
      configurable: true,
      writable: true,
      value: scrollIntoViewSpy,
    });
    Object.defineProperty(window, 'scrollTo', {
      configurable: true,
      writable: true,
      value: windowScrollToSpy,
    });
  });

  afterEach(() => {
    restoreDescriptor(HTMLElement.prototype, 'scrollHeight', origScrollHeight);
    restoreDescriptor(HTMLElement.prototype, 'clientHeight', origClientHeight);
    restoreDescriptor(HTMLElement.prototype, 'offsetHeight', origOffsetHeight);
    restoreDescriptor(HTMLElement.prototype, 'offsetTop', origOffsetTop);
    restoreDescriptor(HTMLElement.prototype, 'scrollIntoView', origScrollIntoView);
    restoreDescriptor(HTMLElement.prototype, 'scrollTo', origElementScrollTo);
    restoreDescriptor(window, 'scrollTo', origWindowScrollTo);
    restoreDescriptor(window, 'matchMedia', origMatchMedia);
    vi.restoreAllMocks();
  });

  it.each([
    { status: 'recompiling' as const, label: 'running' },
    { status: 'ready' as const, label: 'finished' },
    { status: 'failed' as const, label: 'failed' },
  ])(
    'opens at the latest line for a $label build without scrolling the page',
    async ({ status }) => {
      renderGameDetail(makeGame({ status, logs: makeLogs(500) }));

      const body = await screen.findByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_BODY);
      expect(body.scrollTop).toBe(500 * LINE_HEIGHT_PX - VIEWPORT_HEIGHT_PX);
      expect(
        screen.queryByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_LATEST_BTN),
      ).not.toBeInTheDocument();
      expect(scrollIntoViewSpy).not.toHaveBeenCalled();
      expect(windowScrollToSpy).not.toHaveBeenCalled();
    },
  );

  it('follows new lines at the bottom, including when capped at 500 lines', async () => {
    const initialLogs = makeLogs(40);
    const game = makeGame({ status: 'recompiling', logs: initialLogs });
    const { gameRepository } = renderGameDetail(game);

    const body = await screen.findByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_BODY);
    expect(body.scrollTop).toBe(40 * LINE_HEIGHT_PX - VIEWPORT_HEIGHT_PX);

    // Grow below the 500-line cap
    const grownLogs = makeLogs(55);
    act(() => {
      gameRepository.emitEvent({
        type: 'game_updated',
        payload: { ...game, logs: grownLogs },
      });
    });
    expect(body.scrollTop).toBe(55 * LINE_HEIGHT_PX - VIEWPORT_HEIGHT_PX);

    // Reach the 500-line cap
    const cappedLogs = makeLogs(500, 0);
    act(() => {
      gameRepository.emitEvent({
        type: 'game_updated',
        payload: { ...game, logs: cappedLogs },
      });
    });
    expect(body.scrollTop).toBe(500 * LINE_HEIGHT_PX - VIEWPORT_HEIGHT_PX);

    // Stay within the 24px near-bottom threshold, then receive shifted 500-line buffer (length stays 500)
    body.scrollTop = body.scrollHeight - body.clientHeight - 24;
    fireEvent.scroll(body);
    expect(
      screen.queryByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_LATEST_BTN),
    ).not.toBeInTheDocument();

    // New lines replace evicted lines while length remains 500 and the newest line is taller (wrapped)
    const shiftedLogs = makeLogs(500, 10);
    customLineHeights.set(shiftedLogs[499].msg, 60);
    act(() => {
      gameRepository.emitEvent({
        type: 'game_updated',
        payload: { ...game, logs: shiftedLogs },
      });
    });

    expect(body.scrollTop).toBe(body.scrollHeight - body.clientHeight);
    expect(scrollIntoViewSpy).not.toHaveBeenCalled();
  });

  it('stops following when scrolled past 24px, preserves reading position during appends and 500-line top eviction, and resumes on "Go to latest"', async () => {
    const user = userEvent.setup();
    const initialLogs = makeLogs(500, 0);
    const game = makeGame({ status: 'recompiling', logs: initialLogs });
    const { gameRepository } = renderGameDetail(game);

    const body = await screen.findByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_BODY);
    const maxScrollTop = body.scrollHeight - body.clientHeight;
    expect(body.scrollTop).toBe(maxScrollTop);

    // Scroll up past the 24px threshold to read around line 100 (offset 2000px)
    body.scrollTop = 100 * LINE_HEIGHT_PX;
    fireEvent.scroll(body);

    const latestBtn = screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_LATEST_BTN);
    expect(latestBtn).toBeInTheDocument();
    expect(latestBtn).toHaveTextContent('Go to latest');

    // Simulate FIFO eviction of 10 lines from the top + 10 new lines at the bottom (length stays 500, deserialized copies)
    const shifted1 = makeLogs(500, 10);
    act(() => {
      gameRepository.emitEvent({
        type: 'game_updated',
        payload: { ...game, logs: shifted1 },
      });
    });

    // Line 100 moved from index 100 to index 90, so scrollTop shifts up by 10 * 20px = 200px to stay on line 100
    expect(body.scrollTop).toBe(90 * LINE_HEIGHT_PX);
    expect(
      screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_LATEST_BTN),
    ).toBeInTheDocument();

    // A second eviction batch keeps anchoring without requiring another manual scroll event
    const shifted2 = makeLogs(500, 15);
    act(() => {
      gameRepository.emitEvent({
        type: 'game_updated',
        payload: { ...game, logs: shifted2 },
      });
    });
    expect(body.scrollTop).toBe(85 * LINE_HEIGHT_PX);

    // Click "Go to latest" -> returns to bottom, hides button, resumes following
    await user.click(screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_LATEST_BTN));

    expect(body.scrollTop).toBe(body.scrollHeight - body.clientHeight);
    expect(
      screen.queryByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_LATEST_BTN),
    ).not.toBeInTheDocument();

    // New lines after resuming are followed automatically
    const shifted3 = makeLogs(500, 25);
    customLineHeights.set(shifted3[499].msg, 80);
    act(() => {
      gameRepository.emitEvent({
        type: 'game_updated',
        payload: { ...game, logs: shifted3 },
      });
    });
    expect(body.scrollTop).toBe(body.scrollHeight - body.clientHeight);
  });

  it('preserves exact pixel reading position with variable wrapped line heights and protected-step eviction', () => {
    const noop = () => undefined;
    const logs: GameLogEntry[] = [
      ...makeLogs(20, 0, 'ok'), // protected step lines (0..19)
      ...makeLogs(480, 20, 'info'), // raw output lines (20..499)
    ];

    // Give evicted lines taller wrapped heights so scrollHeight changes unevenly
    for (let i = 20; i < 30; i += 1) {
      customLineHeights.set(logs[i].msg, 50);
    }

    const { rerender } = render(
      <I18nProvider initialLang="en">
        <TerminalLogsConsole
          gameId="g-1"
          logs={logs}
          expanded
          errorsOnly={false}
          isOpeningFullLog={false}
          onToggleExpanded={noop}
          onToggleErrorsOnly={noop}
          onCopyLogs={noop}
          onDownloadFullLog={noop}
        />
      </I18nProvider>,
    );

    const body = screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_BODY);
    const line100Before = body.children[100] as HTMLElement;
    // Scroll so line 100 sits 7px below the top of the viewport
    body.scrollTop = line100Before.offsetTop - 7;
    fireEvent.scroll(body);

    // Evict raw lines 20..29 (keeping protected steps 0..19!) and append 10 new lines (500..509)
    const nextLogs: GameLogEntry[] = [
      ...logs.slice(0, 20).map((entry) => ({ ...entry })),
      ...logs.slice(30).map((entry) => ({ ...entry })),
      ...makeLogs(10, 500, 'info'),
    ];

    rerender(
      <I18nProvider initialLang="en">
        <TerminalLogsConsole
          gameId="g-1"
          logs={nextLogs}
          expanded
          errorsOnly={false}
          isOpeningFullLog={false}
          onToggleExpanded={noop}
          onToggleErrorsOnly={noop}
          onCopyLogs={noop}
          onDownloadFullLog={noop}
        />
      </I18nProvider>,
    );

    const line100After = body.children[90] as HTMLElement;
    expect(line100After).toHaveTextContent('[line-100]');
    expect(line100After.offsetTop - body.scrollTop).toBe(7);
  });

  it('keeps reading position in container-only layout environments and handles eviction of the anchored line gracefully', () => {
    layoutMode = 'container-only';
    const noop = () => undefined;
    const initialLogs = makeLogs(500, 0);

    const { rerender } = render(
      <I18nProvider initialLang="en">
        <TerminalLogsConsole
          gameId="g-1"
          logs={initialLogs}
          expanded
          errorsOnly={false}
          isOpeningFullLog={false}
          onToggleExpanded={noop}
          onToggleErrorsOnly={noop}
          onCopyLogs={noop}
          onDownloadFullLog={noop}
        />
      </I18nProvider>,
    );

    const body = screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_BODY);
    // Scroll to line 100
    body.scrollTop = 100 * LINE_HEIGHT_PX;
    fireEvent.scroll(body);

    // Evict 10 lines from top
    rerender(
      <I18nProvider initialLang="en">
        <TerminalLogsConsole
          gameId="g-1"
          logs={makeLogs(500, 10)}
          expanded
          errorsOnly={false}
          isOpeningFullLog={false}
          onToggleExpanded={noop}
          onToggleErrorsOnly={noop}
          onCopyLogs={noop}
          onDownloadFullLog={noop}
        />
      </I18nProvider>,
    );
    expect(body.scrollTop).toBe(90 * LINE_HEIGHT_PX);

    // Scroll very near the top (line 3) and evict 10 lines so line 3 itself is evicted
    body.scrollTop = 3 * LINE_HEIGHT_PX;
    fireEvent.scroll(body);

    rerender(
      <I18nProvider initialLang="en">
        <TerminalLogsConsole
          gameId="g-1"
          logs={makeLogs(500, 20)}
          expanded
          errorsOnly={false}
          isOpeningFullLog={false}
          onToggleExpanded={noop}
          onToggleErrorsOnly={noop}
          onCopyLogs={noop}
          onDownloadFullLog={noop}
        />
      </I18nProvider>,
    );

    expect(body.scrollTop).toBe(0);
    expect(
      screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_LATEST_BTN),
    ).toBeInTheDocument();
  });

  it('jumps back to the end and resumes following when collapsing/expanding and when toggling Errors only', async () => {
    const user = userEvent.setup();
    const mixedLogs: GameLogEntry[] = Array.from({ length: 100 }, (_, i) =>
      makeLog(i, i % 3 === 0 ? 'error' : 'info'),
    );
    const game = makeGame({ status: 'recompiling', logs: mixedLogs });
    const { gameRepository } = renderGameDetail(game);

    const body = await screen.findByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_BODY);
    body.scrollTop = 100;
    fireEvent.scroll(body);
    expect(
      screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_LATEST_BTN),
    ).toBeInTheDocument();

    // Collapse then expand -> jumps to end and resumes following
    await user.click(screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_TOGGLE_BTN));
    expect(
      screen.queryByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_BODY),
    ).not.toBeInTheDocument();

    await user.click(screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_TOGGLE_BTN));
    const reexpandedBody = screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_BODY);
    expect(reexpandedBody.scrollTop).toBe(
      reexpandedBody.scrollHeight - reexpandedBody.clientHeight,
    );
    expect(
      screen.queryByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_LATEST_BTN),
    ).not.toBeInTheDocument();

    // Scroll up again, then toggle "Errors only" ON -> jumps to end of filtered error list
    reexpandedBody.scrollTop = 60;
    fireEvent.scroll(reexpandedBody);
    expect(
      screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_LATEST_BTN),
    ).toBeInTheDocument();

    await user.click(screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_ERRORS_BTN));
    expect(reexpandedBody.scrollTop).toBe(
      reexpandedBody.scrollHeight - reexpandedBody.clientHeight,
    );
    expect(
      screen.queryByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_LATEST_BTN),
    ).not.toBeInTheDocument();

    // New error line arrives -> auto-follows while Errors only is active
    const withNewError = [...mixedLogs, makeLog(100, 'error')];
    act(() => {
      gameRepository.emitEvent({
        type: 'game_updated',
        payload: { ...game, logs: withNewError },
      });
    });
    expect(reexpandedBody.scrollTop).toBe(
      reexpandedBody.scrollHeight - reexpandedBody.clientHeight,
    );

    // Scroll up in Errors only, then toggle Errors only OFF -> jumps to end of full log
    reexpandedBody.scrollTop = 40;
    fireEvent.scroll(reexpandedBody);
    expect(
      screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_LATEST_BTN),
    ).toBeInTheDocument();

    await user.click(screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_ERRORS_BTN));
    expect(reexpandedBody.scrollTop).toBe(
      reexpandedBody.scrollHeight - reexpandedBody.clientHeight,
    );
    expect(
      screen.queryByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_LATEST_BTN),
    ).not.toBeInTheDocument();
  });

  it('keeps reading position on below-cap appends and resumes following when manually scrolled within 24px of bottom', async () => {
    const initialLogs = makeLogs(50, 0);
    const game = makeGame({ status: 'recompiling', logs: initialLogs });
    const { gameRepository } = renderGameDetail(game);

    const body = await screen.findByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_BODY);
    expect(body.scrollTop).toBe(50 * LINE_HEIGHT_PX - VIEWPORT_HEIGHT_PX);

    // Scroll up to read line 10 (scrollTop = 200)
    body.scrollTop = 10 * LINE_HEIGHT_PX;
    fireEvent.scroll(body);
    expect(
      screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_LATEST_BTN),
    ).toBeInTheDocument();

    // New lines appended below 500-line cap -> reading position stays fixed at 200
    const grownLogs = makeLogs(70, 0);
    act(() => {
      gameRepository.emitEvent({
        type: 'game_updated',
        payload: { ...game, logs: grownLogs },
      });
    });
    expect(body.scrollTop).toBe(10 * LINE_HEIGHT_PX);
    expect(
      screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_LATEST_BTN),
    ).toBeInTheDocument();

    // Manually scroll back within 24px of the end -> button hides and auto-follow resumes
    body.scrollTop = body.scrollHeight - body.clientHeight - 20;
    fireEvent.scroll(body);
    expect(
      screen.queryByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_LATEST_BTN),
    ).not.toBeInTheDocument();

    const moreLogs = makeLogs(80, 0);
    act(() => {
      gameRepository.emitEvent({
        type: 'game_updated',
        payload: { ...game, logs: moreLogs },
      });
    });
    expect(body.scrollTop).toBe(80 * LINE_HEIGHT_PX - VIEWPORT_HEIGHT_PX);
  });

  it('disambiguates duplicate log lines around the reading anchor during top eviction', () => {
    const noop = () => undefined;
    const logs = makeLogs(500, 0);
    // Insert a run of identical entries around index 100
    for (let i = 98; i <= 103; i += 1) {
      logs[i] = { level: 'info', ts: '12:01:40', msg: 'Compiling shader chunk...' };
    }

    const { rerender } = render(
      <I18nProvider initialLang="en">
        <TerminalLogsConsole
          gameId="g-dups"
          logs={logs}
          expanded
          errorsOnly={false}
          isOpeningFullLog={false}
          onToggleExpanded={noop}
          onToggleErrorsOnly={noop}
          onCopyLogs={noop}
          onDownloadFullLog={noop}
        />
      </I18nProvider>,
    );

    const body = screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_BODY);
    body.scrollTop = 100 * LINE_HEIGHT_PX;
    fireEvent.scroll(body);

    // Evict 12 lines from the top with fresh object clones (simulating SSE JSON payload)
    const nextLogs = [
      ...logs.slice(12).map((entry) => ({ ...entry })),
      ...makeLogs(12, 500),
    ];

    rerender(
      <I18nProvider initialLang="en">
        <TerminalLogsConsole
          gameId="g-dups"
          logs={nextLogs}
          expanded
          errorsOnly={false}
          isOpeningFullLog={false}
          onToggleExpanded={noop}
          onToggleErrorsOnly={noop}
          onCopyLogs={noop}
          onDownloadFullLog={noop}
        />
      </I18nProvider>,
    );

    expect(body.scrollTop).toBe(88 * LINE_HEIGHT_PX);
  });

  it('does not flicker the button during smooth scroll progress and cancels if the user scrolls back up', async () => {
    const user = userEvent.setup();
    const noop = () => undefined;
    const scrollToSpy = vi.fn();
    Object.defineProperty(HTMLElement.prototype, 'scrollTo', {
      configurable: true,
      writable: true,
      value: scrollToSpy,
    });
    mockReducedMotion(false);

    render(
      <I18nProvider initialLang="en">
        <TerminalLogsConsole
          gameId="g-smooth-interrupt"
          logs={makeLogs(100)}
          expanded
          errorsOnly={false}
          isOpeningFullLog={false}
          onToggleExpanded={noop}
          onToggleErrorsOnly={noop}
          onCopyLogs={noop}
          onDownloadFullLog={noop}
        />
      </I18nProvider>,
    );

    const body = screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_BODY);
    body.scrollTop = 100;
    fireEvent.scroll(body);

    await user.click(screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_LATEST_BTN));
    expect(scrollToSpy).toHaveBeenCalledWith({
      top: 100 * LINE_HEIGHT_PX - VIEWPORT_HEIGHT_PX,
      behavior: 'smooth',
    });

    // Intermediate downward frame during smooth scroll -> button stays hidden
    body.scrollTop = 600;
    fireEvent.scroll(body);
    expect(
      screen.queryByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_LATEST_BTN),
    ).not.toBeInTheDocument();

    // User scrolls back up mid-animation -> cancels smooth scroll and shows button again
    body.scrollTop = 450;
    fireEvent.scroll(body);
    expect(
      screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_LATEST_BTN),
    ).toBeInTheDocument();
  });

  it('jumps to the end and resumes following when switching to a different game while mounted', () => {
    const noop = () => undefined;
    const gameALogs = makeLogs(80, 0);
    const gameBLogs = makeLogs(120, 1000);

    const { rerender } = render(
      <I18nProvider initialLang="en">
        <TerminalLogsConsole
          gameId="game-a"
          logs={gameALogs}
          expanded
          errorsOnly={false}
          isOpeningFullLog={false}
          onToggleExpanded={noop}
          onToggleErrorsOnly={noop}
          onCopyLogs={noop}
          onDownloadFullLog={noop}
        />
      </I18nProvider>,
    );

    const body = screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_BODY);
    body.scrollTop = 100;
    fireEvent.scroll(body);
    expect(
      screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_LATEST_BTN),
    ).toBeInTheDocument();

    rerender(
      <I18nProvider initialLang="en">
        <TerminalLogsConsole
          gameId="game-b"
          logs={gameBLogs}
          expanded
          errorsOnly={false}
          isOpeningFullLog={false}
          onToggleExpanded={noop}
          onToggleErrorsOnly={noop}
          onCopyLogs={noop}
          onDownloadFullLog={noop}
        />
      </I18nProvider>,
    );

    expect(body.scrollTop).toBe(120 * LINE_HEIGHT_PX - VIEWPORT_HEIGHT_PX);
    expect(
      screen.queryByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_LATEST_BTN),
    ).not.toBeInTheDocument();
  });

  it('respects prefers-reduced-motion when clicking "Go to latest"', async () => {
    const user = userEvent.setup();
    const noop = () => undefined;
    const scrollToSpy = vi.fn(function (this: HTMLElement, options?: ScrollToOptions) {
      if (options && typeof options.top === 'number') {
        this.scrollTop = options.top;
      }
    });
    Object.defineProperty(HTMLElement.prototype, 'scrollTo', {
      configurable: true,
      writable: true,
      value: scrollToSpy,
    });

    // Motion allowed -> uses smooth scrollTo
    mockReducedMotion(false);
    const { unmount } = render(
      <I18nProvider initialLang="en">
        <TerminalLogsConsole
          gameId="g-motion"
          logs={makeLogs(100)}
          expanded
          errorsOnly={false}
          isOpeningFullLog={false}
          onToggleExpanded={noop}
          onToggleErrorsOnly={noop}
          onCopyLogs={noop}
          onDownloadFullLog={noop}
        />
      </I18nProvider>,
    );

    const body = screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_BODY);
    body.scrollTop = 100;
    fireEvent.scroll(body);

    await user.click(screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_LATEST_BTN));
    expect(scrollToSpy).toHaveBeenCalledWith({
      top: 100 * LINE_HEIGHT_PX - VIEWPORT_HEIGHT_PX,
      behavior: 'smooth',
    });
    expect(body.scrollTop).toBe(100 * LINE_HEIGHT_PX - VIEWPORT_HEIGHT_PX);

    unmount();
    scrollToSpy.mockClear();

    // prefers-reduced-motion: reduce -> jumps immediately without smooth scrollTo
    mockReducedMotion(true);
    render(
      <I18nProvider initialLang="en">
        <TerminalLogsConsole
          gameId="g-reduced"
          logs={makeLogs(100)}
          expanded
          errorsOnly={false}
          isOpeningFullLog={false}
          onToggleExpanded={noop}
          onToggleErrorsOnly={noop}
          onCopyLogs={noop}
          onDownloadFullLog={noop}
        />
      </I18nProvider>,
    );

    const reducedBody = screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_BODY);
    reducedBody.scrollTop = 100;
    fireEvent.scroll(reducedBody);

    await user.click(screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_LATEST_BTN));
    expect(scrollToSpy).not.toHaveBeenCalled();
    expect(reducedBody.scrollTop).toBe(100 * LINE_HEIGHT_PX - VIEWPORT_HEIGHT_PX);
  });

  it('handles missing window.matchMedia and Element.prototype.scrollTo gracefully', async () => {
    const user = userEvent.setup();
    const noop = () => undefined;

    Object.defineProperty(window, 'matchMedia', {
      configurable: true,
      writable: true,
      value: undefined,
    });
    Object.defineProperty(HTMLElement.prototype, 'scrollTo', {
      configurable: true,
      writable: true,
      value: undefined,
    });

    render(
      <I18nProvider initialLang="en">
        <TerminalLogsConsole
          gameId="g-fallback"
          logs={makeLogs(60)}
          expanded
          errorsOnly={false}
          isOpeningFullLog={false}
          onToggleExpanded={noop}
          onToggleErrorsOnly={noop}
          onCopyLogs={noop}
          onDownloadFullLog={noop}
        />
      </I18nProvider>,
    );

    const body = screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_BODY);
    body.scrollTop = 40;
    fireEvent.scroll(body);

    await user.click(screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_LATEST_BTN));
    expect(body.scrollTop).toBe(60 * LINE_HEIGHT_PX - VIEWPORT_HEIGHT_PX);
  });

  it.each([
    { lang: 'en' as const, label: 'Go to latest' },
    { lang: 'es' as const, label: 'Ir al final' },
  ])('renders the localized button label in $lang', async ({ lang, label }) => {
    renderGameDetail(makeGame({ status: 'failed', logs: makeLogs(80) }), { lang });

    const body = await screen.findByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_BODY);
    body.scrollTop = 20;
    fireEvent.scroll(body);

    await waitFor(() => {
      expect(
        screen.getByTestId(RecompilerrTestTags.MAIN_GAME_DETAIL_LOGS_LATEST_BTN),
      ).toHaveTextContent(label);
    });
  });
});
