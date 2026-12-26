export type DownloadKind = 'file' | 'video';

export type DownloadState =
  | 'queued'
  | 'probing'
  | 'downloading'
  | 'paused'
  | 'completed'
  | 'failed'
  | 'cancelled';

export type FileCategory =
  | 'image'
  | 'music'
  | 'video'
  | 'apps'
  | 'document'
  | 'compressed'
  | 'other';

export interface SegmentInfo {
  start: number;
  end: number;
  received: number;
}

export interface DownloadItemView {
  id: string;
  url: string;
  fileName: string;
  directory: string;
  kind: DownloadKind;
  category: FileCategory;
  state: DownloadState;
  totalBytes: number;
  receivedBytes: number;
  supportsRanges: boolean;
  segments: SegmentInfo[];
  errorMessage: string | null;
  createdAt: string;
  completedAt: string | null;
  finalPath: string | null;
  requestedSegments: number;
  sourceBrowser: string | null;
  speed: number;
  etaSeconds: number | null;
  progress: number;
  stage: string;
  log: string;
  lastHttpStatus: number | null;
}

export interface ServerStatusInfo {
  running: boolean;
  port: number;
  statusText: string;
  extensionConnections: Record<string, string>;
  extensionVersions: Record<string, string>;
}

export interface StoreSnapshot {
  items: DownloadItemView[];
  activeCount: number;
  totalSpeed: number;
  overallProgress: number | null;
  server: ServerStatusInfo;
}

export interface AppSettings {
  downloadDirectory: string;
  maxConcurrentDownloads: number;
  defaultSegments: number;
  serverPort: number;
  ytdlpPath: string;
  videoContainer: 'mp4' | 'webm' | 'mkv' | 'original';
  videoMaxHeight: number;
  videoFormat: string;
  autoStart: boolean;
  notifyOnComplete: boolean;
  showDetailOnStart: boolean;
  autoCloseDetail: boolean;
  watchClipboard: boolean;
  captureGroupIds: string[];
  customExtensions: string;
  organizeByCategory: boolean;
  startMinimizedToTray: boolean;
  closeToTray: boolean;
  launchAtLogin: boolean;
  browserOnlySites: string[];
  language: 'system' | 'en' | 'tr';
}

export interface ToolsStatus {
  ytdlpPath: string | null;
  ytdlpVersion: string | null;
  ffmpegPath: string | null;
  denoPath: string | null;
}

export interface BrowserExtensionStatus {
  id: string;
  name: string;
  installed: boolean;
  connected: boolean;
  lastSeen: string | null;
  extensionVersion: string | null;
  filesPrepared: boolean;
  pluginFolder: string;
  extensionsUrl: string;
  isFirefox: boolean;
}

export interface NewDownloadRequest {
  url: string;
  fileName?: string;
  directory?: string;
  kind: DownloadKind;
  segments?: number;
}
