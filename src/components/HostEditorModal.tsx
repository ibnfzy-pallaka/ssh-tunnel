import { useEffect, useState } from "react";
import {
  addSshKeyToAgent,
  previewHostDiff,
  saveHost,
} from "../lib/tauriApi";
import type {
  ConfigDiffPreview,
  DashboardPayload,
  ExtraDirective,
  ForwardKind,
  ForwardRule,
  HostDashboardItem,
  SaveHostPayload,
  SshKeyInfo,
} from "../types/ssh";
import { PortRecommender } from "./PortRecommender";

export type HostEditorMode = "create" | "edit" | "duplicate";

interface HostEditorModalProps {
  isOpen: boolean;
  mode: HostEditorMode;
  initialItem: HostDashboardItem | null;
  sshKeys: string[];
  sshKeyInfos?: SshKeyInfo[];
  expectedHash: string | null;
  existingGroups: string[];
  onClose: () => void;
  onSaved: (dashboard: DashboardPayload) => void;
}

interface ForwardDraft {
  kind: ForwardKind;
  bindAddress: string;
  localPort: string;
  remoteHost: string;
  remotePort: string;
}

function emptyForwardDraft(): ForwardDraft {
  return {
    kind: "local",
    bindAddress: "127.0.0.1",
    localPort: "",
    remoteHost: "127.0.0.1",
    remotePort: "",
  };
}

function toForwardDraft(rule: ForwardRule): ForwardDraft {
  return {
    kind: rule.kind,
    bindAddress: rule.bindAddress ?? "",
    localPort: String(rule.localPort),
    remoteHost: rule.remoteHost ?? "127.0.0.1",
    remotePort: rule.remotePort != null ? String(rule.remotePort) : "",
  };
}

