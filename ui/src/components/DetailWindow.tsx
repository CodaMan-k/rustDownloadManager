import { useEffect, useState } from 'react';
import { api } from '../api';
import { formatBytes, formatEta, formatPercent, formatSpeed } from '../format';
import { getDict, resolveLang, stateLabel } from '../i18n';
import type { AppSettings, DownloadItemView } from '../types';

interface Props {
  id: string;
}

export function DetailWindow({ id }: Props) {
  const [item, setItem] = useState<DownloadItemView | null>(null);
  const [settings, setSettings] = useState<AppSettings | null>(null);
  const [showLog, setShowLog] = useState(false);

  const dict = getDict(resolveLang(settings?.language ?? 'system'));

  useEffect(() => {
    let unlistenSnap: (() => void) | undefined;
    let unlistenDone: (() => void) | undefined;

    api.getSettings().then(setSettings).catch(() => {});
    api.getSnapshot().then((snap) => {
      const found = snap.items.find((x) => x.id === id) ?? null;
      setItem(found);
      if (found?.kind === 'video') setShowLog(true);
    });

    api.onDownloadsUpdated((snap) => {
      const found = snap.items.find((x) => x.id === id);
      if (found) setItem(found);
    }).then((fn) => { unlistenSnap = fn; });

    api.onDownloadCompleted((completed) => {
      if (completed.id === id) {
        api.getSettings().then((s) => {
          if (s.autoCloseDetail) {
            api.closeWindow();
          }
        });
      }
    }).then((fn) => { unlistenDone = fn; });

    return () => {
      unlistenSnap?.();
      unlistenDone?.();
    };
  }, [id]);

  const toggleAutoClose = async (checked: boolean) => {
    if (!settings) return;
    const next = { ...settings, autoCloseDetail: checked };
    setSettings(next);
    await api.updateSettings(next);
  };

  if (!item) {
    return (
      <div className="detail-shell">
        <div className="detail-loading">Loading…</div>
      </div>
    );
  }

  const isActive = item.state === 'downloading' || item.state === 'probing';
  const canResume = item.state === 'paused' || item.state === 'failed' || item.state === 'cancelled';

  return (
    <div className="detail-shell">
      <div className="detail-header">
        <div className="detail-title-row">
          <span className="detail-icon">{item.kind === 'video' ? '🎬' : '📥'}</span>
          <h1 className="detail-filename" title={item.fileName}>{item.fileName}</h1>
          <span className={`badge state-${item.state}`}>{stateLabel(item.state, dict)}</span>
        </div>
        <div className="detail-url" title={item.url}>{item.url}</div>
        {item.stage && <div className="detail-stage">{item.stage}</div>}
        {item.errorMessage && <div className="detail-error">{item.errorMessage}</div>}
      </div>

      <div className="detail-metrics">
        <div className="metric-card">
          <div className="metric-label">{dict.colProgress}</div>
          <div className="metric-val tabular">{formatPercent(item.progress)}</div>
        </div>
        <div className="metric-card">
          <div className="metric-label">{dict.colSize}</div>
          <div className="metric-val tabular">
            {item.totalBytes > 0
              ? `${formatBytes(item.receivedBytes)} / ${formatBytes(item.totalBytes)}`
              : formatBytes(item.receivedBytes)}
          </div>
        </div>
        <div className="metric-card">
          <div className="metric-label">{dict.colSpeed}</div>
          <div className="metric-val tabular">{formatSpeed(item.speed)}</div>
        </div>
        <div className="metric-card">
          <div className="metric-label">{dict.colEta}</div>
          <div className="metric-val tabular">{formatEta(item.etaSeconds)}</div>
        </div>
      </div>

      <div className="detail-progress-wrap">
        <div className="prog-track large">
          <div
            className={`prog-fill state-${item.state}`}
            style={{ width: `${Math.max(0, Math.min(100, item.progress * 100))}%` }}
          />
        </div>

        {item.segments.length > 0 && (
          <div className="segment-strip" title={`${item.segments.length} connections`}>
            {item.segments.map((seg, idx) => {
              const len = Math.max(1, seg.end - seg.start + 1);
              const pct = Math.min(100, (seg.received / len) * 100);
              return (
                <div key={idx} className="segment-cell">
                  <div className="segment-fill" style={{ width: `${pct}%` }} />
                </div>
              );
            })}
          </div>
        )}
      </div>

      {item.segments.length > 0 && (
        <div className="detail-table-wrap">
          <table className="seg-table">
            <thead>
              <tr>
                <th>{dict.segIndex}</th>
                <th>{dict.segRange}</th>
                <th className="num">{dict.segDownloaded}</th>
                <th className="num">%</th>
                <th>{dict.segStatus}</th>
              </tr>
            </thead>
            <tbody>
              {item.segments.map((seg, idx) => {
                const len = Math.max(1, seg.end - seg.start + 1);
                const pct = Math.min(100, (seg.received / len) * 100);
                const done = seg.received >= len;
                const status = done
                  ? dict.segDone
                  : seg.received > 0
                    ? dict.segReceiving
                    : dict.segWaiting;
                return (
                  <tr key={idx}>
                    <td className="tabular">{idx + 1}</td>
                    <td className="tabular mono">{formatBytes(seg.start)} – {formatBytes(seg.end)}</td>
                    <td className="num tabular">{formatBytes(seg.received)}</td>
                    <td className="num tabular">{pct.toFixed(0)}%</td>
                    <td>{status}</td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}

      {item.kind === 'video' && (
        <div className="detail-log-section">
          <button className="link-btn" onClick={() => setShowLog((v) => !v)}>
            {showLog ? '▾' : '▸'} {dict.detailLog}
          </button>
          {showLog && (
            <pre className="detail-log">{item.log || 'Waiting for yt-dlp output…'}</pre>
          )}
        </div>
      )}

      <div className="detail-footer">
        <label className="checkbox-inline">
          <input
            type="checkbox"
            checked={settings?.autoCloseDetail ?? false}
            onChange={(e) => toggleAutoClose(e.target.checked)}
          />
          <span>{dict.autoCloseComplete}</span>
        </label>

        <div className="detail-actions">
          {isActive && (
            <button className="btn" onClick={() => api.pauseDownload(item.id)}>{dict.pause}</button>
          )}
          {canResume && (
            <button className="btn primary" onClick={() => api.resumeDownload(item.id)}>{dict.resume}</button>
          )}
          {item.state !== 'completed' && item.state !== 'cancelled' && (
            <button className="btn danger" onClick={() => api.cancelDownload(item.id)}>{dict.cancel}</button>
          )}
          {item.state === 'completed' && item.finalPath && (
            <>
              <button className="btn primary" onClick={() => api.openFile(item.finalPath!)}>{dict.openFile}</button>
              <button className="btn" onClick={() => api.revealInExplorer(item.finalPath!)}>{dict.showInFolder}</button>
            </>
          )}
          <button className="btn" onClick={() => api.closeWindow()}>{dict.close}</button>
        </div>
      </div>
    </div>
  );
}
