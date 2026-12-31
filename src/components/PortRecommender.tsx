import { useCallback, useEffect, useState } from "react";
import {
  checkPortAvailable,
  inspectPortOwner,
  recommendPorts,
} from "../lib/tauriApi";
import type { PortOwnerInfo, PortRecommendation } from "../types/ssh";

const PRESETS: { label: string; value: string | null }[] = [
  { label: "Auto", value: null },
  { label: "postgres", value: "postgres" },
  { label: "mysql", value: "mysql" },
  { label: "redis", value: "redis" },
  { label: "mongo", value: "mongo" },
  { label: "http", value: "http" },
  { label: "socks", value: "socks" },
];

interface PortRecommenderProps {
  onSelectPort?: (port: number) => void;
  compact?: boolean;
}

export function PortRecommender({
  onSelectPort,
  compact = false,
}: PortRecommenderProps) {
  const [preset, setPreset] = useState<string | null>(null);
  const [recommendations, setRecommendations] = useState<PortRecommendation[]>(
    [],
  );
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [portOwners, setPortOwners] = useState<
    Record<number, PortOwnerInfo | null>
  >({});

  const [customPort, setCustomPort] = useState("");
  const [customChecking, setCustomChecking] = useState(false);
  const [customResult, setCustomResult] = useState<{
    port: number;
    available: boolean;
    owner: PortOwnerInfo | null;
  } | null>(null);
  const [customError, setCustomError] = useState<string | null>(null);

  const loadRecommendations = useCallback(async (selectedPreset: string | null) => {
    setLoading(true);
    setError(null);
    try {
      const data = await recommendPorts(selectedPreset, 6);
      setRecommendations(data);

      const busyPorts = data.filter((rec) => !rec.available);
      if (busyPorts.length > 0) {
        const ownerEntries = await Promise.all(
          busyPorts.map(async (rec) => {
            try {
              const owner = await inspectPortOwner(rec.port);
              return [rec.port, owner] as const;
            } catch {
              return [rec.port, null] as const;
            }
          }),
        );
        setPortOwners(Object.fromEntries(ownerEntries));
      } else {
        setPortOwners({});
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void loadRecommendations(preset);
  }, [preset, loadRecommendations]);

  async function handleCheckCustomPort(e: React.FormEvent) {
    e.preventDefault();
    setCustomError(null);
    setCustomResult(null);

    const parsed = Number.parseInt(customPort.trim(), 10);
    if (!Number.isInteger(parsed) || parsed < 1 || parsed > 65535) {
      setCustomError("Enter a valid port between 1 and 65535.");
      return;
    }

    setCustomChecking(true);
    try {
      const available = await checkPortAvailable(parsed);
      let owner: PortOwnerInfo | null = null;
      if (!available) {
        try {
          owner = await inspectPortOwner(parsed);
        } catch {
          owner = null;
        }
      }
      setCustomResult({ port: parsed, available, owner });
    } catch (err) {
      setCustomError(err instanceof Error ? err.message : String(err));
    } finally {
      setCustomChecking(false);
    }
  }

  return (
    <div className={`port-recommender ${compact ? "port-recommender-compact" : ""}`}>
      <div className="port-recommender-header">
        <div className="preset-pills" role="group" aria-label="Port presets">
          {PRESETS.map((item) => {
            const active = preset === item.value;
            return (
              <button
                key={item.label}
                type="button"
                className={`pill-btn ${active ? "pill-btn-active" : ""}`}
                onClick={() => setPreset(item.value)}
              >
                {item.label}
              </button>
            );
          })}
        </div>
        <button
          type="button"
          className="btn btn-ghost btn-xs"
          onClick={() => void loadRecommendations(preset)}
          disabled={loading}
        >
          {loading ? "Checking..." : "Re-scan"}
        </button>
      </div>

      {error && <div className="inline-error">{error}</div>}

      {loading && recommendations.length === 0 ? (
        <div className="empty-inline">Scanning local ports...</div>
      ) : recommendations.length === 0 ? (
        <div className="empty-inline">No port recommendations available.</div>
      ) : (
        <div className="port-grid">
          {recommendations.map((rec) => {
            const owner = !rec.available ? portOwners[rec.port] : null;
            return (
              <div
                key={rec.port}
                className={`port-card ${rec.available ? "port-card-available" : "port-card-busy"}`}
              >
                <div className="port-card-top">
                  <span className="mono port-number">:{rec.port}</span>
                  <span
                    className={`badge ${rec.available ? "badge-emerald" : "badge-rose"}`}
                  >
                    {rec.available ? "Available" : "In Use"}
                  </span>
                </div>
                <div className="port-card-label">{rec.label}</div>
                <div className="port-card-reason">{rec.reason}</div>
                {owner && (
                  <div className="port-card-owner mono">
                    Used by {owner.processName} (PID {owner.pid})
                  </div>
                )}
                {onSelectPort && (
                  <button
                    type="button"
                    className="btn btn-secondary btn-xs port-use-btn"
                    onClick={() => onSelectPort(rec.port)}
                  >
                    Use :{rec.port}
                  </button>
                )}
              </div>
            );
          })}
        </div>
      )}

      <form className="custom-port-form" onSubmit={handleCheckCustomPort}>
        <label className="custom-port-label" htmlFor="custom-port-input">
          Test Custom Port
        </label>
        <div className="custom-port-row">
          <input
            id="custom-port-input"
            type="number"
            min={1}
            max={65535}
            placeholder="e.g. 15432"
            value={customPort}
            onChange={(e) => setCustomPort(e.target.value)}
            className="input mono"
          />
          <button
            type="submit"
            className="btn btn-secondary btn-sm"
            disabled={customChecking}
          >
            {customChecking ? "Checking..." : "Check Port"}
          </button>
        </div>
        {customError && <div className="inline-error">{customError}</div>}
        {customResult && (
          <div className="custom-port-result">
            <span className="mono">:{customResult.port}</span>
            <span
              className={`badge ${customResult.available ? "badge-emerald" : "badge-rose"}`}
            >
              {customResult.available ? "Available" : "In Use"}
            </span>
            {!customResult.available && customResult.owner && (
              <span className="port-owner-info mono">
                Used by {customResult.owner.processName} (PID{" "}
                {customResult.owner.pid})
              </span>
            )}
            {onSelectPort && customResult.available && (
              <button
                type="button"
                className="btn btn-primary btn-xs"
                onClick={() => onSelectPort(customResult.port)}
              >
                Use Port
              </button>
            )}
          </div>
        )}
      </form>
    </div>
  );
}
