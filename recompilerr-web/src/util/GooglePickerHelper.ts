import type { CloudFileEntry } from '../data/model/CloudFileEntry';
import type { CloudPickerSession } from '../data/model/CloudPickerSession';

const GOOGLE_API_SCRIPT_URL = 'https://apis.google.com/js/api.js';

interface GooglePickerDocument {
  id?: string;
  name?: string;
  mimeType?: string;
  sizeBytes?: number;
  lastEditedUtc?: number;
}

interface GooglePickerResponse {
  action?: string;
  docs?: GooglePickerDocument[];
}

interface GooglePickerBuilder {
  addView(view: unknown): GooglePickerBuilder;
  setOAuthToken(token: string): GooglePickerBuilder;
  setDeveloperKey(key: string): GooglePickerBuilder;
  setAppId(appId: string): GooglePickerBuilder;
  setOrigin(origin: string): GooglePickerBuilder;
  setCallback(cb: (data: GooglePickerResponse) => void): GooglePickerBuilder;
  build(): { setVisible(visible: boolean): void };
}

interface GoogleDocsView {
  setIncludeFolders(include: boolean): GoogleDocsView;
  setSelectFolderEnabled(enabled: boolean): GoogleDocsView;
  setMimeTypes(mimeTypes: string): GoogleDocsView;
}

interface GooglePickerNamespace {
  Action: { PICKED: string; CANCEL: string };
  ViewId: { DOCS: string };
  DocsView: new (viewId?: string) => GoogleDocsView;
  PickerBuilder: new () => GooglePickerBuilder;
}

interface WindowWithGooglePicker extends Window {
  gapi?: {
    load(name: string, options: { callback: () => void; onerror?: () => void }): void;
  };
  google?: {
    picker?: GooglePickerNamespace;
  };
}

let pickerLoadPromise: Promise<GooglePickerNamespace> | null = null;
let customPickerOpener: ((session: CloudPickerSession) => Promise<CloudFileEntry | null>) | null =
  null;

function loadGooglePickerApi(): Promise<GooglePickerNamespace> {
  const win = window as WindowWithGooglePicker;
  if (win.google?.picker) {
    return Promise.resolve(win.google.picker);
  }
  if (pickerLoadPromise) return pickerLoadPromise;

  pickerLoadPromise = new Promise<GooglePickerNamespace>((resolve, reject) => {
    const loadModule = () => {
      if (!win.gapi?.load) {
        pickerLoadPromise = null;
        reject(new Error('Google API script did not initialize gapi.'));
        return;
      }
      win.gapi.load('picker', {
        callback: () => {
          if (win.google?.picker) {
            resolve(win.google.picker);
          } else {
            pickerLoadPromise = null;
            reject(new Error('Google Picker library failed to load.'));
          }
        },
        onerror: () => {
          pickerLoadPromise = null;
          reject(new Error('Google Picker library failed to load.'));
        },
      });
    };

    if (win.gapi?.load) {
      loadModule();
      return;
    }

    const existing = document.querySelector<HTMLScriptElement>(
      `script[src="${GOOGLE_API_SCRIPT_URL}"]`,
    );
    if (existing) {
      existing.addEventListener('load', loadModule, { once: true });
      existing.addEventListener(
        'error',
        () => {
          pickerLoadPromise = null;
          reject(new Error('Unable to load Google Picker script.'));
        },
        { once: true },
      );
      return;
    }

    const script = document.createElement('script');
    script.src = GOOGLE_API_SCRIPT_URL;
    script.async = true;
    script.defer = true;
    script.onload = loadModule;
    script.onerror = () => {
      pickerLoadPromise = null;
      reject(new Error('Unable to load Google Picker script.'));
    };
    document.head.appendChild(script);
  });

  return pickerLoadPromise;
}

export const GooglePickerHelper = {
  /** Test seam to replace the Google Picker modal without mocking network requests. */
  setOpenerForTests(
    opener: ((session: CloudPickerSession) => Promise<CloudFileEntry | null>) | null,
  ): void {
    customPickerOpener = opener;
  },

  async pickRomFile(session: CloudPickerSession): Promise<CloudFileEntry | null> {
    if (customPickerOpener) {
      return customPickerOpener(session);
    }

    const picker = await loadGooglePickerApi();
    return new Promise<CloudFileEntry | null>((resolve) => {
      const view = new picker.DocsView(picker.ViewId.DOCS)
        .setIncludeFolders(true)
        .setSelectFolderEnabled(false)
        .setMimeTypes('application/zip,application/x-zip-compressed,application/octet-stream');

      let builder = new picker.PickerBuilder()
        .addView(view)
        .setOAuthToken(session.access_token)
        .setDeveloperKey(session.api_key)
        .setOrigin(window.location.origin)
        .setCallback((data) => {
          if (data.action === picker.Action.PICKED) {
            const doc = data.docs?.[0];
            if (doc?.id && doc?.name) {
              resolve({
                id: doc.id,
                name: doc.name,
                is_folder: false,
                size_bytes: Number(doc.sizeBytes) || 0,
                mime_type: doc.mimeType || 'application/zip',
                modified_at: doc.lastEditedUtc ? new Date(doc.lastEditedUtc).toISOString() : null,
              });
              return;
            }
            resolve(null);
          } else if (data.action === picker.Action.CANCEL) {
            resolve(null);
          }
        });

      if (session.app_id) {
        builder = builder.setAppId(session.app_id);
      }
      builder.build().setVisible(true);
    });
  },
};
