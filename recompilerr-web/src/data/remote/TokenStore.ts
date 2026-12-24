const STORAGE_KEY = 'recompilerr.auth_token';

export class TokenStore {
  private memoryToken: string | null = null;

  getToken(): string | null {
    if (this.memoryToken) return this.memoryToken;
    try {
      const fromLocal = window.localStorage.getItem(STORAGE_KEY);
      if (fromLocal) {
        this.memoryToken = fromLocal;
        return fromLocal;
      }
      const fromSession = window.sessionStorage.getItem(STORAGE_KEY);
      if (fromSession) {
        this.memoryToken = fromSession;
        return fromSession;
      }
    } catch {
      // Storage blocked
    }
    return null;
  }

  setToken(token: string, remember = true): void {
    this.memoryToken = token;
    try {
      if (remember) {
        window.localStorage.setItem(STORAGE_KEY, token);
        window.sessionStorage.removeItem(STORAGE_KEY);
      } else {
        window.sessionStorage.setItem(STORAGE_KEY, token);
        window.localStorage.removeItem(STORAGE_KEY);
      }
    } catch {
      // Storage blocked; keep in memory
    }
  }

  clear(): void {
    this.memoryToken = null;
    try {
      window.localStorage.removeItem(STORAGE_KEY);
      window.sessionStorage.removeItem(STORAGE_KEY);
    } catch {
      // Ignore
    }
  }
}
