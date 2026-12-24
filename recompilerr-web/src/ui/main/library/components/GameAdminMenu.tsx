import type { Game } from '../../../../data/model/Game';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppIcon } from '../../../components/AppIcon';
import { PopoverMenu } from '../../../components/PopoverMenu';
import type { PopoverMenuItem } from '../../../components/PopoverMenuItem';

export function GameAdminMenu({
  game,
  onSearch,
  onRecompile,
  onOpen,
  onDelete,
}: {
  game: Game;
  onSearch: (game: Game) => void;
  onRecompile: (game: Game, force?: boolean) => void;
  onOpen: (gameId: string) => void;
  onDelete: (game: Game) => void;
}) {
  const { t } = useI18n();

  const items: PopoverMenuItem[] = [
    {
      id: 'search',
      label: t('main_library_search_now'),
      icon: 'radar',
      onSelect: () => onSearch(game),
    },
    {
      id: 'recompile',
      label: t('main_library_force_recompile'),
      icon: 'refresh',
      onSelect: () => onRecompile(game, true),
    },
    {
      id: 'detail',
      label: t('main_library_view_detail'),
      icon: 'externalLink',
      onSelect: () => onOpen(game.id),
    },
    {
      id: 'delete',
      label: t('common_delete'),
      icon: 'trash',
      danger: true,
      separatorBefore: true,
      onSelect: () => onDelete(game),
    },
  ];

  return (
    <PopoverMenu
      items={items}
      triggerClassName="game-card__menu-btn"
      triggerAriaLabel={t('main_library_options_aria', { title: game.title })}
      triggerTestId={`${RecompilerrTestTags.MAIN_LIBRARY_GAME_MENU_PREFIX}${game.id}`}
      triggerContent={<AppIcon name="more" size="16px" />}
    />
  );
}
