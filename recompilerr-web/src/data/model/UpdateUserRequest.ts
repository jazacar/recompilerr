import type { UserRole } from './UserRole';

export interface UpdateUserRequest {
  display_name?: string;
  role?: UserRole;
  active?: boolean;
  password?: string;
}