export function HostEditorModal({
  isOpen,
  mode,
  initialItem,
  sshKeys,
  sshKeyInfos,
  expectedHash,
  existingGroups,
  onClose,
  onSaved,
}: HostEditorModalProps) {
  const [host, setHost] = useState("");
  const [hostName, setHostName] = useState("");
  const [user, setUser] = useState("");
  const [port, setPort] = useState("22");
  const [identityFile, setIdentityFile] = useState("");
  const [proxyJump, setProxyJump] = useState("");
  const [serverAliveInterval, setServerAliveInterval] = useState("30");
  const [serverAliveCountMax, setServerAliveCountMax] = useState("3");

  const [alias, setAlias] = useState("");
  const [group, setGroup] = useState("");
  const [favorite, setFavorite] = useState(false);
  const [autoReconnect, setAutoReconnect] = useState(false);
  const [notes, setNotes] = useState("");

  const [forwards, setForwards] = useState<ForwardDraft[]>([]);
  const [extraDirectives, setExtraDirectives] = useState<ExtraDirective[]>([]);
  const [activeSuggesterIdx, setActiveSuggesterIdx] = useState<number | null>(
    null,
  );

  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const [localKeyInfos, setLocalKeyInfos] = useState<SshKeyInfo[] | undefined>(
    sshKeyInfos,
  );
  const [addingKey, setAddingKey] = useState(false);

  const [previewingDiff, setPreviewingDiff] = useState(false);
  const [diffPreview, setDiffPreview] = useState<ConfigDiffPreview | null>(null);
  const [pendingPayload, setPendingPayload] = useState<SaveHostPayload | null>(
    null,
  );

  useEffect(() => {
    setLocalKeyInfos(sshKeyInfos);
  }, [sshKeyInfos]);

  useEffect(() => {
    if (!isOpen) return;
    setError(null);
    setActiveSuggesterIdx(null);
    setLocalKeyInfos(sshKeyInfos);
    setAddingKey(false);
    setPreviewingDiff(false);
    setDiffPreview(null);
    setPendingPayload(null);

    if (initialItem && (mode === "edit" || mode === "duplicate")) {
      const { entry, metadata } = initialItem;
      setHost(mode === "duplicate" ? `${entry.host}-copy` : entry.host);
      setHostName(entry.hostName ?? "");
      setUser(entry.user ?? "");
      setPort(entry.port != null ? String(entry.port) : "");
      setIdentityFile(entry.identityFile ?? "");
      setProxyJump(entry.proxyJump ?? "");
      setServerAliveInterval(
        entry.serverAliveInterval != null ? String(entry.serverAliveInterval) : "",
      );
      setServerAliveCountMax(
        entry.serverAliveCountMax != null ? String(entry.serverAliveCountMax) : "",
      );
      setForwards(entry.forwards.map(toForwardDraft));
      setExtraDirectives(entry.extraDirectives ?? []);

      setAlias(
        mode === "duplicate" && metadata.alias
          ? `${metadata.alias} (Copy)`
          : (metadata.alias ?? ""),
      );
      setGroup(metadata.group ?? "");
      setFavorite(mode === "duplicate" ? false : metadata.favorite);
      setAutoReconnect(metadata.autoReconnect);
      setNotes(metadata.notes ?? "");
    } else {
      setHost("");
      setHostName("");
      setUser("");
      setPort("22");
      setIdentityFile("");
      setProxyJump("");
      setServerAliveInterval("30");
      setServerAliveCountMax("3");
      setForwards([emptyForwardDraft()]);
      setExtraDirectives([]);
      setAlias("");
      setGroup("");
      setFavorite(false);
      setAutoReconnect(false);
      setNotes("");
    }
  }, [isOpen, mode, initialItem]);

  if (!isOpen) return null;

  function updateForward(index: number, patch: Partial<ForwardDraft>) {
    setForwards((prev) =>
      prev.map((item, idx) => (idx === index ? { ...item, ...patch } : item)),
    );
  }

  function removeForward(index: number) {
    setForwards((prev) => prev.filter((_, idx) => idx !== index));
    if (activeSuggesterIdx === index) {
      setActiveSuggesterIdx(null);
    } else if (activeSuggesterIdx !== null && activeSuggesterIdx > index) {
      setActiveSuggesterIdx(activeSuggesterIdx - 1);
    }
  }

  function parseOptionalInt(raw: string, label: string): number | null {
    const trimmed = raw.trim();
    if (!trimmed) return null;
    const parsed = Number.parseInt(trimmed, 10);
    if (!Number.isInteger(parsed) || parsed < 1) {
      throw new Error(`${label} must be a positive integer.`);
    }
    return parsed;
  }

  function buildPayload(): SaveHostPayload {
    const trimmedHost = host.trim();
    if (!trimmedHost) {
      throw new Error("Host identifier is required.");
    }
    if (/\s/.test(trimmedHost)) {
      throw new Error("Host identifier cannot contain spaces.");
    }
    if (trimmedHost.includes("*") || trimmedHost.includes("?")) {
      throw new Error("Wildcard patterns (* or ?) are not supported here.");
    }

    const parsedPort = parseOptionalInt(port, "SSH Port");
    if (parsedPort !== null && parsedPort > 65535) {
      throw new Error("SSH Port must be between 1 and 65535.");
    }
    const parsedKeepAlive = parseOptionalInt(
      serverAliveInterval,
      "ServerAliveInterval",
    );
    const parsedKeepAliveMax = parseOptionalInt(
      serverAliveCountMax,
      "ServerAliveCountMax",
    );

    const parsedForwards: ForwardRule[] = forwards.map((fwd, idx) => {
      const localPortNum = Number.parseInt(fwd.localPort.trim(), 10);
      if (
        !Number.isInteger(localPortNum) ||
        localPortNum < 1 ||
        localPortNum > 65535
      ) {
        throw new Error(
          `Forward rule #${idx + 1}: Local port must be between 1 and 65535.`,
        );
      }

      if (fwd.kind === "dynamic") {
        return {
          kind: "dynamic",
          bindAddress: fwd.bindAddress.trim() || null,
          localPort: localPortNum,
          remoteHost: null,
          remotePort: null,
        };
      }

      const remoteHost = fwd.remoteHost.trim();
      if (!remoteHost) {
        throw new Error(
          `Forward rule #${idx + 1}: Remote host is required for ${fwd.kind} forwarding.`,
        );
      }
      const remotePortNum = Number.parseInt(fwd.remotePort.trim(), 10);
      if (
        !Number.isInteger(remotePortNum) ||
        remotePortNum < 1 ||
        remotePortNum > 65535
      ) {
        throw new Error(
          `Forward rule #${idx + 1}: Remote port must be between 1 and 65535.`,
        );
      }

      return {
        kind: fwd.kind,
        bindAddress: fwd.bindAddress.trim() || null,
        localPort: localPortNum,
        remoteHost,
        remotePort: remotePortNum,
      };
    });

    return {
      originalHost:
        mode === "edit" && initialItem ? initialItem.entry.host : null,
      expectedHash,
      entry: {
        host: trimmedHost,
        hostName: hostName.trim() || null,
        user: user.trim() || null,
        port: parsedPort,
        identityFile: identityFile.trim() || null,
        proxyJump: proxyJump.trim() || null,
        serverAliveInterval: parsedKeepAlive,
        serverAliveCountMax: parsedKeepAliveMax,
        forwards: parsedForwards,
        extraDirectives,
        isWildcard: false,
        sourceFile:
          mode === "edit" && initialItem ? initialItem.entry.sourceFile : null,
      },
      metadata: {
        alias: alias.trim() || null,
        group: group.trim() || null,
        favorite,
        autoReconnect,
        notes: notes.trim() || null,
      },
    };
  }

  async function saveWithPayload(payload: SaveHostPayload) {
    setSaving(true);
    try {
      const updated = await saveHost(payload);
      onSaved(updated);
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSaving(false);
    }
  }

  async function handleSubmit(e: React.FormEvent) {
    e.preventDefault();
    setError(null);

    try {
      const payload = buildPayload();
      await saveWithPayload(payload);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }

  async function handlePreviewDiff() {
    setError(null);
    let payload: SaveHostPayload;
    try {
      payload = buildPayload();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
      return;
    }

    setPreviewingDiff(true);
    try {
      const preview = await previewHostDiff(
        payload.originalHost,
        payload.entry,
      );
      setPendingPayload(payload);
      setDiffPreview(preview);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setPreviewingDiff(false);
    }
  }

  async function handleConfirmSave() {
    if (!pendingPayload) return;
    setError(null);
    await saveWithPayload(pendingPayload);
  }

  async function handleLoadKeyToAgent() {
    const trimmedKey = identityFile.trim();
    if (!trimmedKey) return;
    setError(null);
    setAddingKey(true);
    try {
      const updatedKeys = await addSshKeyToAgent(trimmedKey);
      setLocalKeyInfos(updatedKeys);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setAddingKey(false);
    }
  }

  const resolvedKeyInfos: SshKeyInfo[] =
    localKeyInfos ??
    sshKeys.map((keyPath) => ({
      path: keyPath,
      name: keyPath.split("/").pop() || keyPath,
      hasPublicKey: false,
      inAgent: false,
      fingerprint: null,
    }));

  const trimmedIdentityFile = identityFile.trim();
  const selectedKeyInfo = trimmedIdentityFile
    ? resolvedKeyInfos.find((info) => info.path === trimmedIdentityFile)
    : undefined;

  const title =
    mode === "edit"
      ? `Edit Host: ${initialItem?.entry.host ?? ""}`
      : mode === "duplicate"
        ? `Duplicate Host: ${initialItem?.entry.host ?? ""}`
        : "New SSH Tunnel Host";

  return (
    <div className="modal-backdrop" role="dialog" aria-modal="true" aria-label={title}>
      <div className="modal modal-lg">
        <div className="modal-header">
          <div>
            <h2>{title}</h2>
            <p className="modal-subtitle">
              Updates <span className="mono">~/.ssh/config</span> safely with automatic backup
            </p>
          </div>
          <button
            type="button"
            className="btn btn-ghost btn-sm"
            onClick={onClose}
            disabled={saving}
          >
            Close
          </button>
        </div>

        {diffPreview ? (
          <div className="modal-form">
            <div className="modal-body">
              {error && <div className="alert-banner alert-error">{error}</div>}
              {!diffPreview.changed && (
                <div className="alert-banner alert-info">
                  No changes detected in <span className="mono">~/.ssh/config</span>{" "}
                  for this host block (metadata changes will still be saved).
                </div>
              )}
              <div className="diff-preview-grid">
                <section className="diff-pane">
                  <h3 className="form-section-title">Before</h3>
                  <pre className="diff-pre diff-before mono">
                    {diffPreview.before.trim()
                      ? diffPreview.before
                      : "(new host — no previous block)"}
                  </pre>
                </section>
                <section className="diff-pane">
                  <h3 className="form-section-title">After</h3>
                  <pre className="diff-pre diff-after mono">
                    {diffPreview.after}
                  </pre>
                </section>
              </div>
            </div>
            <div className="modal-footer">
              <button
                type="button"
                className="btn btn-ghost"
                onClick={() => {
                  setDiffPreview(null);
                  setPendingPayload(null);
                }}
                disabled={saving}
              >
                Back to Edit
              </button>
              <button
                type="button"
                className="btn btn-primary"
                onClick={() => void handleConfirmSave()}
                disabled={saving}
              >
                {saving ? "Saving..." : "Confirm & Save"}
              </button>
            </div>
          </div>
        ) : (
        <form onSubmit={handleSubmit} className="modal-form">
          <div className="modal-body">
            {error && <div className="alert-banner alert-error">{error}</div>}

            <section className="form-section">
              <h3 className="form-section-title">SSH Connection</h3>
              <div className="form-grid form-grid-2">
                <label className="field">
                  <span className="field-label">Host Alias (SSH Config) *</span>
                  <input
                    className="input mono"
                    value={host}
                    onChange={(e) => setHost(e.target.value)}
                    placeholder="e.g. prod-db-tunnel"
                    required
                  />
                </label>

                <label className="field">
                  <span className="field-label">HostName (IP / Domain)</span>
                  <input
                    className="input mono"
                    value={hostName}
                    onChange={(e) => setHostName(e.target.value)}
                    placeholder="e.g. 203.0.113.10"
                  />
                </label>

                <label className="field">
                  <span className="field-label">User</span>
                  <input
                    className="input mono"
                    value={user}
                    onChange={(e) => setUser(e.target.value)}
                    placeholder="e.g. ubuntu"
                  />
                </label>

                <label className="field">
                  <span className="field-label">SSH Port</span>
                  <input
                    className="input mono"
                    type="number"
                    min={1}
                    max={65535}
                    value={port}
                    onChange={(e) => setPort(e.target.value)}
                    placeholder="22"
                  />
                </label>

                <div className="field field-span-2">
                  <div className="field-label-row">
                    <label
                      className="field-label"
                      htmlFor="identity-file-input"
                    >
                      IdentityFile
                    </label>
                    {trimmedIdentityFile && (
                      <div className="key-agent-status">
                        <span
                          className={`badge ${
                            selectedKeyInfo?.inAgent
                              ? "badge-emerald"
                              : "badge-amber"
                          }`}
                        >
                          {selectedKeyInfo?.inAgent
                            ? "In Agent"
                            : "Not in Agent"}
                        </span>
                        {!selectedKeyInfo?.inAgent && (
                          <button
                            type="button"
                            className="btn btn-secondary btn-xs"
                            onClick={() => void handleLoadKeyToAgent()}
                            disabled={addingKey}
                          >
                            {addingKey ? "Loading..." : "Load to ssh-agent"}
                          </button>
                        )}
                      </div>
                    )}
                  </div>
                  <input
                    id="identity-file-input"
                    className="input mono"
                    list="ssh-keys-datalist"
                    value={identityFile}
                    onChange={(e) => setIdentityFile(e.target.value)}
                    placeholder="~/.ssh/id_ed25519"
                  />
                  <datalist id="ssh-keys-datalist">
                    {resolvedKeyInfos.map((keyInfo) => (
                      <option key={keyInfo.path} value={keyInfo.path} />
                    ))}
                  </datalist>
                  {resolvedKeyInfos.length > 0 && (
                    <div className="quick-chips">
                      {resolvedKeyInfos.map((keyInfo) => (
                        <button
                          key={keyInfo.path}
                          type="button"
                          className={`chip-btn mono ${identityFile === keyInfo.path ? "chip-btn-active" : ""}`}
                          onClick={() => setIdentityFile(keyInfo.path)}
                        >
                          {keyInfo.name}
                        </button>
                      ))}
                    </div>
                  )}
                </div>

                <label className="field">
                  <span className="field-label">ProxyJump</span>
                  <input
                    className="input mono"
                    value={proxyJump}
                    onChange={(e) => setProxyJump(e.target.value)}
                    placeholder="e.g. bastion-host"
                  />
                </label>

                <div className="form-grid form-grid-2">
                  <label className="field">
                    <span className="field-label">ServerAliveInterval</span>
                    <input
                      className="input mono"
                      type="number"
                      min={1}
                      value={serverAliveInterval}
                      onChange={(e) => setServerAliveInterval(e.target.value)}
                      placeholder="30"
                    />
                  </label>
                  <label className="field">
                    <span className="field-label">ServerAliveCountMax</span>
                    <input
                      className="input mono"
                      type="number"
                      min={1}
                      value={serverAliveCountMax}
                      onChange={(e) => setServerAliveCountMax(e.target.value)}
                      placeholder="3"
                    />
                  </label>
                </div>
              </div>
            </section>

            <section className="form-section">
              <div className="form-section-header">
                <h3 className="form-section-title">Port Forwarding Rules</h3>
                <button
                  type="button"
                  className="btn btn-secondary btn-xs"
                  onClick={() =>
                    setForwards((prev) => [...prev, emptyForwardDraft()])
                  }
                >
                  + Add Rule
                </button>
              </div>

              {forwards.length === 0 ? (
                <div className="empty-inline">
                  No forwarding rules configured. Click &quot;+ Add Rule&quot; to add one.
                </div>
              ) : (
                <div className="forward-rules-list">
                  {forwards.map((rule, idx) => {
                    const isSuggesterOpen = activeSuggesterIdx === idx;
                    return (
                      <div key={idx} className="forward-rule-card">
                        <div className="forward-rule-row">
                          <label className="field field-compact">
                            <span className="field-label">Type</span>
                            <select
                              className="input"
                              value={rule.kind}
                              onChange={(e) =>
                                updateForward(idx, {
                                  kind: e.target.value as ForwardKind,
                                })
                              }
                            >
                              <option value="local">Local (-L)</option>
                              <option value="remote">Remote (-R)</option>
                              <option value="dynamic">Dynamic (-D)</option>
                            </select>
                          </label>

                          <label className="field field-compact">
                            <span className="field-label">Bind Address</span>
                            <input
                              className="input mono"
                              value={rule.bindAddress}
                              onChange={(e) =>
                                updateForward(idx, { bindAddress: e.target.value })
                              }
                              placeholder="127.0.0.1"
                            />
                          </label>

                          <label className="field field-compact">
                            <span className="field-label">Local Port *</span>
                            <input
                              className="input mono"
                              type="number"
                              min={1}
                              max={65535}
                              value={rule.localPort}
                              onChange={(e) =>
                                updateForward(idx, { localPort: e.target.value })
                              }
                              placeholder="15432"
                              required
                            />
                          </label>

                          {rule.kind !== "dynamic" && (
                            <>
                              <label className="field field-compact">
                                <span className="field-label">Remote Host *</span>
                                <input
                                  className="input mono"
                                  value={rule.remoteHost}
                                  onChange={(e) =>
                                    updateForward(idx, {
                                      remoteHost: e.target.value,
                                    })
                                  }
                                  placeholder="127.0.0.1"
                                  required
                                />
                              </label>

                              <label className="field field-compact">
                                <span className="field-label">Remote Port *</span>
                                <input
                                  className="input mono"
                                  type="number"
                                  min={1}
                                  max={65535}
                                  value={rule.remotePort}
                                  onChange={(e) =>
                                    updateForward(idx, {
                                      remotePort: e.target.value,
                                    })
                                  }
                                  placeholder="5432"
                                  required
                                />
                              </label>
                            </>
                          )}
                        </div>

                        <div className="forward-rule-actions">
                          <button
                            type="button"
                            className={`btn btn-xs ${isSuggesterOpen ? "btn-primary" : "btn-secondary"}`}
                            onClick={() =>
                              setActiveSuggesterIdx(isSuggesterOpen ? null : idx)
                            }
                          >
                            {isSuggesterOpen ? "Hide Port Suggester" : "Suggest Port"}
                          </button>
                          <button
                            type="button"
                            className="btn btn-ghost btn-xs text-rose"
                            onClick={() => removeForward(idx)}
                          >
                            Remove
                          </button>
                        </div>

                        {isSuggesterOpen && (
                          <div className="inline-recommender-wrap">
                            <PortRecommender
                              compact
                              onSelectPort={(selectedPort) => {
                                updateForward(idx, {
                                  localPort: String(selectedPort),
                                });
                                setActiveSuggesterIdx(null);
                              }}
                            />
                          </div>
                        )}
                      </div>
                    );
                  })}
                </div>
              )}
            </section>

            <section className="form-section">
              <h3 className="form-section-title">Organization &amp; Metadata</h3>
              <div className="form-grid form-grid-2">
                <label className="field">
                  <span className="field-label">Display Alias</span>
                  <input
                    className="input"
                    value={alias}
                    onChange={(e) => setAlias(e.target.value)}
                    placeholder="e.g. Production Postgres"
                  />
                </label>

                <label className="field">
                  <span className="field-label">Group</span>
                  <input
                    className="input"
                    list="groups-datalist"
                    value={group}
                    onChange={(e) => setGroup(e.target.value)}
                    placeholder="e.g. Production, Staging"
                  />
                  <datalist id="groups-datalist">
                    {existingGroups.map((g) => (
                      <option key={g} value={g} />
                    ))}
                  </datalist>
                </label>

                <div className="checkbox-row field-span-2">
                  <label className="checkbox-label">
                    <input
                      type="checkbox"
                      checked={favorite}
                      onChange={(e) => setFavorite(e.target.checked)}
                    />
                    <span>Mark as Favorite</span>
                  </label>
                  <label className="checkbox-label">
                    <input
                      type="checkbox"
                      checked={autoReconnect}
                      onChange={(e) => setAutoReconnect(e.target.checked)}
                    />
                    <span>Auto-Reconnect</span>
                  </label>
                </div>

                <label className="field field-span-2">
                  <span className="field-label">Notes</span>
                  <textarea
                    className="input textarea"
                    rows={2}
                    value={notes}
                    onChange={(e) => setNotes(e.target.value)}
                    placeholder="Optional notes, DB credentials hint, VPN requirement..."
                  />
                </label>
              </div>
            </section>

            {extraDirectives.length > 0 && (
              <section className="form-section">
                <div className="alert-banner alert-info">
                  <div>
                    <strong>Preserved SSH Directives (Read-only):</strong>{" "}
                    The following existing directives in{" "}
                    <span className="mono">~/.ssh/config</span> will be preserved
                    unchanged when saving:
                    <div className="extra-directives-list mono">
                      {extraDirectives.map((d, i) => (
                        <span key={i} className="extra-directive-pill">
                          {d.key} {d.value}
                        </span>
                      ))}
                    </div>
                  </div>
                </div>
              </section>
            )}
          </div>

          <div className="modal-footer">
            <button
              type="button"
              className="btn btn-ghost"
              onClick={onClose}
              disabled={saving || previewingDiff}
            >
              Cancel
            </button>
            <button
              type="button"
              className="btn btn-secondary"
              onClick={() => void handlePreviewDiff()}
              disabled={saving || previewingDiff}
            >
              {previewingDiff ? "Generating Diff..." : "Preview Diff"}
            </button>
            <button
              type="submit"
              className="btn btn-primary"
              disabled={saving || previewingDiff}
            >
              {saving ? "Saving..." : mode === "edit" ? "Save Changes" : "Create Host"}
            </button>
          </div>
        </form>
        )}
      </div>
    </div>
  );
}
