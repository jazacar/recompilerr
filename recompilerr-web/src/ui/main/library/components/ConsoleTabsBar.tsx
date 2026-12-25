import type { CSSProperties } from 'react';
import type { ConsoleInfo } from '../../../../data/model/ConsoleInfo';
import { useI18n } from '../../../../i18n/useI18n';
import { ConsoleVisualMap } from '../../../../util/ConsoleVisualMap';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';
import { AppIcon } from '../../../components/AppIcon';
import { ConsoleTabsSkeleton } from './ConsoleTabsSkeleton';

export function ConsoleTabsBar({
  consoles,
  isLoading,
  selectedConsole,
  consoleCounts,
  isAdmin,
  onSelectConsole,
  onOpenUpload,
}: {
  consoles: ConsoleInfo[];
  isLoading: boolean;
  selectedConsole: string;
  consoleCounts: Record<string, number>;
  isAdmin: boolean;
  onSelectConsole: (consoleId: string) => void;
  onOpenUpload: () => void;
}) {
  const { t } = useI18n();

  return (
    <header className="library-header">
      {isLoading && consoles.length === 0 ? (
        <ConsoleTabsSkeleton />
      ) : (
        <div
          className="od-rail console-tabs-rail"
          role="tablist"
          aria-label={t('main_library_consoles_aria')}
          data-testid={RecompilerrTestTags.MAIN_LIBRARY_CONSOLE_TABS}
        >
          {consoles.map((consoleItem) => {
            const visual = ConsoleVisualMap[consoleItem.id] ?? ConsoleVisualMap.switch;
            const count = consoleCounts[consoleItem.id] ?? consoleItem.game_count ?? 0;
            return (
              <button
                key={consoleItem.id}
                type="button"
                className="console-tab"
                role="tab"
                aria-selected={selectedConsole === consoleItem.id}
                data-testid={`${RecompilerrTestTags.MAIN_LIBRARY_CONSOLE_TAB_PREFIX}${consoleItem.id}`}
                style={
                  {
                    '--tab-accent': visual.accent,
                    '--tab-accent-text': visual.accentText,
                  } as CSSProperties
                }
                onClick={() => onSelectConsole(consoleItem.id)}
              >
                <span className="console-tab__icon">
                  <AppIcon name={visual.icon} size="18px" />
                </span>
                <span>{consoleItem.name}</span>
                <span className="console-tab__count">{count}</span>
              </button>
            );
          })}
        </div>
      )}

      {isAdmin ? (
        <AppButton
          variant="primary"
          icon="plus"
          iconSize="17px"
          data-testid={RecompilerrTestTags.MAIN_LIBRARY_BTN_ADD_GAME}
          onClick={onOpenUpload}
        >
          <span>{t('main_library_add_game')}</span>
        </AppButton>
      ) : null}
    </header>
  );
}
