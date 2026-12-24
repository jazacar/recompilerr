import type { CreateUserRequest } from '../model/CreateUserRequest';
import type { UpdateUserRequest } from '../model/UpdateUserRequest';
import type { User } from '../model/User';

export interface UserRepository {
  listUsers(): Promise<User[]>;
  createUser(req: CreateUserRequest): Promise<User>;
  updateUser(id: string, req: UpdateUserRequest): Promise<User>;
  deleteUser(id: string): Promise<void>;
}
