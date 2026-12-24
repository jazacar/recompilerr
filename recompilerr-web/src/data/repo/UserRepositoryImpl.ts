import { AppLogger } from '../../util/AppLogger';
import type { CreateUserRequest } from '../model/CreateUserRequest';
import type { UpdateUserRequest } from '../model/UpdateUserRequest';
import type { User } from '../model/User';
import type { ApiClient } from '../remote/ApiClient';
import type { UserRepository } from './UserRepository';

const TAG = 'UserRepositoryImpl';

export class UserRepositoryImpl implements UserRepository {
  private readonly apiClient: ApiClient;

  constructor(apiClient: ApiClient) {
    this.apiClient = apiClient;
  }

  async listUsers(): Promise<User[]> {
    AppLogger.debug(TAG, 'listUsers - loading users');
    return this.apiClient.requestJson<User[]>('/api/v1/users');
  }

  async createUser(req: CreateUserRequest): Promise<User> {
    AppLogger.debug(TAG, `createUser - username=${req.username} role=${req.role}`);
    return this.apiClient.requestJson<User>('/api/v1/users', {
      method: 'POST',
      body: req,
    });
  }

  async updateUser(id: string, req: UpdateUserRequest): Promise<User> {
    AppLogger.debug(TAG, `updateUser - id=${id}`);
    return this.apiClient.requestJson<User>(`/api/v1/users/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      body: req,
    });
  }

  async deleteUser(id: string): Promise<void> {
    AppLogger.debug(TAG, `deleteUser - id=${id}`);
    await this.apiClient.requestJson<{ deleted: boolean }>(
      `/api/v1/users/${encodeURIComponent(id)}`,
      { method: 'DELETE' },
    );
  }
}
