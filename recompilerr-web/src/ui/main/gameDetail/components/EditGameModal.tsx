import { useEffect, useRef, useState } from 'react';
import type { ChangeEvent, FormEvent } from 'react';
import type { Game } from '../../../../data/model/Game';
import { useI18n } from '../../../../i18n/useI18n';
import { FormValidationHelper } from '../../../../util/FormValidationHelper';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';
import { AppDialog } from '../../../components/AppDialog';
import { CoverVisual } from '../../../components/CoverVisual';
import { FormErrorMessage } from '../../../components/FormErrorMessage';

export function EditGameModal({
  open,
  game,
  isSaving,
  isFetchingCover,
  onClose,
  onSave,
  onFetchOnlineCover,
}: {
  open: boolean;
  game: Game;
  isSaving: boolean;
  isFetchingCover: boolean;
  onClose: () => void;
  onSave: (params: { title: string; coverFile: File | null; clearCover: boolean }) => void;
  onFetchOnlineCover: () => void;
}) {
  const { t } = useI18n();
  const [title, setTitle] = useState(game.title);
  const [coverFile, setCoverFile] = useState<File | null>(null);
  const [previewUrl, setPreviewUrl] = useState<string | null>(null);
  const [clearCover, setClearCover] = useState(false);
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const formRef = useRef<HTMLFormElement | null>(null);

  useEffect(() => {
    if (open) {
      setTitle(game.title);
      setCoverFile(null);
      setClearCover(false);
      setPreviewUrl(null);
    }
  }, [open, game.id, game.title]);

  useEffect(() => {
    return () => {
      if (previewUrl) URL.revokeObjectURL(previewUrl);
    };
  }, [previewUrl]);

  const handleCoverPicked = (ev: ChangeEvent<HTMLInputElement>) => {
    const file = ev.target.files?.[0] ?? null;
    if (!file) return;
    if (previewUrl) URL.revokeObjectURL(previewUrl);
    setCoverFile(file);
    setClearCover(false);
    setPreviewUrl(URL.createObjectURL(file));
  };

  const handleClearCover = () => {
    if (previewUrl) URL.revokeObjectURL(previewUrl);
    setCoverFile(null);
    setPreviewUrl(null);
    setClearCover(true);
    if (fileInputRef.current) fileInputRef.current.value = '';
  };

  const handleSubmit = (ev: FormEvent<HTMLFormElement>) => {
    ev.preventDefault();
    if (!FormValidationHelper.markFormFieldsInvalid(ev.currentTarget)) return;
    onSave({ title, coverFile, clearCover });
  };

  const previewGame: Game = {
    ...game,
    title: title || game.title,
    cover_url: clearCover ? null : previewUrl ?? game.cover_url,
  };

  return (
    <AppDialog
      open={open}
      title={t('main_game_detail_edit')}
      closedby="any"
      size="sm"
      onClose={onClose}
      testId={RecompilerrTestTags.MODAL_EDIT_GAME_DIALOG}
      footer={
        <>
          <AppButton variant="ghost" onClick={onClose} disabled={isSaving}>
            <span>{t('common_cancel')}</span>
          </AppButton>
          <AppButton
            variant="primary"
            loading={isSaving}
            onClick={() => formRef.current?.requestSubmit()}
          >
            <span>{t('common_save')}</span>
          </AppButton>
        </>
      }
    >
      <form ref={formRef} className="od-stack" style={{ '--od-gap': '16px' } as React.CSSProperties} onSubmit={handleSubmit} noValidate>
        <div className="form-field">
          <label className="form-label" htmlFor="edit-game-title-input">
            {t('main_game_detail_edit_title_label')}
          </label>
          <input
            id="edit-game-title-input"
            className="form-input"
            type="text"
            required
            minLength={1}
            autoFocus
            aria-invalid="false"
            data-error="edit-game-title-err"
            value={title}
            onChange={(e) => setTitle(e.target.value)}
          />
          <FormErrorMessage
            id="edit-game-title-err"
            message={t('main_game_detail_edit_title_error')}
          />
        </div>

        <div className="form-field">
          <span className="form-label">{t('main_game_detail_edit_cover_label')}</span>
          <span className="form-hint">{t('main_game_detail_edit_cover_hint')}</span>
          <div className="edit-cover-preview">
            <div className="edit-cover-preview__thumb">
              <CoverVisual game={previewGame} compact={!previewGame.cover_url} />
            </div>
            <div className="od-stack od-fill" style={{ '--od-gap': '8px' } as React.CSSProperties}>
              <input
                ref={fileInputRef}
                type="file"
                accept="image/png,image/jpeg,image/webp"
                className="visually-hidden"
                onChange={handleCoverPicked}
              />
              <AppButton
                variant="secondary"
                size="sm"
                icon="upload"
                iconSize="14px"
                onClick={() => fileInputRef.current?.click()}
              >
                <span>{t('main_game_detail_edit_cover_upload')}</span>
              </AppButton>
              <AppButton
                variant="secondary"
                size="sm"
                icon="globe"
                iconSize="14px"
                loading={isFetchingCover}
                data-testid={RecompilerrTestTags.MODAL_EDIT_GAME_FETCH_COVER_BTN}
                onClick={() => {
                  setCoverFile(null);
                  setClearCover(false);
                  if (previewUrl) {
                    URL.revokeObjectURL(previewUrl);
                    setPreviewUrl(null);
                  }
                  onFetchOnlineCover();
                }}
              >
                <span>{t('main_game_detail_edit_cover_fetch_online')}</span>
              </AppButton>
              <AppButton
                variant="ghost"
                size="sm"
                icon="trash"
                iconSize="14px"
                disabled={clearCover || (!game.cover_url && !coverFile)}
                onClick={handleClearCover}
              >
                <span>{t('main_game_detail_edit_cover_clear')}</span>
              </AppButton>
            </div>
          </div>
        </div>
      </form>
    </AppDialog>
  );
}
