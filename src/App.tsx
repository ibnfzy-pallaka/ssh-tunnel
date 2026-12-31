import { useCallback, useEffect, useMemo, useState } from "react";
import "./App.css";
import { AuthPromptModal } from "./components/AuthPromptModal";
import { BackupModal } from "./components/BackupModal";
import { HostEditorModal, type HostEditorMode } from "./components/HostEditorModal";
import { LogDrawer } from "./components/LogDrawer";
import { PortRecommender } from "./components/PortRecommender";
import {
  connectGroup,
  deleteHost,
  disconnectGroup,
  getDashboard,
  pollTunnels,
  setLaunchAtLogin,
  startTunnel,
  stopAllTunnels,
  stopTunnel,
  submitAuthPrompt,
  updateMetadata,
} from "./lib/tauriApi";
import type {
  DashboardPayload,
  ForwardRule,
  HostDashboardItem,
  TunnelRuntime,
  TunnelStatusKind,
} from "./types/ssh";

type StatusFilter = "all" | "active" | "favorites";

const STATUS_LABELS: Record<TunnelStatusKind, string> = {
  connected: "Connected",
  connecting: "Connecting",
  error: "Error",
  disconnected: "Disconnected",
};

function formatForwardPill(rule: ForwardRule): string {
  const bindPrefix =
    rule.bindAddress && rule.bindAddress !== "127.0.0.1"
      ? `${rule.bindAddress}:`
      : "";
  if (rule.kind === "dynamic") {
    return `D ${bindPrefix}:${rule.localPort}`;
  }
  const prefix = rule.kind === "local" ? "L" : "R";
  return `${prefix} ${bindPrefix}:${rule.localPort} -> ${rule.remoteHost ?? "127.0.0.1"}:${rule.remotePort ?? "?"}`;
}

function getCopyEndpoint(rule: ForwardRule): string {
  const host = rule.bindAddress?.trim() || "127.0.0.1";
  return `${host}:${rule.localPort}`;
}

