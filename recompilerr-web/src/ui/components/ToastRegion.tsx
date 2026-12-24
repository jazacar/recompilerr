import { useI18n } from '../../i18n/useI18n';
import { AppButton } from './AppButton';
import { AppIcon } from './AppIcon';
import type { IconName } from './IconName';
import type { ToastTone } from './ToastTone';
import { useToast } from './useToast';

const TONE_ICONS: Record<ToastTone, IconName> = {
  success: 'checkCircle',
  info: 'info',
  warning: 'alertTriangle',
  error: 'alertCircle',
};

export function ToastRegion() {
  const { toasts, dismissToast } = useToast();
  const { t } = useI18n();

  return (
    <div id="toast-region" className="toast-region" aria-live="polite" aria-atomic="false">
      {toasts.map((item) => (
        <div key={item.id} className="toast-item" data-tone={item.tone} role="status">
          <span className="toast-item__icon">
            <AppIcon name={TONE_ICONS[item.tone]} size="18px" />
          </span>
          <div className="od-fill">{item.message}</div>
          <AppButton
            variant="ghost"
            size="sm"
            icon="x"
            iconSize="15px"
            aria-label={t('common_close')}
            style={{ minHeight: '28px', padding: '0 6px' }}
            onClick={() => dismissToast(item.id)}
          />
        </div>
      ))}
    </div>
  );
}
