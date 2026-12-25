import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { useRequestActivity } from '../../../app/useRequestActivity';
import { ProgressBar } from '../../../components/ProgressBar';

export function TopLoadingBar() {
  const { t } = useI18n();
  const visible = useRequestActivity();
  if (!visible) return null;

  return (
    <div className="top-loading-bar" data-testid={RecompilerrTestTags.MAIN_SHELL_TOP_LOADING_BAR}>
      <ProgressBar value={0} indeterminate ariaLabel={t('common_loading')} />
    </div>
  );
}
