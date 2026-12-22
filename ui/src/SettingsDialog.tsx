import { useEffect, useState } from 'react';
import { api } from './api';
import { Modal } from './Modal';

export function SettingsDialog({ onClose }: { onClose: () => void }) {
  const [folders, setFolders] = useState<string>();
  const [unrestricted, setUnrestricted] = useState(false);
  const [error, setError] = useState('');
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    let active = true;
    api.settings().then((settings) => {
      if (!active) return;
      setFolders(settings.allowedFolders.join('\n'));
      setUnrestricted(settings.allowHostFiles);
    }).catch((e) => { if (active) setError(e.message); });
    return () => { active = false; };
  }, []);

  async function save() {
    if (folders === undefined || saving) return;
    setSaving(true);
    setError('');
    try {
      await api.saveSettings(folders.split('\n').map((s) => s.trim()).filter(Boolean));
      onClose();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
      setSaving(false);
    }
  }

  return (
    <Modal title="Settings" buttons={[
      ...(folders === undefined ? [] : [{ label: saving ? 'Saving…' : 'Save', kind: 'primary' as const, onClick: save }]),
      { label: 'Cancel', onClick: () => { if (!saving) onClose(); } },
    ]}>
      {folders !== undefined ? <>
        <label htmlFor="allowed-folders"><strong>Folders scenarios may use</strong></label>
        <p>Scenarios can already use their output folder, the Data folder and the folder of the saved scenario.</p>
        <p>Add one existing folder per line using an absolute path or <code>~/</code>. This grants read and write access to all files inside, across every Weave workspace for this user on the host computer.</p>
        <textarea id="allowed-folders" rows={5} spellCheck={false} disabled={saving}
          value={folders} onChange={(e) => setFolders(e.target.value)} placeholder="~/Documents/Weave exports" />
        {unrestricted && <p className="error">This instance has unrestricted host file access. Restart without --allow-host-files or WEAVE_ALLOW_HOST_FILES to enforce these limits.</p>}
      </> : !error && 'Loading settings…'}
      {error && <div className="error" role="alert">{error}</div>}
    </Modal>
  );
}
