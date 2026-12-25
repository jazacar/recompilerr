import type { ApiToken } from '../../../../data/model/ApiToken';
import type { AppSettings } from '../../../../data/model/AppSettings';
import type { CreateApiTokenRequest } from '../../../../data/model/CreateApiTokenRequest';
import type { CreateApiTokenResponse } from '../../../../data/model/CreateApiTokenResponse';
import { ApiAccessPolicyCard } from './ApiAccessPolicyCard';
import { ApiTokensCard } from './ApiTokensCard';
import { CreateApiTokenModal } from './CreateApiTokenModal';
import { McpIntegrationCard } from './McpIntegrationCard';

export function ApiAccessSettingsTab({
  settings,
  currentUsername,
  tokens,
  isSavingPolicy,
  isCreatingToken,
  isRevokingToken,
  createModalOpen,
  createdToken,
  onSetAuthRequired,
  onOpenCreateModal,
  onCloseCreateModal,
  onCreateToken,
  onRevokeToken,
}: {
  settings: AppSettings;
  currentUsername: string;
  tokens: ApiToken[];
  isSavingPolicy: boolean;
  isCreatingToken: boolean;
  isRevokingToken: (id: string) => boolean;
  createModalOpen: boolean;
  createdToken: CreateApiTokenResponse | null;
  onSetAuthRequired: (required: boolean) => Promise<boolean>;
  onOpenCreateModal: () => void;
  onCloseCreateModal: () => void;
  onCreateToken: (req: CreateApiTokenRequest) => Promise<void>;
  onRevokeToken: (token: ApiToken) => Promise<void>;
}) {
  return (
    <>
      <ApiAccessPolicyCard
        settings={settings}
        currentUsername={currentUsername}
        isSaving={isSavingPolicy}
        onSetAuthRequired={onSetAuthRequired}
      />

      <ApiTokensCard
        tokens={tokens}
        isRevokingToken={isRevokingToken}
        onOpenCreateModal={onOpenCreateModal}
        onRevokeToken={onRevokeToken}
      />

      <McpIntegrationCard settings={settings} />

      <CreateApiTokenModal
        open={createModalOpen}
        isCreating={isCreatingToken}
        createdToken={createdToken}
        onClose={onCloseCreateModal}
        onCreate={onCreateToken}
      />
    </>
  );
}
