import { formatBytes, formatEta, formatPercent, formatShortDate, formatSpeed } from '../format';
import { stateLabel, type Dict } from '../i18n';
import type { DownloadItemView } from '../types';

export type SortKey = 'name' | 'size' | 'progress' | 'speed' | 'state' | 'date';

interface Props {
  items: DownloadItemView[];
  selectedId: string | null;
  sortKey: SortKey;
  sortAsc: boolean;
  onSort: (key: SortKey) => void;
  onSelect: (id: string) => void;
  onDoubleClick: (item: DownloadItemView) => void;
  onPause: (id: string) => void;
  onResume: (id: string) => void;
  onRemove: (id: string) => void;
  onOpenFile: (path: string) => void;
  onReveal: (path: string) => void;
  dict: Dict;
}

function fileIcon(item: DownloadItemView): string {
  if (item.kind === 'video') return '🎬';
  switch (item.category) {
    case 'compressed': return '🗜';
    case 'apps': return '📦';
    case 'video': return '🎞';
    case 'music': return '🎵';
    case 'document': return '📄';
    case 'image': return '🖼';
    default: return '📁';
  }
}

export function DownloadTable({
  items,
  selectedId,
  sortKey,
  sortAsc,
  onSort,
  onSelect,
  onDoubleClick,
  onPause,
  onResume,
  onRemove,
  onOpenFile,
  onReveal,
  dict,
}: Props) {
  const sortArrow = (k: SortKey) => (sortKey === k ? (sortAsc ? ' ▲' : ' ▼') : '');

  if (items.length === 0) {
    return (
      <div className="empty-state">
        <div className="empty-icon">↓</div>
        <div className="empty-title">{dict.emptyTitle}</div>
        <div className="empty-hint">{dict.emptyHint}</div>
      </div>
    );
  }

  return (
    <div className="table-wrap">
      <table className="dl-table">
        <thead>
          <tr>
            <th onClick={() => onSort('name')}>{dict.colName}{sortArrow('name')}</th>
            <th className="num" onClick={() => onSort('size')}>{dict.colSize}{sortArrow('size')}</th>
            <th className="col-prog" onClick={() => onSort('progress')}>{dict.colProgress}{sortArrow('progress')}</th>
            <th className="num" onClick={() => onSort('speed')}>{dict.colSpeed}{sortArrow('speed')}</th>
            <th className="num">{dict.colEta}</th>
            <th onClick={() => onSort('state')}>{dict.colState}{sortArrow('state')}</th>
            <th onClick={() => onSort('date')}>{dict.colDate}{sortArrow('date')}</th>
            <th className="col-actions" />
          </tr>
        </thead>
        <tbody>
          {items.map((item) => {
            const isActive = item.state === 'downloading' || item.state === 'probing';
            const canResume = item.state === 'paused' || item.state === 'failed' || item.state === 'cancelled';
            return (
              <tr
                key={item.id}
                className={selectedId === item.id ? 'selected' : ''}
                onClick={() => onSelect(item.id)}
                onDoubleClick={() => onDoubleClick(item)}
              >
                <td className="col-name" title={item.url}>
                  <span className="row-icon">{fileIcon(item)}</span>
                  <div className="row-name-box">
                    <div className="row-filename">{item.fileName}</div>
                    {item.errorMessage ? (
                      <div className="row-sub error">{item.errorMessage}</div>
                    ) : item.sourceBrowser ? (
                      <div className="row-sub">{item.sourceBrowser}</div>
                    ) : null}
                  </div>
                </td>
                <td className="num tabular">
                  {item.totalBytes > 0
                    ? item.state === 'completed'
                      ? formatBytes(item.totalBytes)
                      : `${formatBytes(item.receivedBytes)} / ${formatBytes(item.totalBytes)}`
                    : item.receivedBytes > 0
                      ? formatBytes(item.receivedBytes)
                      : '—'}
                </td>
                <td className="col-prog">
                  <div className="prog-cell">
                    <div className="prog-track">
                      <div
                        className={`prog-fill state-${item.state}`}
                        style={{ width: `${Math.max(0, Math.min(100, item.progress * 100))}%` }}
                      />
                    </div>
                    <span className="prog-pct tabular">{formatPercent(item.progress)}</span>
                  </div>
                </td>
                <td className="num tabular">{formatSpeed(item.speed)}</td>
                <td className="num tabular">{formatEta(item.etaSeconds)}</td>
                <td>
                  <span className={`badge state-${item.state}`}>
                    {stateLabel(item.state, dict)}
                  </span>
                </td>
                <td className="col-date">{formatShortDate(item.createdAt)}</td>
                <td className="col-actions" onClick={(e) => e.stopPropagation()}>
                  <div className="row-actions">
                    {isActive && (
                      <button className="icon-btn" title={dict.pause} onClick={() => onPause(item.id)}>⏸</button>
                    )}
                    {canResume && (
                      <button className="icon-btn" title={dict.resume} onClick={() => onResume(item.id)}>▶</button>
                    )}
                    {item.state === 'completed' && item.finalPath && (
                      <>
                        <button className="icon-btn" title={dict.openFile} onClick={() => onOpenFile(item.finalPath!)}>↗</button>
                        <button className="icon-btn" title={dict.showInFolder} onClick={() => onReveal(item.finalPath!)}>📂</button>
                      </>
                    )}
                    <button className="icon-btn danger" title={dict.remove} onClick={() => onRemove(item.id)}>✕</button>
                  </div>
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}