function App() {
  const [dashboard, setDashboard] = useState<DashboardPayload | null>(null);
  const [loading, setLoading] = useState(true);
  const [refreshing, setRefreshing] = useState(false);
  const [errorBanner, setErrorBanner] = useState<string | null>(null);

  const [searchQuery, setSearchQuery] = useState("");
  const [groupFilter, setGroupFilter] = useState<string>("all");
  const [statusFilter, setStatusFilter] = useState<StatusFilter>("all");

  const [pendingHosts, setPendingHosts] = useState<Record<string, boolean>>({});
  const [stoppingAll, setStoppingAll] = useState(false);
  const [togglingLaunch, setTogglingLaunch] = useState(false);
  const [groupActionPending, setGroupActionPending] = useState<
    "connect" | "disconnect" | null
  >(null);
  const [copiedKey, setCopiedKey] = useState<string | null>(null);
  const [confirmDeleteHost, setConfirmDeleteHost] = useState<string | null>(null);

  const [editorState, setEditorState] = useState<{
    open: boolean;
    mode: HostEditorMode;
    item: HostDashboardItem | null;
  }>({ open: false, mode: "create", item: null });

  const [portCheckerOpen, setPortCheckerOpen] = useState(false);
  const [backupsOpen, setBackupsOpen] = useState(false);
  const [logHost, setLogHost] = useState<string | null>(null);

  const loadDashboard = useCallback(async (isInitial = false) => {
    if (isInitial) {
      setLoading(true);
    } else {
      setRefreshing(true);
    }
    try {
      const data = await getDashboard();
      setDashboard(data);
      setErrorBanner(null);
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
      setRefreshing(false);
    }
  }, []);

  useEffect(() => {
    void loadDashboard(true);
  }, [loadDashboard]);

  // Poll tunnel runtimes every 800ms for responsive status & auth prompt
  useEffect(() => {
    const intervalId = window.setInterval(async () => {
      try {
        const runtimes = await pollTunnels();
        setDashboard((prev) => {
          if (!prev) return prev;
          let changed = false;
          const nextItems = prev.items.map((item) => {
            const nextRuntime = runtimes[item.entry.host];
            if (!nextRuntime) return item;
            if (
              nextRuntime.status !== item.runtime.status ||
              nextRuntime.pid !== item.runtime.pid ||
              nextRuntime.lastError !== item.runtime.lastError ||
              nextRuntime.logs.length !== item.runtime.logs.length ||
              nextRuntime.listeningPorts.length !==
                item.runtime.listeningPorts.length ||
              nextRuntime.pendingPrompt?.id !== item.runtime.pendingPrompt?.id ||
              nextRuntime.reconnectAttempts !== item.runtime.reconnectAttempts
            ) {
              changed = true;
              return { ...item, runtime: nextRuntime };
            }
            return item;
          });
          return changed ? { ...prev, items: nextItems } : prev;
        });
      } catch {
        // Ignore transient polling errors so UI doesn't flicker
      }
    }, 800);

    return () => window.clearInterval(intervalId);
  }, []);

  const groups = useMemo(() => {
    if (!dashboard) return [];
    const set = new Set<string>();
    for (const item of dashboard.items) {
      const g = item.metadata.group?.trim();
      if (g) set.add(g);
    }
    return Array.from(set).sort((a, b) => a.localeCompare(b));
  }, [dashboard]);

  const activeCount = useMemo(() => {
    if (!dashboard) return 0;
    return dashboard.items.filter(
      (i) =>
        i.runtime.status === "connected" || i.runtime.status === "connecting",
    ).length;
  }, [dashboard]);

  const filteredItems = useMemo(() => {
    if (!dashboard) return [];
    const q = searchQuery.trim().toLowerCase();

    return dashboard.items.filter((item) => {
      if (statusFilter === "active") {
        if (
          item.runtime.status !== "connected" &&
          item.runtime.status !== "connecting"
        ) {
          return false;
        }
      } else if (statusFilter === "favorites") {
        if (!item.metadata.favorite) return false;
      }

      if (groupFilter !== "all") {
        if ((item.metadata.group?.trim() || "") !== groupFilter) {
          return false;
        }
      }

      if (!q) return true;

      const haystack = [
        item.entry.host,
        item.metadata.alias ?? "",
        item.entry.hostName ?? "",
        item.entry.user ?? "",
        item.metadata.group ?? "",
        item.metadata.notes ?? "",
        ...item.entry.forwards.map((f) => String(f.localPort)),
      ]
        .join(" ")
        .toLowerCase();

      return haystack.includes(q);
    });
  }, [dashboard, searchQuery, groupFilter, statusFilter]);

  const selectedLogItem = useMemo(() => {
    if (!dashboard || !logHost) return null;
    return dashboard.items.find((i) => i.entry.host === logHost) ?? null;
  }, [dashboard, logHost]);

  function setHostPending(host: string, pending: boolean) {
    setPendingHosts((prev) => ({ ...prev, [host]: pending }));
  }

  async function handleStartTunnel(host: string) {
    setHostPending(host, true);
    setErrorBanner(null);
    try {
      const runtime = await startTunnel(host);
      setDashboard((prev) =>
        prev
          ? {
              ...prev,
              items: prev.items.map((item) =>
                item.entry.host === host ? { ...item, runtime } : item,
              ),
            }
          : prev,
      );
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : String(err));
    } finally {
      setHostPending(host, false);
    }
  }

  async function handleStopTunnel(host: string) {
    setHostPending(host, true);
    setErrorBanner(null);
    try {
      const runtime = await stopTunnel(host);
      setDashboard((prev) =>
        prev
          ? {
              ...prev,
              items: prev.items.map((item) =>
                item.entry.host === host ? { ...item, runtime } : item,
              ),
            }
          : prev,
      );
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : String(err));
    } finally {
      setHostPending(host, false);
    }
  }

  function mergeRuntimes(runtimes: Record<string, TunnelRuntime>) {
    setDashboard((prev) => {
      if (!prev) return prev;
      return {
        ...prev,
        items: prev.items.map((item) => ({
          ...item,
          runtime: runtimes[item.entry.host] ?? item.runtime,
        })),
      };
    });
  }

  async function handleToggleLaunchAtLogin() {
    const current = dashboard?.launchAtLogin ?? false;
    setTogglingLaunch(true);
    setErrorBanner(null);
    try {
      const enabled = await setLaunchAtLogin(!current);
      setDashboard((prev) =>
        prev ? { ...prev, launchAtLogin: enabled } : prev,
      );
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : String(err));
    } finally {
      setTogglingLaunch(false);
    }
  }

  async function handleConnectGroup() {
    if (groupFilter === "all") return;
    setGroupActionPending("connect");
    setErrorBanner(null);
    try {
      const runtimes = await connectGroup(groupFilter);
      mergeRuntimes(runtimes);
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : String(err));
    } finally {
      setGroupActionPending(null);
    }
  }

  async function handleDisconnectGroup() {
    if (groupFilter === "all") return;
    setGroupActionPending("disconnect");
    setErrorBanner(null);
    try {
      const runtimes = await disconnectGroup(groupFilter);
      mergeRuntimes(runtimes);
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : String(err));
    } finally {
      setGroupActionPending(null);
    }
  }

  async function handleStopAll() {
    setStoppingAll(true);
    setErrorBanner(null);
    try {
      await stopAllTunnels();
      await loadDashboard(false);
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : String(err));
    } finally {
      setStoppingAll(false);
    }
  }

  async function handleToggleFavorite(item: HostDashboardItem) {
    const nextMeta = {
      ...item.metadata,
      favorite: !item.metadata.favorite,
    };
    try {
      const updated = await updateMetadata(item.entry.host, nextMeta);
      setDashboard(updated);
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : String(err));
    }
  }

  async function handleDeleteHost(host: string) {
    setHostPending(host, true);
    setErrorBanner(null);
    try {
      const updated = await deleteHost(
        host,
        dashboard?.snapshot.hash ?? null,
      );
      setDashboard(updated);
      setConfirmDeleteHost(null);
      if (logHost === host) setLogHost(null);
    } catch (err) {
      setErrorBanner(err instanceof Error ? err.message : String(err));
    } finally {
      setHostPending(host, false);
    }
  }

  async function handleCopyEndpoint(key: string, text: string) {
    try {
      await navigator.clipboard.writeText(text);
      setCopiedKey(key);
      window.setTimeout(() => {
        setCopiedKey((curr) => (curr === key ? null : curr));
      }, 1500);
    } catch {
      // Fallback ignored if clipboard unavailable
    }
  }

  return (
    <div className="app-shell">
      <header className="topbar">
        <div className="topbar-left">
          <div className="brand-row">
            <span className="brand-dot" aria-hidden="true" />
            <h1 className="app-title">SSH Tunnel Manager</h1>
            <span
              className={`active-counter ${activeCount > 0 ? "active-counter-on" : ""}`}
            >
              {activeCount} Active
            </span>
          </div>
          <div className="config-path mono">
            {dashboard?.snapshot.configPath ?? "~/.ssh/config"}
            {dashboard && !dashboard.snapshot.exists && (
              <span className="badge badge-amber">Not created yet</span>
            )}
          </div>
        </div>

        <div className="topbar-actions">
          <button
            type="button"
            className="btn btn-primary btn-sm"
            onClick={() =>
              setEditorState({ open: true, mode: "create", item: null })
            }
          >
            + New Host
          </button>
          <button
            type="button"
            className="btn btn-secondary btn-sm"
            onClick={() => setPortCheckerOpen(true)}
          >
            Port Checker
          </button>
          <button
            type="button"
            className="btn btn-secondary btn-sm"
            onClick={() => setBackupsOpen(true)}
          >
            Backups ({dashboard?.snapshot.backups.length ?? 0})
          </button>
          <button
            type="button"
            className={`btn btn-sm ${dashboard?.launchAtLogin ? "btn-secondary" : "btn-ghost"}`}
            aria-pressed={dashboard?.launchAtLogin ?? false}
            disabled={loading || togglingLaunch || !dashboard}
            onClick={() => void handleToggleLaunchAtLogin()}
            title="Launch SSH Tunnel Manager automatically at login"
          >
            {togglingLaunch
              ? "Updating..."
              : dashboard?.launchAtLogin
                ? "Launch at Login: On"
                : "Launch at Login: Off"}
          </button>
          <button
            type="button"
            className="btn btn-ghost btn-sm"
            onClick={() => void loadDashboard(false)}
            disabled={refreshing || loading}
          >
            {refreshing ? "Refreshing..." : "Refresh"}
          </button>
          <button
            type="button"
            className="btn btn-danger btn-sm"
            onClick={() => void handleStopAll()}
            disabled={stoppingAll || activeCount === 0}
          >
            {stoppingAll ? "Stopping..." : "Disconnect All"}
          </button>
        </div>
      </header>

      <section className="toolbar">
        <div className="search-wrap">
          <input
            type="search"
            className="input search-input"
            placeholder="Search host, alias, IP, group, or port..."
            value={searchQuery}
            onChange={(e) => setSearchQuery(e.target.value)}
          />
        </div>

        <div className="filter-controls">
          <select
            className="input select-input"
            aria-label="Filter by group"
            value={groupFilter}
            onChange={(e) => setGroupFilter(e.target.value)}
          >
            <option value="all">All Groups</option>
            {groups.map((g) => (
              <option key={g} value={g}>
                {g}
              </option>
            ))}
          </select>

          {groupFilter !== "all" && (
            <div className="group-batch-actions">
              <button
                type="button"
                className="btn btn-primary btn-sm"
                disabled={groupActionPending !== null}
                onClick={() => void handleConnectGroup()}
              >
                {groupActionPending === "connect"
                  ? "Connecting..."
                  : "Connect Group"}
              </button>
              <button
                type="button"
                className="btn btn-danger btn-sm"
                disabled={groupActionPending !== null}
                onClick={() => void handleDisconnectGroup()}
              >
                {groupActionPending === "disconnect"
                  ? "Disconnecting..."
                  : "Disconnect Group"}
              </button>
            </div>
          )}

          <div className="segmented-control" role="group" aria-label="Status filter">
            {(["all", "active", "favorites"] as StatusFilter[]).map((tab) => (
              <button
                key={tab}
                type="button"
                className={`seg-btn ${statusFilter === tab ? "seg-btn-active" : ""}`}
                onClick={() => setStatusFilter(tab)}
              >
                {tab === "all"
                  ? "All"
                  : tab === "active"
                    ? "Active"
                    : "Favorites"}
              </button>
            ))}
          </div>
        </div>
      </section>

      {errorBanner && (
        <div className="alert-banner alert-error main-banner">
          <div className="banner-content">
            <strong>Error:</strong> {errorBanner}
          </div>
          <div className="banner-actions">
            <button
              type="button"
              className="btn btn-secondary btn-xs"
              onClick={() => void loadDashboard(false)}
            >
              Reload Config
            </button>
            <button
              type="button"
              className="btn btn-ghost btn-xs"
              onClick={() => setErrorBanner(null)}
            >
              Dismiss
            </button>
          </div>
        </div>
      )}

      <main className="main-content">
        {loading ? (
          <div className="center-state">
            <div className="spinner" aria-hidden="true" />
            <p>Loading ~/.ssh/config and tunnel states...</p>
          </div>
        ) : !dashboard || dashboard.items.length === 0 ? (
          <div className="empty-state-card">
            <h2>No SSH hosts configured</h2>
            <p>
              Create your first SSH tunnel host to manage port forwards and connections
              directly from this dashboard.
            </p>
            <button
              type="button"
              className="btn btn-primary"
              onClick={() =>
                setEditorState({ open: true, mode: "create", item: null })
              }
            >
              + New Host
            </button>
          </div>
        ) : filteredItems.length === 0 ? (
          <div className="empty-state-card">
            <h2>No matching hosts</h2>
            <p>Try clearing your search query or changing the active filters.</p>
            <button
              type="button"
              className="btn btn-secondary btn-sm"
              onClick={() => {
                setSearchQuery("");
                setGroupFilter("all");
                setStatusFilter("all");
              }}
            >
              Reset Filters
            </button>
          </div>
        ) : (
          <div className="host-list">
            {filteredItems.map((item) => {
              const { entry, metadata, runtime } = item;
              const isPending = !!pendingHosts[entry.host];
              const isActive =
                runtime.status === "connected" || runtime.status === "connecting";
              const isReconnecting =
                runtime.reconnectAttempts > 0 &&
                (runtime.status === "connecting" || runtime.status === "error");
              const isIncluded = !!entry.sourceFile;
              const displayName = metadata.alias?.trim() || entry.host;
              const endpointText = entry.hostName
                ? `${entry.user ? `${entry.user}@` : ""}${entry.hostName}:${entry.port ?? 22}`
                : "No HostName configured";
              const isConfirmingDelete = confirmDeleteHost === entry.host;

              return (
                <article
                  key={entry.host}
                  className={`host-card ${isActive ? "host-card-active" : ""} ${entry.isWildcard ? "host-card-wildcard" : ""}`}
                >
                  <div className="host-card-main">
                    <div className="host-card-header">
                      <div className="host-title-group">
                        <button
                          type="button"
                          className={`star-btn ${metadata.favorite ? "star-btn-active" : ""}`}
                          title={
                            metadata.favorite
                              ? "Remove from favorites"
                              : "Add to favorites"
                          }
                          onClick={() => void handleToggleFavorite(item)}
                        >
                          {metadata.favorite ? "★" : "☆"}
                        </button>

                        <div>
                          <div className="host-name-row">
                            <h3 className="host-title">{displayName}</h3>
                            {metadata.alias?.trim() && (
                              <span className="mono host-id-sub">{entry.host}</span>
                            )}
                            {entry.isWildcard && (
                              <span className="badge badge-slate">
                                Wildcard / Global
                              </span>
                            )}
                            {entry.sourceFile && (
                              <span
                                className="badge badge-info"
                                title={entry.sourceFile}
                              >
                                Include
                              </span>
                            )}
                            {metadata.autoReconnect && (
                              <span className="badge badge-reconnect">
                                Auto-Reconnect
                              </span>
                            )}
                            {metadata.group?.trim() && (
                              <span className="badge badge-indigo">
                                {metadata.group.trim()}
                              </span>
                            )}
                          </div>
                          <div className="mono host-endpoint">{endpointText}</div>
                        </div>
                      </div>

                      <div className="host-status-wrap">
                        <span className={`status-badge status-${runtime.status}`}>
                          <span className="status-dot" aria-hidden="true" />
                          {isReconnecting
                            ? `Reconnecting (#${runtime.reconnectAttempts})`
                            : STATUS_LABELS[runtime.status]}
                        </span>
                      </div>
                    </div>

                    {entry.forwards.length > 0 && (
                      <div className="forward-pills">
                        {entry.forwards.map((rule, idx) => {
                          const key = `${entry.host}-${idx}`;
                          const copyVal = getCopyEndpoint(rule);
                          const isCopied = copiedKey === key;
                          return (
                            <button
                              key={key}
                              type="button"
                              className="forward-pill mono"
                              title={`Click to copy ${copyVal}`}
                              onClick={() => void handleCopyEndpoint(key, copyVal)}
                            >
                              <span>{formatForwardPill(rule)}</span>
                              <span className="copy-hint">
                                {isCopied ? "Copied!" : "Copy"}
                              </span>
                            </button>
                          );
                        })}
                      </div>
                    )}

                    {metadata.notes?.trim() && (
                      <p className="host-notes">{metadata.notes}</p>
                    )}

                    {runtime.lastError && runtime.status === "error" && (
                      <div className="host-inline-error">{runtime.lastError}</div>
                    )}
                  </div>

                  <div className="host-card-actions">
                    {!entry.isWildcard && (
                      <button
                        type="button"
                        className={`btn btn-sm ${isActive ? "btn-danger" : "btn-primary"}`}
                        disabled={isPending}
                        onClick={() =>
                          void (isActive
                            ? handleStopTunnel(entry.host)
                            : handleStartTunnel(entry.host))
                        }
                      >
                        {isPending
                          ? "Working..."
                          : isActive
                            ? "Disconnect"
                            : "Connect"}
                      </button>
                    )}

                    <button
                      type="button"
                      className="btn btn-secondary btn-sm"
                      onClick={() => setLogHost(entry.host)}
                    >
                      Logs
                    </button>

                    {!entry.isWildcard && (
                      <>
                        <button
                          type="button"
                          className="btn btn-ghost btn-sm"
                          disabled={isIncluded}
                          title={
                            entry.sourceFile
                              ? `Included from ${entry.sourceFile}`
                              : undefined
                          }
                          onClick={() =>
                            setEditorState({
                              open: true,
                              mode: "edit",
                              item,
                            })
                          }
                        >
                          Edit
                        </button>
                        <button
                          type="button"
                          className="btn btn-ghost btn-sm"
                          onClick={() =>
                            setEditorState({
                              open: true,
                              mode: "duplicate",
                              item,
                            })
                          }
                        >
                          Duplicate
                        </button>

                        {isConfirmingDelete && !isIncluded ? (
                          <div className="delete-confirm-group">
                            <button
                              type="button"
                              className="btn btn-danger btn-xs"
                              disabled={isPending}
                              onClick={() => void handleDeleteHost(entry.host)}
                            >
                              Confirm
                            </button>
                            <button
                              type="button"
                              className="btn btn-ghost btn-xs"
                              disabled={isPending}
                              onClick={() => setConfirmDeleteHost(null)}
                            >
                              Cancel
                            </button>
                          </div>
                        ) : (
                          <button
                            type="button"
                            className="btn btn-ghost btn-sm text-rose"
                            disabled={isIncluded}
                            title={
                              entry.sourceFile
                                ? `Included from ${entry.sourceFile}`
                                : undefined
                            }
                            onClick={() => setConfirmDeleteHost(entry.host)}
                          >
                            Delete
                          </button>
                        )}
                      </>
                    )}
                  </div>
                </article>
              );
            })}
          </div>
        )}
      </main>

      <HostEditorModal
        isOpen={editorState.open}
        mode={editorState.mode}
        initialItem={editorState.item}
        sshKeys={dashboard?.sshKeys ?? []}
        sshKeyInfos={dashboard?.sshKeyInfos}
        expectedHash={dashboard?.snapshot.hash ?? null}
        existingGroups={groups}
        onClose={() =>
          setEditorState({ open: false, mode: "create", item: null })
        }
        onSaved={(updated) => setDashboard(updated)}
      />

      <BackupModal
        isOpen={backupsOpen}
        backups={dashboard?.snapshot.backups ?? []}
        configPath={dashboard?.snapshot.configPath ?? "~/.ssh/config"}
        onClose={() => setBackupsOpen(false)}
        onRestored={(updated) => setDashboard(updated)}
      />

      {portCheckerOpen && (
        <div
          className="modal-backdrop"
          role="dialog"
          aria-modal="true"
          aria-label="Port Checker"
        >
          <div className="modal modal-md">
            <div className="modal-header">
              <div>
                <h2>Local Port Checker &amp; Recommender</h2>
                <p className="modal-subtitle">
                  Find available local ports or test a specific port before binding
                </p>
              </div>
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                onClick={() => setPortCheckerOpen(false)}
              >
                Close
              </button>
            </div>
            <div className="modal-body">
              <PortRecommender />
            </div>
          </div>
        </div>
      )}

      <LogDrawer
        item={selectedLogItem}
        actionPending={
          selectedLogItem ? !!pendingHosts[selectedLogItem.entry.host] : false
        }
        onClose={() => setLogHost(null)}
        onStart={(host) => void handleStartTunnel(host)}
        onStop={(host) => void handleStopTunnel(host)}
      />

      <AuthPromptModal
        prompt={
          dashboard?.items.find((i) => i.runtime.pendingPrompt !== null)?.runtime
            .pendingPrompt ?? null
        }
        onSubmit={async (promptId, secret) => {
          await submitAuthPrompt(promptId, secret);
          const runtimes = await pollTunnels();
          mergeRuntimes(runtimes);
        }}
        onCancel={async (promptId) => {
          await submitAuthPrompt(promptId, null);
          const runtimes = await pollTunnels();
          mergeRuntimes(runtimes);
        }}
      />
    </div>
  );
}

export default App;
