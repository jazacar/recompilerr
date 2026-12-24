export interface SetupState {
  step: 1 | 2;
  username: string;
  displayName: string;
  password: string;
  confirmPassword: string;
  opencodeToken: string;
  passwordMismatch: boolean;
  isSubmitting: boolean;
  errorMessage: string | null;
}
