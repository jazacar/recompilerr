import type { CreateUserRequest } from '../../src/data/model/CreateUserRequest';
import type { UpdateUserRequest } from '../../src/data/model/UpdateUserRequest';
import type { User } from '../../src/data/model/User';
import { ApiError } from '../../src/data/remote/ApiError';
import type { UserRepository } from '../../src/data/repo/UserRepository';
import { FormatHelper } from '../../src/util/FormatHelper';

export class FakeUserRepository implements UserRepository {
  users: User[];

  constructor(users?: User[]) {
    this.users = users ?? [];
  }

  async listUsers(): Promise<User[]> {
    return this.users.map((u) => ({ ...u }));
  }

  async createUser(req: CreateUserRequest): Promise<User> {
    const created: User = {
      id: `u-${Date.now()}-${this.users.length}`,
      username: req.username,
      display_name: req.display_name,
      initials: FormatHelper.computeInitials(req.display_name),
      role: req.role,
      active: true,
      last_login_at: null,
      created_at: '2026-12-21T12:00:00Z',
    };
    this.users.push(created);
    return { ...created };
  }

  async updateUser(id: string, req: UpdateUserRequest): Promise<User> {
    const idx = this.users.findIndex((u) => u.id === id);
    if (idx < 0) throw new ApiError(404, 'User not found');
    this.users[idx] = {
      ...this.users[idx],
      display_name: req.display_name ?? this.users[idx].display_name,
      role: req.role ?? this.users[idx].role,
      active: req.active ?? this.users[idx].active,
    };
    return { ...this.users[idx] };
  }

  async deleteUser(id: string): Promise<void> {
    this.users = this.users.filter((u) => u.id !== id);
  }
}
