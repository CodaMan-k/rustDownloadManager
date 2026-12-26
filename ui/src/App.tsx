import { useEffect, useMemo, useState } from 'react';
import { api } from './api';
import { AddDownloadModal } from './components/AddDownloadModal';
import { ClipboardPromptModal } from './components/ClipboardPromptModal';
import { DetailWindow } from './components/DetailWindow';
import { DownloadTable, type SortKey } from './components/DownloadTable';
import { ExtensionWizardModal } from './components/ExtensionWizardModal';
import { Sidebar, type FilterKey } from './components/Sidebar';
import { SettingsModal } from './components/SettingsModal';
import { formatSpeed } from './format';
import { getDict, resolveLang } from './i18n';
import type { AppSettings, DownloadItemView, DownloadKind, StoreSnapshot } from './types';

function getDetailIdFromHash(): string | null {
  const m = window.location.hash.match(/^#\/detail\/(.+)$/);
  return m ? decodeURIComponent(m[1]) : null;
}

export default function App() {
  const [detailId] = useState<string | null>(() => getDetailIdFromHash());
  if (detailId) {
    return <DetailWindow id={detailId} />;
  }
  return <MainWindow />;
}

function MainWindow() {
  const [snap, setSnap] = useState<StoreSnapshot | null>(null);
  const [settings, setSettings] = useState<AppSettings | null>(null);
  const [filter, setFilter] = useState<FilterKey>('all');
  const [search, setSearch] = useState('');
  const [sortKey, setSortKey] = useState<SortKey>('date');
  const [sortAsc, setSortAsc] = useState(false);
  const [selectedId, setSelectedId] = useState<string | null>(null);

  const [showAdd, setShowAdd] = useState(false);
  const [showSettings, setShowSettings] = useState(false);
  const [showWizard, setShowWizard] = useState(false);
  const [clipPrompt, setClipPrompt] = useState<{ urls: string[]; preferVideo: boolean } | null>(null);

  const dict = getDict(resolveLang(settings?.language ?? 'system'));

  useEffect(() => {
    let unSnap: (() => void) | undefined;
    let unClip: (() => void) | undefined;
    let unAdd: (() => void) | undefined;

    api.getSnapshot().then(setSnap).catch(() => {});
    api.getSettings().then(setSettings).catch(() => {});

    api.onDownloadsUpdated((s) => setSnap(s)).then((fn) => { unSnap = fn; });
    api.onOpenAddModal(() => setShowAdd(true)).then((fn) => { unAdd = fn; });
    api.onClipboardUrls(async (urls) => {
      if (urls.length === 0) return;
      const flags = await Promise.all(urls.map((u) => api.isVideoPageUrl(u)));
      setClipPrompt({ urls, preferVideo: flags.every(Boolean) });
    }).then((fn) => { unClip = fn; });

    const handlePaste = async (e: ClipboardEvent) => {
      const target = e.target as HTMLElement | null;
      if (target && (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA')) return;
      const text = e.clipboardData?.getData('text/plain') ?? '';
      if (!text.trim()) return;
      const urls = await api.parseClipboardUrls(text);
      if (urls.length > 0) {
        const flags = await Promise.all(urls.map((u) => api.isVideoPageUrl(u)));
        setClipPrompt({ urls, preferVideo: flags.every(Boolean) });
      }
    };
    window.addEventListener('paste', handlePaste);

    return () => {
      unSnap?.();
      unClip?.();
      unAdd?.();
      window.removeEventListener('paste', handlePaste);
    };
  }, []);

  const items = snap?.items ?? [];

  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    const list = items.filter((item) => {
      if (filter === 'active') {
        if (!['downloading', 'probing', 'queued'].includes(item.state)) return false;
      } else if (filter === 'completed') {
        if (item.state !== 'completed') return false;
      } else if (filter !== 'all') {
        if (item.category !== filter) return false;
      }
      if (q && !item.fileName.toLowerCase().includes(q) && !item.url.toLowerCase().includes(q)) {
        return false;
      }
      return true;
    });

    const dir = sortAsc ? 1 : -1;
    list.sort((a, b) => {
      switch (sortKey) {
        case 'name': return a.fileName.localeCompare(b.fileName) * dir;
        case 'size': return (a.totalBytes - b.totalBytes) * dir;
        case 'progress': return (a.progress - b.progress) * dir;
        case 'speed': return (a.speed - b.speed) * dir;
        case 'state': return a.state.localeCompare(b.state) * dir;
        case 'date':
        default: return a.createdAt.localeCompare(b.createdAt) * dir;
      }
    });
    return list;
  }, [items, filter, search, sortKey, sortAsc]);

  const handleSort = (key: SortKey) => {
    if (sortKey === key) setSortAsc((v) => !v);
    else {
      setSortKey(key);
      setSortAsc(key === 'name');
    }
  };

  const handleAddSubmit = async (
    urls: string[],
    kind: DownloadKind,
    fileName: string,
    dir: string,
    segments: number
  ) => {
    for (const url of urls) {
      await api.addDownload({
        url,
        kind,
        fileName: fileName || undefined,
        directory: dir || undefined,
        segments: kind === 'file' ? segments : undefined,
      });
    }
  };

  const handleDoubleClick = (item: DownloadItemView) => {
    if (item.state === 'completed' && item.finalPath) {
      api.openFile(item.finalPath);
    } else {
      api.openDetailWindow(item.id, item.fileName);
    }
  };

  const handleSaveSettings = async (next: AppSettings) => {
    const saved = await api.updateSettings(next);
    setSettings(saved);
  };

  return (
    <div className="app-shell">
      <Sidebar active={filter} onSelect={setFilter} items={items} dict={dict} />

      <div className="main-area">
        <header className="toolbar">
          <div className="toolbar-left">
            <button className="btn primary" onClick={() => setShowAdd(true)}>
              ＋ {dict.addUrl}
            </button>
            <button className="btn" onClick={() => api.pauseAll()}>
              ⏸ {dict.pauseAll}
            </button>
            <button className="btn" onClick={() => api.resumeAll()}>
              ▶ {dict.resumeAll}
            </button>
            <button className="btn" onClick={() => api.clearCompleted()}>
              🧹 {dict.clearDone}
            </button>
          </div>
          <div className="toolbar-right">
            <input
              type="search"
              className="search-input"
              placeholder={dict.searchPlaceholder}
              value={search}
              onChange={(e) => setSearch(e.target.value)}
            />
            <button className="btn" onClick={() => setShowWizard(true)} title={dict.extensions}>
              🧩
            </button>
            <button className="btn" onClick={() => setShowSettings(true)} title={dict.settings}>
              ⚙
            </button>
          </div>
        </header>

        <main className="content-area">
          <DownloadTable
            items={filtered}
            selectedId={selectedId}
            sortKey={sortKey}
            sortAsc={sortAsc}
            onSort={handleSort}
            onSelect={setSelectedId}
            onDoubleClick={handleDoubleClick}
            onPause={(id) => api.pauseDownload(id)}
            onResume={(id) => api.resumeDownload(id)}
            onRemove={(id) => api.removeDownload(id, false)}
            onOpenFile={(p) => api.openFile(p)}
            onReveal={(p) => api.revealInExplorer(p)}
            dict={dict}
          />
        </main>

        <footer className="status-bar">
          <div className="status-left">
            <span className={`dot ${snap?.server.running ? 'ok' : 'err'}`} />
            <span>
              {snap?.server.running
                ? `${dict.bridgeListening}: 127.0.0.1:${snap.server.port}`
                : dict.bridgeStopped}
            </span>
          </div>
          <div className="status-right tabular">
            {snap && snap.activeCount > 0 && (
              <span>{snap.activeCount} {dict.active.toLowerCase()} · {formatSpeed(snap.totalSpeed)}</span>
            )}
          </div>
        </footer>
      </div>

      {showAdd && settings && (
        <AddDownloadModal
          defaultDir={settings.downloadDirectory}
          defaultSegments={settings.defaultSegments}
          dict={dict}
          onClose={() => setShowAdd(false)}
          onSubmit={handleAddSubmit}
        />
      )}

      {showSettings && settings && (
        <SettingsModal
          settings={settings}
          dict={dict}
          onClose={() => setShowSettings(false)}
          onSave={handleSaveSettings}
          onOpenWizard={() => {
            setShowSettings(false);
            setShowWizard(true);
          }}
        />
      )}

      {showWizard && (
        <ExtensionWizardModal dict={dict} onClose={() => setShowWizard(false)} />
      )}

      {clipPrompt && (
        <ClipboardPromptModal
          urls={clipPrompt.urls}
          preferVideo={clipPrompt.preferVideo}
          dict={dict}
          onChoose={async (kind) => {
            const urls = clipPrompt.urls;
            setClipPrompt(null);
            for (const url of urls) {
              await api.addDownload({ url, kind });
            }
          }}
          onIgnore={() => setClipPrompt(null)}
          onStopWatching={async () => {
            if (settings) {
              const saved = await api.updateSettings({ ...settings, watchClipboard: false });
              setSettings(saved);
            }
          }}
        />
      )}
    </div>
  );
}
