/** Counts the HTTP requests that are in flight, so that the UI can show that the server is working. */
export class RequestActivity {
  private inFlight = 0;
  private listeners = new Set<() => void>();

  /** Counts a request. The returned function ends it, and does nothing if it is called again. */
  begin(): () => void {
    this.update(1);
    let ended = false;
    return () => {
      if (ended) return;
      ended = true;
      this.update(-1);
    };
  }

  isActive = (): boolean => this.inFlight > 0;

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };

  private update(change: number): void {
    this.inFlight += change;
    this.listeners.forEach((listener) => listener());
  }
}
