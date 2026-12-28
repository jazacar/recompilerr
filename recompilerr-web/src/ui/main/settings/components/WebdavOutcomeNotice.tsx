import { useEffect, useRef } from 'react';
import type { WebdavConnectRequest } from '../../../../data/model/WebdavConnectRequest';
import { useI18n } from '../../../../i18n/useI18n';
import { FormatHelper } from '../../../../util/FormatHelper';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';
import { AppIcon } from '../../../components/AppIcon';
import type { WebdavTestOutcome } from '../WebdavTestOutcome';
import { WebdavTestSteps } from './WebdavTestSteps';

type Answer = Pick<WebdavConnectRequest, 'create_root_folder' | 'missing_id_action'>;

/** How the connection test ended. Two of its errors are questions, which `onAnswer` repeats it with. */
export function WebdavOutcomeNotice({
  outcome,
  onAnswer,
}: {
  outcome: WebdavTestOutcome;
  onAnswer: (answer: Answer) => void;
}) {
  const { t } = useI18n();
  const questionRef = useRef<HTMLDivElement | null>(null);

  // The button that was pressed is no longer there or is far from the question
  useEffect(() => {
    questionRef.current?.focus();
  }, [outcome]);

  if (outcome.ok) {
    const { usedBytes, limitBytes } = outcome;
    return (
      <div className="info-banner info-banner--info" role="status">
        <div className="od-row-top" style={{ '--od-gap': '10px' } as React.CSSProperties}>
          <AppIcon name="checkCircle" size="16px" />
          <div className="od-field od-fill" style={{ '--od-gap': '4px' } as React.CSSProperties}>
            <span className="t-caption" style={{ color: 'var(--text-primary)' }}>
              {outcome.message}
            </span>
            {usedBytes != null ? (
              <span className="t-caption" data-testid={RecompilerrTestTags.MAIN_SETTINGS_WEBDAV_USED}>
                {limitBytes
                  ? t('main_settings_webdav_used_space_limit', {
                      used: FormatHelper.formatBytes(usedBytes),
                      limit: FormatHelper.formatBytes(limitBytes),
                    })
                  : t('main_settings_webdav_used_space', { used: FormatHelper.formatBytes(usedBytes) })}
              </span>
            ) : null}
          </div>
        </div>
      </div>
    );
  }

  if (outcome.code === 'cloud_root_folder_missing' && outcome.folder) {
    return (
      <div
        ref={questionRef}
        className="info-banner info-banner--info webdav-question"
        role="group"
        aria-labelledby="webdav-question-title"
        aria-describedby="webdav-question-desc"
        tabIndex={-1}
        data-testid={RecompilerrTestTags.MAIN_SETTINGS_WEBDAV_QUESTION}
      >
        <h3 id="webdav-question-title" className="t-title">
          {t('main_settings_webdav_root_missing_title', { folder: outcome.folder })}
        </h3>
        <p id="webdav-question-desc" className="t-caption">
          {t('main_settings_webdav_root_missing_desc')}
        </p>
        <AppButton
          variant="primary"
          icon="folder"
          iconSize="15px"
          className="webdav-question__btn"
          data-testid={RecompilerrTestTags.MAIN_SETTINGS_WEBDAV_CREATE_FOLDER_BTN}
          onClick={() => onAnswer({ create_root_folder: true })}
        >
          <span>{t('main_settings_webdav_root_missing_btn')}</span>
        </AppButton>
      </div>
    );
  }

  if (outcome.code === 'cloud_storage_id_missing') {
    return (
      <div
        ref={questionRef}
        className="info-banner webdav-question"
        role="group"
        aria-labelledby="webdav-question-title"
        aria-describedby="webdav-question-desc"
        tabIndex={-1}
        data-testid={RecompilerrTestTags.MAIN_SETTINGS_WEBDAV_QUESTION}
      >
        <h3 id="webdav-question-title" className="t-title">
          {t(
            outcome.canRestore
              ? 'main_settings_webdav_id_missing_title'
              : 'main_settings_webdav_id_unknown_title',
          )}
        </h3>
        <p id="webdav-question-desc" className="t-caption">
          {t(
            outcome.canRestore
              ? 'main_settings_webdav_id_missing_desc'
              : 'main_settings_webdav_id_unknown_desc',
          )}
        </p>
        <div className="webdav-choices">
          {outcome.canRestore ? (
            <div className="webdav-choice">
              <strong className="t-body">{t('main_settings_webdav_id_restore_title')}</strong>
              <span className="t-caption od-fill">{t('main_settings_webdav_id_restore_desc')}</span>
              <AppButton
                variant="primary"
                className="webdav-question__btn"
                data-testid={RecompilerrTestTags.MAIN_SETTINGS_WEBDAV_RESTORE_BTN}
                onClick={() => onAnswer({ missing_id_action: 'restore' })}
              >
                <span>{t('main_settings_webdav_id_restore_btn')}</span>
              </AppButton>
            </div>
          ) : null}
          <div className="webdav-choice">
            <strong className="t-body">{t('main_settings_webdav_id_new_title')}</strong>
            <span className="t-caption od-fill">{t('main_settings_webdav_id_new_desc')}</span>
            <AppButton
              variant="secondary"
              className="webdav-question__btn"
              data-testid={RecompilerrTestTags.MAIN_SETTINGS_WEBDAV_START_NEW_BTN}
              onClick={() => onAnswer({ missing_id_action: 'start_new' })}
            >
              <span>{t('main_settings_webdav_id_new_btn')}</span>
            </AppButton>
          </div>
        </div>
      </div>
    );
  }

  return (
    <>
      <div
        className="info-banner info-banner--error"
        role="alert"
        data-testid={RecompilerrTestTags.MAIN_SETTINGS_WEBDAV_ERROR}
      >
        <div className="od-row-top" style={{ '--od-gap': '10px' } as React.CSSProperties}>
          <AppIcon name="alertCircle" size="16px" />
          <span
            className="t-caption od-fill"
            style={{ color: 'var(--status-error-text)', overflowWrap: 'anywhere' }}
          >
            {outcome.message}
          </span>
        </div>
      </div>
      {outcome.step ? <WebdavTestSteps failedStep={outcome.step} /> : null}
    </>
  );
}
