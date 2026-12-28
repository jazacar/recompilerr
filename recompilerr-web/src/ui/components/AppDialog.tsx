import { useEffect, useId, useRef } from 'react';
import type { ReactNode } from 'react';
import { useI18n } from '../../i18n/useI18n';
import { AppButton } from './AppButton';

export function AppDialog({
  open,
  title,
  closedby = 'any',
  size = 'md',
  showCloseButton = true,
  onClose,
  footer,
  children,
  testId,
}: {
  open: boolean;
  title: string;
  closedby?: 'any' | 'closerequest' | 'none';
  size?: 'sm' | 'md';
  showCloseButton?: boolean;
  onClose: () => void;
  footer?: ReactNode;
  children: ReactNode;
  testId?: string;
}) {
  const { t } = useI18n();
  const dialogRef = useRef<HTMLDialogElement | null>(null);
  const titleId = useId();
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;

  useEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;

    if (open) {
      if (!dialog.open) {
        dialog.showModal();
      }
    } else if (dialog.open) {
      dialog.close();
    }
  }, [open]);

  useEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;

    const handleClose = () => {
      dialog.returnValue = '';
      onCloseRef.current();
    };

    // For browsers without `closedby`
    const handleCancel = (ev: Event) => {
      if (closedby === 'none' && ev.target === dialog) ev.preventDefault();
    };

    dialog.addEventListener('close', handleClose);
    dialog.addEventListener('cancel', handleCancel);

    let cleanupBackdrop: (() => void) | undefined;
    const supportsClosedBy =
      typeof HTMLDialogElement !== 'undefined' && 'closedBy' in HTMLDialogElement.prototype;

    if (!supportsClosedBy && closedby === 'any') {
      let pressedOutside = false;
      const isOutside = (ev: PointerEvent) => {
        const rect = dialog.getBoundingClientRect();
        return (
          ev.clientX < rect.left ||
          ev.clientX > rect.right ||
          ev.clientY < rect.top ||
          ev.clientY > rect.bottom
        );
      };
      const handlePointerDown = (ev: PointerEvent) => {
        pressedOutside = isOutside(ev);
      };
      const handlePointerUp = (ev: PointerEvent) => {
        if (pressedOutside && isOutside(ev) && dialog.open) {
          dialog.close();
        }
        pressedOutside = false;
      };
      dialog.addEventListener('pointerdown', handlePointerDown);
      dialog.addEventListener('pointerup', handlePointerUp);
      cleanupBackdrop = () => {
        dialog.removeEventListener('pointerdown', handlePointerDown);
        dialog.removeEventListener('pointerup', handlePointerUp);
      };
    }

    return () => {
      dialog.removeEventListener('close', handleClose);
      dialog.removeEventListener('cancel', handleCancel);
      cleanupBackdrop?.();
    };
  }, [closedby]);

  const dialogClass = ['app-dialog', size === 'sm' ? 'app-dialog--sm' : '']
    .filter(Boolean)
    .join(' ');

  return (
    <dialog
      ref={dialogRef}
      className={dialogClass}
      aria-labelledby={titleId}
      data-testid={testId}
      {...({ closedby } as Record<string, unknown>)}
    >
      <div className="app-dialog__header">
        <h1 id={titleId} className="app-dialog__title">
          {title}
        </h1>
        {showCloseButton ? (
          <AppButton
            variant="ghost"
            iconOnly
            icon="x"
            iconSize="17px"
            aria-label={t('common_close')}
            onClick={() => dialogRef.current?.close()}
          />
        ) : null}
      </div>
      <div className="app-dialog__body">{children}</div>
      {footer ? <div className="app-dialog__footer">{footer}</div> : null}
    </dialog>
  );
}
