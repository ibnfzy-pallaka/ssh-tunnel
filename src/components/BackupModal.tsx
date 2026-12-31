import { useState } from "react";
import { restoreBackup } from "../lib/tauriApi";
import type { DashboardPayload } from "../types/ssh";

interface BackupModalProps {
  isOpen: boolean;
  backups: string[];
  configPath: string;
  onClose: () => void;
  onRestored: (dashboard: DashboardPayload) => void;
}

export function BackupModal({
  isOpen,
  backups,
  configPath,
  onClose,
  onRestored,
}: BackupModalProps) {
  const [confirmTarget, setConfirmTarget] = useState<string | null>(null);
  const [restoring, setRestoring] = useState(false);
  const [error, setError] = useState<string | null>(null);

  if (!isOpen) return null;

  async function handleRestore(backupName: string) {
    setRestoring(true);
    setError(null);
    try {
      const updated = await restoreBackup(backupName);
      setConfirmTarget(null);
      onRestored(updated);
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setRestoring(false);
    }
  }

  return (
    <div className="modal-backdrop" role="dialog" aria-modal="true" aria-label="Config Backups">
      <div className="modal modal-md">
        <div className="modal-header">
          <div>
            <h2>SSH Config Backups</h2>
            <p className="modal-subtitle mono">{configPath}</p>
          </div>
          <button
            type="button"
            className="btn btn-ghost btn-sm"
            onClick={onClose}
            disabled={restoring}
          >
            Close
          </button>
        </div>

        <div className="modal-body">
          <p className="helper-text">
            Restoring a backup will stop all active tunnels and replace your current{" "}
            <span className="mono">~/.ssh/config</span> with the selected snapshot.
          </p>

          {error && <div className="alert-banner alert-error">{error}</div>}

          {backups.length === 0 ? (
            <div className="empty-state-box">
              No backups found yet. Backups are created automatically whenever you save or
              delete a host.
            </div>
          ) : (
            <ul className="backup-list">
              {backups.map((name) => {
                const isConfirming = confirmTarget === name;
                return (
                  <li key={name} className="backup-item">
                    <span className="mono backup-name">{name}</span>
                    <div className="backup-actions">
                      {isConfirming ? (
                        <>
                          <span className="confirm-prompt">Restore this backup?</span>
                          <button
                            type="button"
                            className="btn btn-danger btn-xs"
                            disabled={restoring}
                            onClick={() => void handleRestore(name)}
                          >
                            {restoring ? "Restoring..." : "Confirm Restore"}
                          </button>
                          <button
                            type="button"
                            className="btn btn-ghost btn-xs"
                            disabled={restoring}
                            onClick={() => setConfirmTarget(null)}
                          >
                            Cancel
                          </button>
                        </>
                      ) : (
                        <button
                          type="button"
                          className="btn btn-secondary btn-xs"
                          disabled={restoring}
                          onClick={() => setConfirmTarget(name)}
                        >
                          Restore
                        </button>
                      )}
                    </div>
                  </li>
                );
              })}
            </ul>
          )}
        </div>
      </div>
    </div>
  );
}
