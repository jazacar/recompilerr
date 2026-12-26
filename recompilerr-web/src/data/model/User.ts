import type { UserRole } from './UserRole';

export interface User {
  id: string;
  username: string;
  display_name: string;
  initials: string;
  role: UserRole;
  active: boolean;
  last_login_at?: string | null;
  created_at?: string | null;
  ai_configured?: boolean;
}
