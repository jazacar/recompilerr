export interface PendingActions {
  /** Action that is running on the target, if there is one. */
  pendingAction: (target: string) => string | undefined;
  /** Runs the task, or ignores it and gives undefined if the target already has one running. */
  run: <T>(target: string, action: string, task: () => Promise<T>) => Promise<T | undefined>;
}
