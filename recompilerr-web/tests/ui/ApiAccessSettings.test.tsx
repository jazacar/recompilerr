import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import type { User } from '../../src/data/model/User';
import { RecompilerrTestTags } from '../../src/util/RecompilerrTestTags';
import { FakeApiTokenRepository } from '../fakes/FakeApiTokenRepository';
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

const REGULAR_USER: User = {
  id: 'u-user',
  username: 'player',
  display_name: 'Player',
  initials: 'PL',
  role: 'USER',
  active: true,
};

describe('Settings -> API & MCP tab', () => {
  it('lets admins create (reveal once), revoke API tokens, and toggle unauthenticated access with confirmation', async () => {
    const user = userEvent.setup();
    const apiTokenRepository = new FakeApiTokenRepository();
    const settingsRepository = new FakeSettingsRepository();

    renderWithProviders({
      initialEntries: ['/settings/api'],
      container: {
        authRepository: new FakeAuthRepository({ initialUser: ADMIN_USER }),
        apiTokenRepository,
        gameRepository: new FakeGameRepository(),
        settingsRepository,
        userRepository: new FakeUserRepository([ADMIN_USER]),
      },
    });

    // MCP snippet includes Authorization header while auth is required
    const mcpCard = await screen.findByTestId(RecompilerrTestTags.MAIN_SETTINGS_API_MCP_CARD);
    const mcpSnippet = within(mcpCard).getByTestId(RecompilerrTestTags.MAIN_SETTINGS_API_MCP_SNIPPET);
    const curlSnippet = within(mcpCard).getByTestId(
      RecompilerrTestTags.MAIN_SETTINGS_API_CURL_SNIPPET,
    );
    expect(mcpSnippet.textContent).toContain('Authorization');
    expect(mcpSnippet.textContent).toContain('/api/v1/mcp');
    expect(mcpSnippet).toHaveClass('mcp-code-block');
    expect(curlSnippet).toHaveClass('mcp-code-block');

    const endpointCodes = within(mcpCard).getAllByText(/\/api\/v1\/(mcp|openapi\.json)$/, {
      selector: 'code',
    });
    expect(endpointCodes).toHaveLength(2);
    for (const code of endpointCodes) {
      expect(code).toHaveClass('mcp-endpoint-url');
    }

    // Create a new API token and verify one-time secret reveal
    await user.click(screen.getByTestId(RecompilerrTestTags.MAIN_SETTINGS_API_TOKEN_NEW_BTN));
    const dialog = await screen.findByTestId(RecompilerrTestTags.MODAL_API_TOKEN_DIALOG);
    await user.type(within(dialog).getByTestId(RecompilerrTestTags.MODAL_API_TOKEN_NAME), 'Claude MCP');
    await user.selectOptions(within(dialog).getByTestId(RecompilerrTestTags.MODAL_API_TOKEN_EXPIRY), '30');
    await user.click(within(dialog).getByTestId(RecompilerrTestTags.MODAL_API_TOKEN_SUBMIT));

    const revealInput = (await screen.findByTestId(
      RecompilerrTestTags.MODAL_API_TOKEN_REVEAL_INPUT,
    )) as HTMLInputElement;
    expect(revealInput.value).toMatch(/^rcp_/);

    await user.click(within(dialog).getAllByRole('button', { name: 'Close' })[0]);

    // Token appears in the list with masked prefix and can be revoked
    const row = await screen.findByTestId(
      `${RecompilerrTestTags.MAIN_SETTINGS_API_TOKEN_ROW_PREFIX}tok-fake-1`,
    );
    expect(within(row).getByText('Claude MCP')).toBeInTheDocument();
    await user.click(
      within(row).getByTestId(
        `${RecompilerrTestTags.MAIN_SETTINGS_API_TOKEN_REVOKE_PREFIX}tok-fake-1`,
      ),
    );
    const getOpenConfirmDialog = async () => {
      let openDialog: HTMLElement | undefined;
      await waitFor(() => {
        openDialog = screen
          .getAllByTestId(RecompilerrTestTags.MODAL_CONFIRM_DIALOG)
          .find((el) => el.hasAttribute('open'));
        expect(openDialog).toBeDefined();
      });
      return openDialog!;
    };

    const confirmDialog = await getOpenConfirmDialog();
    await user.click(within(confirmDialog).getByTestId(RecompilerrTestTags.MODAL_CONFIRM_ACCEPT));

    await waitFor(() => {
      expect(
        screen.queryByTestId(
          `${RecompilerrTestTags.MAIN_SETTINGS_API_TOKEN_ROW_PREFIX}tok-fake-1`,
        ),
      ).not.toBeInTheDocument();
    });

    // Disabling api_auth_required opens confirmation, shows warning banner, and updates MCP snippet
    const toggle = screen.getByTestId(RecompilerrTestTags.MAIN_SETTINGS_API_AUTH_TOGGLE);
    await user.click(toggle);
    const policyConfirm = await getOpenConfirmDialog();
    await user.click(within(policyConfirm).getByTestId(RecompilerrTestTags.MODAL_CONFIRM_ACCEPT));

    expect(
      await screen.findByTestId(RecompilerrTestTags.MAIN_SETTINGS_API_AUTH_WARNING),
    ).toBeInTheDocument();
    expect(
      screen.getByTestId(RecompilerrTestTags.MAIN_SETTINGS_API_MCP_SNIPPET).textContent,
    ).not.toContain('Authorization');
  });

  it('hides the API & MCP tab from non-admin users', async () => {
    renderWithProviders({
      initialEntries: ['/settings/api'],
      container: {
        authRepository: new FakeAuthRepository({ initialUser: REGULAR_USER }),
        gameRepository: new FakeGameRepository(),
        settingsRepository: new FakeSettingsRepository(),
        userRepository: new FakeUserRepository([REGULAR_USER]),
      },
    });

    await screen.findByTestId(RecompilerrTestTags.MAIN_SETTINGS_SCREEN);
    expect(
      screen.queryByTestId(`${RecompilerrTestTags.MAIN_SETTINGS_TAB_PREFIX}api`),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByTestId(RecompilerrTestTags.MAIN_SETTINGS_API_POLICY_CARD),
    ).not.toBeInTheDocument();
  });
});
