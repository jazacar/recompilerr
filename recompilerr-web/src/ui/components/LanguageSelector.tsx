import { useI18n } from '../../i18n/useI18n';
import { RecompilerrTestTags } from '../../util/RecompilerrTestTags';
import { AppIcon } from './AppIcon';
import { PopoverMenu } from './PopoverMenu';
import type { PopoverMenuItem } from './PopoverMenuItem';

export function LanguageSelector({ className = '' }: { className?: string }) {
  const { lang, availableLanguages, setLang, t } = useI18n();

  const items: PopoverMenuItem[] = availableLanguages.map((item) => ({
    id: item.code,
    label: item.name,
    icon: item.code === lang ? 'check' : undefined,
    active: item.code === lang,
    testId: `${RecompilerrTestTags.LANGUAGE_SELECTOR_OPTION_PREFIX}${item.code}`,
    onSelect: () => setLang(item.code),
  }));

  const triggerClass = ['app-btn', 'app-btn--ghost', 'app-btn--sm', 'lang-selector__trigger', className]
    .filter(Boolean)
    .join(' ');

  return (
    <PopoverMenu
      items={items}
      triggerClassName={triggerClass}
      triggerAriaLabel={t('main_settings_lang_label')}
      triggerTestId={RecompilerrTestTags.LANGUAGE_SELECTOR_TRIGGER}
      triggerContent={
        <>
          <AppIcon name="globe" size="15px" />
          <span>{lang.toUpperCase()}</span>
        </>
      }
    />
  );
}
