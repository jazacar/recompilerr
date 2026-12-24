import type { ConsoleInfo } from '../../../data/model/ConsoleInfo';
import type { Game } from '../../../data/model/Game';
import type { LibraryFilter } from '../../../data/model/LibraryFilter';
import type { LibrarySort } from '../../../data/model/LibrarySort';
import type { LibraryViewMode } from '../../../data/model/LibraryViewMode';

export interface LibraryState {
  isLoading: boolean;
  errorMessage: string | null;
  consoles: ConsoleInfo[];
  games: Game[];
  selectedConsole: string;
  searchQuery: string;
  filter: LibraryFilter;
  sort: LibrarySort;
  viewMode: LibraryViewMode;
  pendingDeleteGame: Game | null;
  isDeleting: boolean;
  exportingCloudGameId: string | null;
}
