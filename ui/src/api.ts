import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { open } from '@tauri-apps/plugin-dialog';
import type {
  AppSettings,
  BrowserExtensionStatus,
  DownloadItemView,
  NewDownloadRequest,
  StoreSnapshot,
  ToolsStatus,
} from './types';

export const api = {
  getSnapshot: () => invoke<StoreSnapshot>('get_snapshot'),
  addDownload: (req: NewDownloadRequest) => invoke<DownloadItemView>('add_download', { req }),
  pauseDownload: (id: string) => invoke<void>('pause_download', { id }),
  resumeDownload: (id: string) => invoke<void>('resume_download', { id }),
  cancelDownload: (id: string) => invoke<void>('cancel_download', { id }),
  removeDownload: (id: string, deleteFile = false) =>
    invoke<void>('remove_download', { id, deleteFile }),
  clearCompleted: () => invoke<void>('clear_completed'),
  pauseAll: () => invoke<void>('pause_all'),
  resumeAll: () => invoke<void>('resume_all'),
  getSettings: () => invoke<AppSettings>('get_settings'),
  updateSettings: (settings: AppSettings) => invoke<AppSettings>('update_settings', { settings }),
  getToolsStatus: () => invoke<ToolsStatus>('get_tools_status'),
  updateYtDlp: () => invoke<string>('update_ytdlp_cmd'),
  getBrowsersStatus: () => invoke<BrowserExtensionStatus[]>('get_browsers_status'),
  prepareBrowserExtension: (browserId: string) =>
    invoke<string>('prepare_browser_extension', { browserId }),
  openBrowserExtensionsPage: (browserId: string) =>
    invoke<void>('open_browser_extensions_page', { browserId }),
  openExtensionFolder: (browserId: string) =>
    invoke<void>('open_extension_folder', { browserId }),
  openFile: (path: string) => invoke<void>('open_file', { path }),
  revealInExplorer: (path: string) => invoke<void>('reveal_in_explorer', { path }),
  openDetailWindow: (id: string, title?: string) =>
    invoke<void>('open_detail_window', { id, title }),
  closeWindow: () => invoke<void>('close_window'),
  parseClipboardUrls: (text: string) => invoke<string[]>('parse_clipboard_urls', { text }),
  isVideoPageUrl: (url: string) => invoke<boolean>('is_video_page_url', { url }),
  pickDirectory: async (defaultPath?: string): Promise<string | null> => {
    const selected = await open({ directory: true, multiple: false, defaultPath });
    return typeof selected === 'string' ? selected : null;
  },
  onDownloadsUpdated: (cb: (snap: StoreSnapshot) => void): Promise<UnlistenFn> =>
    listen<StoreSnapshot>('downloads-updated', (e) => cb(e.payload)),
  onClipboardUrls: (cb: (urls: string[]) => void): Promise<UnlistenFn> =>
    listen<string[]>('clipboard-urls', (e) => cb(e.payload)),
  onOpenAddModal: (cb: () => void): Promise<UnlistenFn> =>
    listen('open-add-modal', () => cb()),
  onDownloadCompleted: (cb: (item: DownloadItemView) => void): Promise<UnlistenFn> =>
    listen<DownloadItemView>('download-completed', (e) => cb(e.payload)),
};
