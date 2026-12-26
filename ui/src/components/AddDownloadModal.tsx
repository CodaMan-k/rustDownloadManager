import { useState } from 'react';
import { api } from '../api';
import type { Dict } from '../i18n';
import type { DownloadKind } from '../types';

interface Props {
  defaultDir: string;
  defaultSegments: number;
  dict: Dict;
  onClose: () => void;
  onSubmit: (urls: string[], kind: DownloadKind, fileName: string, dir: string, segments: number) => Promise<void>;
}

export function AddDownloadModal({ defaultDir, defaultSegments, dict, onClose, onSubmit }: Props) {
  const [urlText, setUrlText] = useState('');
  const [kind, setKind] = useState<DownloadKind>('file');
  const [fileName, setFileName] = useState('');
  const [dir, setDir] = useState(defaultDir);
  const [segments, setSegments] = useState(defaultSegments);
  const [error, setError] = useState('');
  const [submitting, setSubmitting] = useState(false);

  const handleBrowse = async () => {
    const picked = await api.pickDirectory(dir);
    if (picked) setDir(picked);
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    const lines = urlText
      .split(/\r?\n/)
      .map((l) => l.trim())
      .filter((l) => l.length > 0);
    if (lines.length === 0) {
      setError('Enter at least one URL.');
      return;
    }
    setSubmitting(true);
    setError('');
    try {
      await onSubmit(lines, kind, lines.length === 1 ? fileName.trim() : '', dir, segments);
      onClose();
    } catch (err) {
      setError(String(err));
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div className="modal" onClick={(e) => e.stopPropagation()}>
        <div className="modal-header">
          <h2>{dict.addModalTitle}</h2>
          <button className="icon-btn" onClick={onClose}>✕</button>
        </div>
        <form onSubmit={handleSubmit} className="modal-body">
          <div className="segmented-toggle">
            <button
              type="button"
              className={kind === 'file' ? 'active' : ''}
              onClick={() => setKind('file')}
            >
              📥 {dict.kindFile}
            </button>
            <button
              type="button"
              className={kind === 'video' ? 'active' : ''}
              onClick={() => setKind('video')}
            >
              🎬 {dict.kindVideo}
            </button>
          </div>

          <label className="field">
            <span>{dict.urlsLabel}</span>
            <textarea
              rows={3}
              autoFocus
              value={urlText}
              onChange={(e) => setUrlText(e.target.value)}
              placeholder="https://example.com/file.zip"
            />
          </label>

          {kind === 'file' && (
            <label className="field">
              <span>{dict.fileNameOptional}</span>
              <input
                type="text"
                value={fileName}
                onChange={(e) => setFileName(e.target.value)}
                placeholder="auto-detect"
              />
            </label>
          )}

          <label className="field">
            <span>{dict.saveTo}</span>
            <div className="input-row">
              <input type="text" value={dir} onChange={(e) => setDir(e.target.value)} />
              <button type="button" className="btn" onClick={handleBrowse}>{dict.browse}</button>
            </div>
          </label>

          {kind === 'file' && (
            <label className="field">
              <span>{dict.connections}: <strong>{segments}</strong></span>
              <input
                type="range"
                min={1}
                max={16}
                value={segments}
                onChange={(e) => setSegments(Number(e.target.value))}
              />
            </label>
          )}

          {error && <div className="form-error">{error}</div>}

          <div className="modal-footer">
            <button type="button" className="btn" onClick={onClose}>{dict.cancelBtn}</button>
            <button type="submit" className="btn primary" disabled={submitting}>
              {dict.addBtn}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}
