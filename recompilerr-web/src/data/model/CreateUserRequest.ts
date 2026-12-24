import type { UserRole } from './UserRole';

export interface CreateUserRequest {
  username: string;
  display_name: string;
  password: string;
  role: UserRole;
}
