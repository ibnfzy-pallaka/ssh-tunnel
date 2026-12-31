export type ForwardKind = "local" | "remote" | "dynamic";

export interface ForwardRule {
  kind: ForwardKind;
  bindAddress: string | null;
  localPort: number;
  remoteHost: string | null;
  remotePort: number | null;
}

export interface ExtraDirective {
  key: string;
  value: string;
}

export interface SshHostEntry {
  host: string;
  hostName: string | null;
  user: string | null;
  port: number | null;
  identityFile: string | null;
  proxyJump: string | null;
  serverAliveInterval: number | null;
  serverAliveCountMax: number | null;
  forwards: ForwardRule[];
  extraDirectives: ExtraDirective[];
  isWildcard: boolean;
  sourceFile: string | null;
}

export interface HostMetadata {
  alias: string | null;
  group: string | null;
  favorite: boolean;
  autoReconnect: boolean;
  notes: string | null;
}

export type TunnelStatusKind =
  | "disconnected"
  | "connecting"
  | "connected"
  | "error";

export interface PendingAuthPrompt {
  id: string;
  host: string;
  prompt: string;
  isSecret: boolean;
}

export interface TunnelRuntime {
  host: string;
  status: TunnelStatusKind;
  pid: number | null;
  startedAt: number | null;
  lastError: string | null;
  logs: string[];
  command: string | null;
  listeningPorts: number[];
  pendingPrompt: PendingAuthPrompt | null;
  reconnectAttempts: number;
}

export interface ConfigSnapshot {
  configPath: string;
  exists: boolean;
  hash: string;
  hosts: SshHostEntry[];
  backups: string[];
}

export interface PortRecommendation {
  port: number;
  available: boolean;
  label: string;
  reason: string;
}

export interface HostDashboardItem {
  entry: SshHostEntry;
  metadata: HostMetadata;
  runtime: TunnelRuntime;
}

export interface SaveHostPayload {
  originalHost: string | null;
  expectedHash: string | null;
  entry: SshHostEntry;
  metadata: HostMetadata;
}

export interface ConfigDiffPreview {
  before: string;
  after: string;
  changed: boolean;
}

export interface PortOwnerInfo {
  port: number;
  pid: number;
  processName: string;
  user: string;
}

export interface SshKeyInfo {
  path: string;
  name: string;
  hasPublicKey: boolean;
  inAgent: boolean;
  fingerprint: string | null;
}

export interface DashboardPayload {
  snapshot: ConfigSnapshot;
  items: HostDashboardItem[];
  sshKeys: string[];
  sshKeyInfos: SshKeyInfo[];
  launchAtLogin: boolean;
}
