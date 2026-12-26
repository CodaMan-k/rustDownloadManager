import { useEffect, useState } from 'react';
import { api } from '../api';
import { categoryLabel, type Dict } from '../i18n';
import type { AppSettings, ToolsStatus } from '../types';

interface Props {
  settings: AppSettings;
  dict: Dict;
  onClose: () => void;
  onSave: (next: AppSettings) => Promise<void>;
  onOpenWizard: () => void;
}

type Tab = 'general' | 'video' | 'capture' | 'browser';

const CAPTURE_GROUPS = [
  { id: 'compressed', cat: 'compressed', exts: 'zip, rar, 7z, tar, gz, iso…' },
  { id: 'apps', cat: 'apps', exts: 'exe, msi, dmg, pkg, apk, deb…' },
  { id: 'video', cat: 'video', exts: 'mp4, mkv, webm, mov, avi, m3u8…' },
  { id: 'music', cat: 'music', exts: 'mp3, m4a, flac, wav, ogg, opus…' },
  { id: 'document', cat: 'document', exts: 'pdf, epub, docx, xlsx, pptx…' },
  { id: 'image', cat: 'image', exts: 'jpg, png, gif, webp, psd, svg…' },
];

export function SettingsModal({ settings, dict, onClose, onSave, onOpenWizard }: Props) {
  const [tab, setTab] = useState<Tab>('general');
  const [draft, setDraft] = useState<AppSettings>({ ...settings });
  const [sitesText, setSitesText] = useState(settings.browserOnlySites.join('\n'));
  const [tools, setTools] = useState<ToolsStatus | null>(null);
  const [updatingYt, setUpdatingYt] = useState(false);
  const [toolMsg, setToolMsg] = useState('');
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    api.getToolsStatus().then(setTools).catch(() => {});
  }, []);

  const toggleGroup = (id: string) => {
    setDraft((prev) => {
      const has = prev.captureGroupIds.includes(id);
      return {
        ...prev,
        captureGroupIds: has
          ? prev.captureGroupIds.filter((g) => g !== id)
          : [...prev.captureGroupIds, id],
      };
    });
  };

  const handleUpdateYtDlp = async () => {
    setUpdatingYt(true);
    setToolMsg('');
    try {
      const ver = await api.updateYtDlp();
      setToolMsg(`yt-dlp ${ver}`);
      const refreshed = await api.getToolsStatus();
      setTools(refreshed);
    } catch (e) {
      setToolMsg(String(e));
    } finally {
      setUpdatingYt(false);
    }
  };

  const handleSave = async () => {
    setSaving(true);
    try {
      const sites = sitesText
        .split(/\r?\n/)
        .map((s) => s.trim())
        .filter(Boolean);
      await onSave({ ...draft, browserOnlySites: sites });
      onClose();
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div className="modal modal-lg" onClick={(e) => e.stopPropagation()}>
        <div className="modal-header">
          <h2>{dict.settings}</h2>
          <button className="icon-btn" onClick={onClose}>✕</button>
        </div>

        <div className="tabs">
          <button className={tab === 'general' ? 'active' : ''} onClick={() => setTab('general')}>{dict.tabGeneral}</button>
          <button className={tab === 'video' ? 'active' : ''} onClick={() => setTab('video')}>{dict.tabVideo}</button>
          <button className={tab === 'capture' ? 'active' : ''} onClick={() => setTab('capture')}>{dict.tabCapture}</button>
          <button className={tab === 'browser' ? 'active' : ''} onClick={() => setTab('browser')}>{dict.tabBrowser}</button>
        </div>

        <div className="modal-body settings-body">
          {tab === 'general' && (
            <>
              <label className="field">
                <span>{dict.downloadDir}</span>
                <div className="input-row">
                  <input
                    type="text"
                    value={draft.downloadDirectory}
                    onChange={(e) => setDraft({ ...draft, downloadDirectory: e.target.value })}
                  />
                  <button
                    type="button"
                    className="btn"
                    onClick={async () => {
                      const picked = await api.pickDirectory(draft.downloadDirectory);
                      if (picked) setDraft({ ...draft, downloadDirectory: picked });
                    }}
                  >
                    {dict.browse}
                  </button>
                </div>
              </label>

              <div className="grid-2">
                <label className="field">
                  <span>{dict.maxConcurrent}: <strong>{draft.maxConcurrentDownloads}</strong></span>
                  <input
                    type="range"
                    min={1}
                    max={10}
                    value={draft.maxConcurrentDownloads}
                    onChange={(e) => setDraft({ ...draft, maxConcurrentDownloads: Number(e.target.value) })}
                  />
                </label>
                <label className="field">
                  <span>{dict.defaultSegments}: <strong>{draft.defaultSegments}</strong></span>
                  <input
                    type="range"
                    min={1}
                    max={16}
                    value={draft.defaultSegments}
                    onChange={(e) => setDraft({ ...draft, defaultSegments: Number(e.target.value) })}
                  />
                </label>
              </div>

              <label className="field">
                <span>{dict.language}</span>
                <select
                  value={draft.language}
                  onChange={(e) => setDraft({ ...draft, language: e.target.value as AppSettings['language'] })}
                >
                  <option value="system">{dict.langSystem}</option>
                  <option value="en">English</option>
                  <option value="tr">Türkçe</option>
                </select>
              </label>

              <div className="checkbox-grid">
                <label className="checkbox-inline">
                  <input type="checkbox" checked={draft.organizeByCategory} onChange={(e) => setDraft({ ...draft, organizeByCategory: e.target.checked })} />
                  <span>{dict.organizeByCategory}</span>
                </label>
                <label className="checkbox-inline">
                  <input type="checkbox" checked={draft.autoStart} onChange={(e) => setDraft({ ...draft, autoStart: e.target.checked })} />
                  <span>{dict.autoStart}</span>
                </label>
                <label className="checkbox-inline">
                  <input type="checkbox" checked={draft.showDetailOnStart} onChange={(e) => setDraft({ ...draft, showDetailOnStart: e.target.checked })} />
                  <span>{dict.showDetailOnStart}</span>
                </label>
                <label className="checkbox-inline">
                  <input type="checkbox" checked={draft.notifyOnComplete} onChange={(e) => setDraft({ ...draft, notifyOnComplete: e.target.checked })} />
                  <span>{dict.notifyOnComplete}</span>
                </label>
                <label className="checkbox-inline">
                  <input type="checkbox" checked={draft.watchClipboard} onChange={(e) => setDraft({ ...draft, watchClipboard: e.target.checked })} />
                  <span>{dict.watchClipboard}</span>
                </label>
                <label className="checkbox-inline">
                  <input type="checkbox" checked={draft.closeToTray} onChange={(e) => setDraft({ ...draft, closeToTray: e.target.checked })} />
                  <span>{dict.closeToTray}</span>
                </label>
                <label className="checkbox-inline">
                  <input type="checkbox" checked={draft.startMinimizedToTray} onChange={(e) => setDraft({ ...draft, startMinimizedToTray: e.target.checked })} />
                  <span>{dict.startMinimized}</span>
                </label>
                <label className="checkbox-inline">
                  <input type="checkbox" checked={draft.launchAtLogin} onChange={(e) => setDraft({ ...draft, launchAtLogin: e.target.checked })} />
                  <span>{dict.launchAtLogin}</span>
                </label>
              </div>
            </>
          )}

          {tab === 'video' && (
            <>
              <div className="tools-status-card">
                <div className="tool-row">
                  <span><strong>yt-dlp:</strong> {tools?.ytdlpPath ? `${dict.toolFound} (${tools.ytdlpVersion ?? '—'})` : dict.toolMissing}</span>
                  <button type="button" className="btn" disabled={updatingYt} onClick={handleUpdateYtDlp}>
                    {updatingYt ? dict.updating : dict.updateYtDlp}
                  </button>
                </div>
                <div className="tool-row">
                  <span><strong>ffmpeg:</strong> {tools?.ffmpegPath ? dict.toolFound : dict.toolMissing}</span>
                  <span className="muted"><strong>deno:</strong> {tools?.denoPath ? dict.toolFound : dict.toolMissing}</span>
                </div>
                {toolMsg && <div className="tool-msg">{toolMsg}</div>}
              </div>

              <div className="grid-2">
                <label className="field">
                  <span>{dict.videoContainer}</span>
                  <select
                    value={draft.videoContainer}
                    onChange={(e) => setDraft({ ...draft, videoContainer: e.target.value as AppSettings['videoContainer'] })}
                  >
                    <option value="mp4">MP4</option>
                    <option value="webm">WebM</option>
                    <option value="mkv">MKV</option>
                    <option value="original">Original</option>
                  </select>
                </label>
                <label className="field">
                  <span>{dict.videoQuality}</span>
                  <select
                    value={draft.videoMaxHeight}
                    onChange={(e) => setDraft({ ...draft, videoMaxHeight: Number(e.target.value) })}
                  >
                    <option value={0}>{dict.qualityBest}</option>
                    <option value={2160}>2160p (4K)</option>
                    <option value={1440}>1440p (2K)</option>
                    <option value={1080}>1080p (HD)</option>
                    <option value={720}>720p</option>
                    <option value={480}>480p</option>
                    <option value={-1}>{dict.qualityAudioM4a}</option>
                    <option value={-2}>{dict.qualityAudioMp3}</option>
                  </select>
                </label>
              </div>

              <label className="field">
                <span>{dict.customFormat}</span>
                <input
                  type="text"
                  value={draft.videoFormat}
                  onChange={(e) => setDraft({ ...draft, videoFormat: e.target.value })}
                  placeholder="bv*+ba/b"
                />
              </label>

              <label className="field">
                <span>{dict.ytdlpCustomPath}</span>
                <input
                  type="text"
                  value={draft.ytdlpPath}
                  onChange={(e) => setDraft({ ...draft, ytdlpPath: e.target.value })}
                  placeholder="auto"
                />
              </label>
            </>
          )}

          {tab === 'capture' && (
            <>
              <div className="capture-list">
                {CAPTURE_GROUPS.map((g) => (
                  <label key={g.id} className="capture-item">
                    <input
                      type="checkbox"
                      checked={draft.captureGroupIds.includes(g.id)}
                      onChange={() => toggleGroup(g.id)}
                    />
                    <div>
                      <div className="capture-name">{categoryLabel(g.cat, dict)}</div>
                      <div className="capture-exts">{g.exts}</div>
                    </div>
                  </label>
                ))}
              </div>
              <label className="field">
                <span>{dict.customExtLabel}</span>
                <input
                  type="text"
                  value={draft.customExtensions}
                  onChange={(e) => setDraft({ ...draft, customExtensions: e.target.value })}
                  placeholder="torrent, whl, pak"
                />
              </label>
            </>
          )}

          {tab === 'browser' && (
            <>
              <div className="input-row">
                <label className="field" style={{ flex: 1 }}>
                  <span>{dict.serverPort}</span>
                  <input
                    type="number"
                    min={1024}
                    max={65535}
                    value={draft.serverPort}
                    onChange={(e) => setDraft({ ...draft, serverPort: Number(e.target.value) })}
                  />
                </label>
                <button type="button" className="btn primary" style={{ alignSelf: 'flex-end' }} onClick={onOpenWizard}>
                  🧩 {dict.openWizard}
                </button>
              </div>

              <label className="field">
                <span>{dict.browserOnlySites}</span>
                <textarea
                  rows={5}
                  value={sitesText}
                  onChange={(e) => setSitesText(e.target.value)}
                  placeholder="wetransfer.com"
                />
              </label>
            </>
          )}
        </div>

        <div className="modal-footer">
          <button className="btn" onClick={onClose}>{dict.cancelBtn}</button>
          <button className="btn primary" disabled={saving} onClick={handleSave}>{dict.save}</button>
        </div>
      </div>
    </div>
  );
}
