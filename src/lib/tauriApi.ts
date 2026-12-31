import { invoke } from "@tauri-apps/api/core";
import type {
  ConfigDiffPreview,
  DashboardPayload,
  HostMetadata,
  PortOwnerInfo,
  PortRecommendation,
  SaveHostPayload,
  SshHostEntry,
  SshKeyInfo,
  TunnelRuntime,
} from "../types/ssh";

export async function getDashboard(): Promise<DashboardPayload> {
  return invoke<DashboardPayload>("get_dashboard");
}

export async function saveHost(
  payload: SaveHostPayload,
): Promise<DashboardPayload> {
  return invoke<DashboardPayload>("save_host", { payload });
}

export async function deleteHost(
  host: string,
  expectedHash: string | null,
): Promise<DashboardPayload> {
  return invoke<DashboardPayload>("delete_host", { host, expectedHash });
}

export async function restoreBackup(
  backupName: string,
): Promise<DashboardPayload> {
  return invoke<DashboardPayload>("restore_backup", { backupName });
}

export async function updateMetadata(
  host: string,
  metadata: HostMetadata,
): Promise<DashboardPayload> {
  return invoke<DashboardPayload>("update_metadata", { host, metadata });
}

export async function startTunnel(host: string): Promise<TunnelRuntime> {
  return invoke<TunnelRuntime>("start_tunnel", { host });
}

export async function stopTunnel(host: string): Promise<TunnelRuntime> {
  return invoke<TunnelRuntime>("stop_tunnel", { host });
}

export async function stopAllTunnels(): Promise<void> {
  return invoke<void>("stop_all_tunnels");
}

export async function pollTunnels(): Promise<Record<string, TunnelRuntime>> {
  return invoke<Record<string, TunnelRuntime>>("poll_tunnels");
}

export async function recommendPorts(
  preset: string | null,
  count?: number,
): Promise<PortRecommendation[]> {
  return invoke<PortRecommendation[]>("recommend_ports", { preset, count });
}

export async function checkPortAvailable(port: number): Promise<boolean> {
  return invoke<boolean>("check_port_available", { port });
}

export async function submitAuthPrompt(
  promptId: string,
  secret: string | null,
): Promise<void> {
  return invoke<void>("submit_auth_prompt", { promptId, secret });
}

export async function previewHostDiff(
  originalHost: string | null,
  entry: SshHostEntry,
): Promise<ConfigDiffPreview> {
  return invoke<ConfigDiffPreview>("preview_host_diff", {
    originalHost,
    entry,
  });
}

export async function inspectPortOwner(
  port: number,
): Promise<PortOwnerInfo | null> {
  return invoke<PortOwnerInfo | null>("inspect_port_owner", { port });
}

export async function addSshKeyToAgent(
  keyPath: string,
): Promise<SshKeyInfo[]> {
  return invoke<SshKeyInfo[]>("add_ssh_key_to_agent", { keyPath });
}

export async function getLaunchAtLogin(): Promise<boolean> {
  return invoke<boolean>("get_launch_at_login");
}

export async function setLaunchAtLogin(enabled: boolean): Promise<boolean> {
  return invoke<boolean>("set_launch_at_login", { enabled });
}

export async function connectGroup(
  group: string,
): Promise<Record<string, TunnelRuntime>> {
  return invoke<Record<string, TunnelRuntime>>("connect_group", { group });
}

export async function disconnectGroup(
  group: string,
): Promise<Record<string, TunnelRuntime>> {
  return invoke<Record<string, TunnelRuntime>>("disconnect_group", { group });
}
