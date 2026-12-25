import type { SettingsTabId } from '../../../data/model/SettingsTabId';

export const MainRoute = {
  Library: '/library',
  GameDetail: '/games/:id',
  Settings: '/settings',
  LegacyCloudSettings: '/settings/cloud',
  SettingsTab: '/settings/:tab',
  gameDetailPath(id: string): string {
    return `/games/${encodeURIComponent(id)}`;
  },
  settingsTabPath(tab: SettingsTabId): string {
    return `/settings/${tab}`;
  },
} as const;
