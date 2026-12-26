import type { Dict } from '../i18n';
import type { DownloadItemView, FileCategory } from '../types';

export type FilterKey =
  | 'all'
  | 'active'
  | 'completed'
  | FileCategory;

interface Props {
  active: FilterKey;
  onSelect: (key: FilterKey) => void;
  items: DownloadItemView[];
  dict: Dict;
}

const CATEGORIES: { key: FileCategory; icon: string; label: (d: Dict) => string }[] = [
  { key: 'compressed', icon: '🗜', label: (d) => d.catCompressed },
  { key: 'apps', icon: '📦', label: (d) => d.catApps },
  { key: 'video', icon: '🎬', label: (d) => d.catVideo },
  { key: 'music', icon: '🎵', label: (d) => d.catMusic },
  { key: 'document', icon: '📄', label: (d) => d.catDocument },
  { key: 'image', icon: '🖼', label: (d) => d.catImage },
  { key: 'other', icon: '📁', label: (d) => d.catOther },
];

export function Sidebar({ active, onSelect, items, dict }: Props) {
  const countAll = items.length;
  const countActive = items.filter((i) => i.state === 'downloading' || i.state === 'probing' || i.state === 'queued').length;
  const countDone = items.filter((i) => i.state === 'completed').length;

  const countCat = (cat: FileCategory) => items.filter((i) => i.category === cat).length;

  return (
    <aside className="sidebar">
      <div className="sidebar-brand">
        <div className="brand-badge">↓</div>
        <div className="brand-text">
          <div className="brand-title">MC Download</div>
          <div className="brand-sub">Manager · Windows</div>
        </div>
      </div>

      <nav className="sidebar-nav">
        <button
          className={`nav-item ${active === 'all' ? 'active' : ''}`}
          onClick={() => onSelect('all')}
        >
          <span className="nav-icon">☰</span>
          <span className="nav-label">{dict.allDownloads}</span>
          <span className="nav-count">{countAll}</span>
        </button>
        <button
          className={`nav-item ${active === 'active' ? 'active' : ''}`}
          onClick={() => onSelect('active')}
        >
          <span className="nav-icon">⚡</span>
          <span className="nav-label">{dict.active}</span>
          {countActive > 0 && <span className="nav-count accent">{countActive}</span>}
        </button>
        <button
          className={`nav-item ${active === 'completed' ? 'active' : ''}`}
          onClick={() => onSelect('completed')}
        >
          <span className="nav-icon">✓</span>
          <span className="nav-label">{dict.completed}</span>
          <span className="nav-count">{countDone}</span>
        </button>

        <div className="nav-section">{dict.categories}</div>
        {CATEGORIES.map((c) => {
          const n = countCat(c.key);
          return (
            <button
              key={c.key}
              className={`nav-item ${active === c.key ? 'active' : ''}`}
              onClick={() => onSelect(c.key)}
            >
              <span className="nav-icon">{c.icon}</span>
              <span className="nav-label">{c.label(dict)}</span>
              {n > 0 && <span className="nav-count">{n}</span>}
            </button>
          );
        })}
      </nav>
    </aside>
  );
}
