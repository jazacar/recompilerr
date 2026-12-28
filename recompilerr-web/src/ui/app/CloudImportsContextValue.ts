import type { CloudImport } from '../../data/model/CloudImport';

export interface CloudImportsContextValue {
  /** Newest first. Empty if the active storage does not import in the background. */
  imports: CloudImport[];
  /** The ones to show in every page: running, or failed not long ago, and not hidden. */
  notices: CloudImport[];
  isRunning: boolean;
  /** Shows an import that has just started, and follows it. */
  followImport: (started: CloudImport) => void;
  /** Asks the server now, for example if it says that an import goes on. */
  refreshImports: () => void;
  /** An import that failed because its console is not known, and that the user wants to try again. */
  consoleQuestion: CloudImport | null;
  /** Opens the dialog to add a game with the file of this import. */
  askConsole: (cloudImport: CloudImport | null) => void;
  /** Until its state changes. */
  hideNotice: (cloudImport: CloudImport) => void;
}
