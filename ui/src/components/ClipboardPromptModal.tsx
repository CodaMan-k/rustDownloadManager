import type { Dict } from '../i18n';
import type { DownloadKind } from '../types';

interface Props {
  urls: string[];
  preferVideo: boolean;
  dict: Dict;
  onChoose: (kind: DownloadKind) => void;
  onIgnore: () => void;
  onStopWatching: () => void;
}

export function ClipboardPromptModal({
  urls,
  preferVideo,
  dict,
  onChoose,
  onIgnore,
  onStopWatching,
}: Props) {
  return (
    <div className="modal-backdrop" onClick={onIgnore}>
      <div className="modal" onClick={(e) => e.stopPropagation()}>
        <div className="modal-header">
          <h2>{urls.length === 1 ? dict.clipboardTitleSingle : `${dict.clipboardTitleMulti} (${urls.length})`}</h2>
          <button className="icon-btn" onClick={onIgnore}>✕</button>
        </div>
        <div className="modal-body">
          <div className="clipboard-urls">
            {urls.slice(0, 8).map((u) => (
              <div key={u} className="clipboard-url-row" title={u}>{u}</div>
            ))}
            {urls.length > 8 && <div className="muted">… +{urls.length - 8}</div>}
          </div>
          <label className="checkbox-inline" style={{ marginTop: 8 }}>
            <input type="checkbox" onChange={(e) => { if (e.target.checked) onStopWatching(); }} />
            <span>{dict.stopWatching}</span>
          </label>
        </div>
        <div className="modal-footer">
          <button className="btn" onClick={onIgnore}>{dict.ignore}</button>
          <button
            className={`btn ${preferVideo ? '' : 'primary'}`}
            onClick={() => onChoose('file')}
          >
            {dict.downloadAsFile}
          </button>
          <button
            className={`btn ${preferVideo ? 'primary' : ''}`}
            onClick={() => onChoose('video')}
          >
            {dict.downloadAsVideo}
          </button>
        </div>
      </div>
    </div>
  );
}
