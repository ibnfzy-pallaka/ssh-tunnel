import { useEffect, useRef, useState } from "react";
import type { HostDashboardItem } from "../types/ssh";

interface LogDrawerProps {
  item: HostDashboardItem | null;
  actionPending: boolean;
  onClose: () => void;
  onStart: (host: string) => void;
  onStop: (host: string) => void;
}

function formatUptime(startedAtSecs: number | null, nowMs: number): string {
  if (!startedAtSecs) return "—";
  const elapsed = Math.max(0, Math.floor(nowMs / 1000) - startedAtSecs);
  const hours = Math.floor(elapsed / 3600);
  const minutes = Math.floor((elapsed % 3600) / 60);
  const seconds = elapsed % 60;

  if (hours > 0) {
    return `${hours}h ${minutes}m ${seconds}s`;
  }
  if (minutes > 0) {
    return `${minutes}m ${seconds}s`;
  }
  return `${seconds}s`;
}

export function LogDrawer({
  item,
  actionPending,
  onClose,
  onStart,
  onStop,
}: LogDrawerProps) {
  const [nowMs, setNowMs] = useState(() => Date.now());
  const logEndRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (!item?.runtime.startedAt) return;
    const id = window.setInterval(() => setNowMs(Date.now()), 1000);
    return () => window.clearInterval(id);
  }, [item?.runtime.startedAt]);

  useEffect(() => {
    logEndRef.current?.scrollIntoView({ behavior: "smooth" });
  }, [item?.runtime.logs.length]);

  if (!item) return null;

  const { entry, metadata, runtime } = item;
  const displayName = metadata.alias?.trim() || entry.host;
  const isActive =
    runtime.status === "connected" || runtime.status === "connecting";

  return (
    <div className="drawer-backdrop" role="dialog" aria-modal="true" aria-label="Tunnel Logs">
      <div className="drawer">
        <div className="drawer-header">
          <div className="drawer-title-block">
            <div className="drawer-title-row">
              <h2>{displayName}</h2>
              <span className={`status-badge status-${runtime.status}`}>
                {runtime.status}
              </span>
            </div>
            <div className="mono drawer-host-sub">
              {entry.host}
              {entry.hostName ? ` → ${entry.user ? `${entry.user}@` : ""}${entry.hostName}:${entry.port ?? 22}` : ""}
            </div>
          </div>

          <div className="drawer-header-actions">
            {!entry.isWildcard && (
              <button
                type="button"
                className={`btn btn-sm ${isActive ? "btn-danger" : "btn-primary"}`}
                disabled={actionPending}
                onClick={() => (isActive ? onStop(entry.host) : onStart(entry.host))}
              >
                {actionPending
                  ? "Working..."
                  : isActive
                    ? "Disconnect"
                    : "Connect"}
              </button>
            )}
            <button type="button" className="btn btn-ghost btn-sm" onClick={onClose}>
              Close
            </button>
          </div>
        </div>

        <div className="drawer-meta-grid">
          <div className="meta-box">
            <span className="meta-label">PID</span>
            <span className="mono meta-value">{runtime.pid ?? "—"}</span>
          </div>
          <div className="meta-box">
            <span className="meta-label">Uptime</span>
            <span className="mono meta-value">
              {isActive ? formatUptime(runtime.startedAt, nowMs) : "—"}
            </span>
          </div>
          <div className="meta-box">
            <span className="meta-label">Listening Ports</span>
            <span className="mono meta-value">
              {runtime.listeningPorts.length > 0
                ? runtime.listeningPorts.map((p) => `:${p}`).join(", ")
                : "—"}
            </span>
          </div>
        </div>

        {runtime.command && (
          <div className="drawer-section">
            <div className="drawer-section-label">SSH Command</div>
            <div className="command-box mono">{runtime.command}</div>
          </div>
        )}

        {runtime.lastError && (
          <div className="alert-banner alert-error">
            <strong>Last Error:</strong> {runtime.lastError}
          </div>
        )}

        <div className="drawer-section drawer-logs-section">
          <div className="drawer-section-label">
            Process Output ({runtime.logs.length})
          </div>
          <div className="terminal-box mono">
            {runtime.logs.length === 0 ? (
              <div className="terminal-empty">No logs recorded for this session.</div>
            ) : (
              runtime.logs.map((line, idx) => (
                <div key={idx} className="terminal-line">
                  {line}
                </div>
              ))
            )}
            <div ref={logEndRef} />
          </div>
        </div>
      </div>
    </div>
  );
}
