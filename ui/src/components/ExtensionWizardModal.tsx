import { useEffect, useState } from 'react';
import { api } from '../api';
import type { Dict } from '../i18n';
import type { BrowserExtensionStatus } from '../types';

interface Props {
  dict: Dict;
  onClose: () => void;
}

export function ExtensionWizardModal({ dict, onClose }: Props) {
  const [browsers, setBrowsers] = useState<BrowserExtensionStatus[]>([]);
  const [statusMsg, setStatusMsg] = useState('');

  const refresh = () => {
    api.getBrowsersStatus().then(setBrowsers).catch(() => {});
  };

  useEffect(() => {
    refresh();
    const timer = setInterval(refresh, 3000);
    return () => clearInterval(timer);
  }, []);

  const handlePrepare = async (b: BrowserExtensionStatus) => {
    try {
      const path = await api.prepareBrowserExtension(b.id);
      setStatusMsg(`${b.name}: ${path}`);
      refresh();
    } catch (e) {
      setStatusMsg(String(e));
    }
  };

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div className="modal modal-lg" onClick={(e) => e.stopPropagation()}>
        <div className="modal-header">
          <div>
            <h2>{dict.wizardTitle}</h2>
            <div className="modal-subtitle">{dict.wizardSubtitle}</div>
          </div>
          <button className="icon-btn" onClick={onClose}>✕</button>
        </div>

        <div className="modal-body">
          <div className="wizard-list">
            {browsers.map((b) => (
              <div key={b.id} className="wizard-card">
                <div className="wizard-card-top">
                  <div>
                    <div className="wizard-name">{b.name}</div>
                    <div className="wizard-meta">
                      <span className={`pill ${b.installed ? 'ok' : ''}`}>
                        {b.installed ? dict.installed : dict.notDetected}
                      </span>
                      <span className={`pill ${b.connected ? 'ok' : ''}`}>
                        {b.connected
                          ? `${dict.connected}${b.extensionVersion ? ` v${b.extensionVersion}` : ''}`
                          : dict.notConnected}
                      </span>
                    </div>
                  </div>
                  <div className="wizard-btns">
                    <button className="btn primary" onClick={() => handlePrepare(b)}>
                      {dict.prepareFiles}
                    </button>
                    {b.installed && (
                      <button className="btn" onClick={() => api.openBrowserExtensionsPage(b.id)}>
                        {dict.openExtPage}
                      </button>
                    )}
                    {b.filesPrepared && (
                      <button className="btn" onClick={() => api.openExtensionFolder(b.id)}>
                        {dict.showFolder}
                      </button>
                    )}
                  </div>
                </div>
                <div className="wizard-steps">
                  {b.isFirefox ? dict.firefoxSteps : dict.chromiumSteps}
                </div>
              </div>
            ))}
          </div>
          {statusMsg && <div className="tool-msg">{statusMsg}</div>}
        </div>

        <div className="modal-footer">
          <button className="btn primary" onClick={onClose}>{dict.close}</button>
        </div>
      </div>
    </div>
  );
}
