export interface LoginState {
  username: string;
  password: string;
  remember: boolean;
  showPassword: boolean;
  isSubmitting: boolean;
  errorMessage: string | null;
}
