const flaggedFields = new WeakSet<Element>();
const announcedFields = new WeakSet<Element>();
let announceTimer: number | undefined;
let announcedField: Element | null = null;
let initialized = false;

export const FormValidationHelper = {
  // Minimum for new passwords, as in the server. A pattern counts characters, while `minLength`
  // counts UTF-16 units and would accept 4 emoji. Never apply it to existing passwords.
  NEW_PASSWORD_PATTERN: '.{8,}',

  linkError(el: HTMLElement, shown: boolean): void {
    const errorId = el.dataset.error;
    if (!errorId) return;
    const ids = (el.getAttribute('aria-describedby') || '')
      .split(/\s+/)
      .filter((id) => id && id !== errorId);
    if (shown) {
      ids.push(errorId);
    }
    if (ids.length > 0) {
      el.setAttribute('aria-describedby', ids.join(' '));
    } else {
      el.removeAttribute('aria-describedby');
    }
  },

  spokenText(node: HTMLElement): string {
    const copy = node.cloneNode(true) as HTMLElement;
    copy.querySelectorAll('[aria-hidden="true"]').forEach((n) => n.remove());
    copy.querySelectorAll('[role="img"][aria-label]').forEach((n) => {
      const label = n.getAttribute('aria-label') || '';
      n.replaceWith(`${label}: `);
    });
    return (copy.textContent || '').replace(/\s+/g, ' ').trim();
  },

  announceError(el: HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement): void {
    const errorId = el.dataset.error;
    if (!errorId) return;
    const errorNode = document.getElementById(errorId);
    const announcer = document.getElementById('aria-announcer');
    if (!errorNode || !announcer) return;

    const labelEl = el.labels?.[0];
    const prefix = labelEl ? `${FormValidationHelper.spokenText(labelEl)}: ` : '';
    window.clearTimeout(announceTimer);
    announcer.textContent = '';
    announcedField = el;
    announceTimer = window.setTimeout(() => {
      announcer.textContent = `${prefix}${FormValidationHelper.spokenText(errorNode)}`;
    }, 350);
  },

  syncFieldAria(
    el: HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement,
    announce = false,
  ): void {
    const supportsUserInvalid =
      typeof CSS !== 'undefined' &&
      typeof CSS.supports === 'function' &&
      CSS.supports('selector(:user-invalid)');
    let matchesNative = false;
    if (supportsUserInvalid) {
      try {
        matchesNative = el.matches(':user-invalid');
      } catch {
        matchesNative = false;
      }
    }
    const invalid = matchesNative || el.classList.contains('user-invalid-fallback');
    if (invalid) {
      if (announce && !announcedFields.has(el)) {
        FormValidationHelper.announceError(el);
        announcedFields.add(el);
      }
      el.setAttribute('aria-invalid', 'true');
      FormValidationHelper.linkError(el, true);
      flaggedFields.add(el);
    } else if (flaggedFields.has(el) || el.getAttribute('aria-invalid') !== 'true') {
      el.setAttribute('aria-invalid', 'false');
      FormValidationHelper.linkError(el, false);
      flaggedFields.delete(el);
      announcedFields.delete(el);
      if (announcedField === el) {
        window.clearTimeout(announceTimer);
        const announcer = document.getElementById('aria-announcer');
        if (announcer) announcer.textContent = '';
      }
    }
  },

  markFormFieldsInvalid(form: HTMLFormElement): boolean {
    const fields = Array.from(
      form.querySelectorAll<HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement>(
        'input, select, textarea',
      ),
    );
    let firstInvalid: HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement | null = null;
    for (const field of fields) {
      if (!field.checkValidity()) {
        field.classList.add('user-invalid-fallback');
        field.classList.remove('user-valid-fallback');
        announcedFields.add(field);
        FormValidationHelper.syncFieldAria(field, false);
        if (!firstInvalid) firstInvalid = field;
      } else {
        field.classList.remove('user-invalid-fallback');
        FormValidationHelper.syncFieldAria(field, false);
      }
    }
    if (firstInvalid) {
      firstInvalid.focus();
      return false;
    }
    return true;
  },

  setCustomFieldInvalid(el: HTMLInputElement | null, invalid: boolean): void {
    if (!el) return;
    if (invalid) {
      el.classList.add('user-invalid-fallback');
      el.classList.remove('user-valid-fallback');
      el.setAttribute('aria-invalid', 'true');
      FormValidationHelper.linkError(el, true);
      flaggedFields.add(el);
      FormValidationHelper.announceError(el);
    } else {
      el.classList.remove('user-invalid-fallback');
      FormValidationHelper.syncFieldAria(el, false);
    }
  },

  initGlobalListeners(): void {
    if (initialized || typeof document === 'undefined') return;
    initialized = true;

    document.addEventListener(
      'blur',
      (e) => {
        const target = e.target as HTMLElement | null;
        if (!target || !target.matches?.('input, select, textarea')) return;
        const field = target as HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement;
        if (field.value && !field.validity.valid) {
          field.classList.add('user-invalid-fallback');
          field.classList.remove('user-valid-fallback');
        } else if (field.validity.valid && field.value) {
          field.classList.remove('user-invalid-fallback');
          field.classList.add('user-valid-fallback');
        }
        FormValidationHelper.syncFieldAria(field, true);
      },
      true,
    );

    document.addEventListener('input', (e) => {
      const target = e.target as HTMLElement | null;
      if (!target || !target.matches?.('input, select, textarea')) return;
      const field = target as HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement;
      if (field.classList.contains('user-invalid-fallback') && field.validity.valid) {
        field.classList.remove('user-invalid-fallback');
      }
      if (field.hasAttribute('aria-invalid')) {
        FormValidationHelper.syncFieldAria(field, false);
      }
    });

    document.addEventListener(
      'change',
      (e) => {
        const target = e.target as HTMLElement | null;
        if (!target || !target.matches?.('input, select, textarea')) return;
        FormValidationHelper.syncFieldAria(
          target as HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement,
          true,
        );
      },
      true,
    );

    document.addEventListener(
      'invalid',
      (e) => {
        const target = e.target as HTMLElement | null;
        if (!target || !target.matches?.('input, select, textarea')) return;
        const field = target as HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement;
        field.classList.add('user-invalid-fallback');
        announcedFields.add(field);
        FormValidationHelper.syncFieldAria(field, false);
      },
      true,
    );

    document.addEventListener(
      'reset',
      (e) => {
        const form = e.target as HTMLFormElement | null;
        if (!form?.elements) return;
        window.setTimeout(() => {
          Array.from(form.elements).forEach((el) => {
            if (el.matches?.('input, select, textarea')) {
              const field = el as HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement;
              field.classList.remove('user-invalid-fallback', 'user-valid-fallback');
              FormValidationHelper.syncFieldAria(field, false);
            }
          });
        });
      },
      true,
    );
  },
};
