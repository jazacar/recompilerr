import type { GameStrategy } from '../../../../data/model/GameStrategy';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppIcon } from '../../../components/AppIcon';

export function BuildStrategyAccordion({ strategy }: { strategy: GameStrategy }) {
  const { t } = useI18n();

  return (
    <details
      className="strategy-accordion"
      data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_STRATEGY_ACCORDION}
    >
      <summary>
        <span className="od-row">
          <AppIcon name="wrench" size="15px" />
          <span>{t('main_game_detail_strategy_title')}</span>
        </span>
        <AppIcon name="chevronDown" size="16px" />
      </summary>
      <div className="strategy-accordion__body">
        <div className="od-field">
          <span className="t-caption">{t('main_game_detail_strategy_deps')}</span>
          <span className="t-mono">{strategy.deps}</span>
        </div>
        <div className="od-field">
          <span className="t-caption">{t('main_game_detail_strategy_command')}</span>
          <pre className="code-snippet">{strategy.command}</pre>
        </div>
        <div className="od-field">
          <span className="t-caption">{t('main_game_detail_strategy_packaging')}</span>
          <span className="t-caption" style={{ color: 'var(--text-primary)' }}>
            {strategy.packaging}
          </span>
        </div>
      </div>
    </details>
  );
}
