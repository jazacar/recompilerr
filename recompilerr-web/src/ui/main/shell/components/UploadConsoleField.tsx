import type { ConsoleDetection } from '../../../../data/model/ConsoleDetection';
import type { ConsoleInfo } from '../../../../data/model/ConsoleInfo';
import { useI18n } from '../../../../i18n/useI18n';
import { ConsoleVisualMap } from '../../../../util/ConsoleVisualMap';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';
import { AppIcon } from '../../../components/AppIcon';

export function UploadConsoleField({
  consoles,
  value,
  isChosen,
  canDetectLater,
  checking,
  detection,
  suggestion,
  choiceKept,
  onChoose,
  onKeep,
}: {
  consoles: ConsoleInfo[];
  /** Empty if the user has to choose. */
  value: string;
  /** The user chose it, so it is not a suggestion. */
  isChosen: boolean;
  /** Offers `auto`: the server looks inside the file when it has it. */
  canDetectLater: boolean;
  checking: boolean;
  detection: ConsoleDetection | null;
  /** The detected console, if games can be added for it. */
  suggestion: string | null;
  choiceKept: boolean;
  onChoose: (consoleId: string) => void;
  onKeep: () => void;
}) {
  const { t } = useI18n();
  const nameOf = (id: string) => {
    const labelKey = ConsoleVisualMap[id]?.labelKey;
    return consoles.find((c) => c.id === id)?.name ?? (labelKey ? t(labelKey) : id);
  };

  let hint: string | null = null;
  let warning: string | null = null;
  if (checking) {
    hint = t('main_upload_console_checking');
  } else if (detection?.unsupported_format) {
    warning = t('main_upload_console_unsupported_format', { format: detection.unsupported_format });
  } else if (detection?.console_id && !suggestion) {
    warning = t('main_upload_console_unavailable', { console: nameOf(detection.console_id) });
  } else if (suggestion && isChosen) {
    if (suggestion !== value && detection?.confidence === 'strong') {
      warning = t('main_upload_console_contradiction', { console: nameOf(suggestion) });
    }
  } else if (value === 'auto') {
    hint = t('main_upload_console_auto_hint');
  } else if (suggestion) {
    hint = t('main_upload_console_detected');
  } else if (detection?.has_game && !isChosen) {
    hint = t('main_upload_console_choose_hint');
  }
  if (isChosen && choiceKept) warning = null;

  return (
    <div className="form-field">
      <label className="form-label" htmlFor="upload-console-select">
        {t('main_upload_console_label')}
      </label>
      <select
        id="upload-console-select"
        className="form-select"
        data-testid={RecompilerrTestTags.MODAL_UPLOAD_CONSOLE_SELECT}
        aria-describedby="upload-console-hint"
        value={value}
        onChange={(e) => onChoose(e.target.value)}
      >
        {value === '' ? (
          <option value="" disabled>
            {t('main_upload_console_choose')}
          </option>
        ) : null}
        {canDetectLater ? <option value="auto">{t('main_upload_console_auto')}</option> : null}
        {consoles.length > 0 ? (
          consoles.map((c) => (
            <option key={c.id} value={c.id} disabled={c.future || !c.enabled}>
              {c.future ? `${c.name} (${t('common_coming_soon')})` : c.name}
            </option>
          ))
        ) : (
          <>
            <option value="switch">{t('common_console_switch')}</option>
            <option value="switch2">{t('common_console_switch2')}</option>
          </>
        )}
      </select>
      <span
        id="upload-console-hint"
        className="form-hint"
        role="status"
        data-testid={RecompilerrTestTags.MODAL_UPLOAD_CONSOLE_HINT}
      >
        {hint}
      </span>
      {warning ? (
        <div
          className="info-banner"
          role="alert"
          style={{ padding: '10px 12px' }}
          data-testid={RecompilerrTestTags.MODAL_UPLOAD_CONSOLE_WARNING}
        >
          <span className="od-row">
            <AppIcon name="alertCircle" size="16px" />
            <span className="t-caption od-fill">{warning}</span>
          </span>
          {isChosen ? (
            <div className="od-cluster">
              {suggestion ? (
                <AppButton size="sm" variant="secondary" onClick={() => onChoose(suggestion)}>
                  <span>{t('main_upload_console_use', { console: nameOf(suggestion) })}</span>
                </AppButton>
              ) : null}
              <AppButton size="sm" variant="ghost" onClick={onKeep}>
                <span>{t('main_upload_console_keep')}</span>
              </AppButton>
            </div>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}
