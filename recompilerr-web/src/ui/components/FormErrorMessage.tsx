import { useI18n } from '../../i18n/useI18n';
import { AppIcon } from './AppIcon';

export function FormErrorMessage({
  id,
  message,
  visible = false,
}: {
  id: string;
  message: string;
  visible?: boolean;
}) {
  const { t } = useI18n();

  return (
    <div id={id} className={`form-error ${visible ? 'is-visible' : ''}`}>
      <AppIcon name="alertCircle" size="14px" label={t('common_error_label')} />
      <span>{message}</span>
    </div>
  );
}
