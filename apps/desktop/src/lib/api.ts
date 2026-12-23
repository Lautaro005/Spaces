// Calls to Spaces' own server. Every change carries `X-Spaces: 1` (the server refuses it otherwise).

export class ApiError extends Error {
  status: number;
  constructor(status: number, message: string) {
    super(message);
    this.status = status;
  }
}

async function req<T>(method: string, path: string, body?: unknown, raw?: BodyInit): Promise<T> {
  const headers: Record<string, string> = {};
  if (method !== "GET") headers["X-Spaces"] = "1";
  if (body !== undefined) headers["Content-Type"] = "application/json";
  const r = await fetch(path, { method, headers, body: raw ?? (body === undefined ? undefined : JSON.stringify(body)) });
  const text = await r.text();
  let data: unknown = null;
  try {
    data = text ? JSON.parse(text) : null;
  } catch {
    data = text;
  }
  if (!r.ok) {
    const msg = (data && typeof data === "object" && "error" in data ? String((data as { error: unknown }).error) : String(data || r.statusText)) || "error";
    throw new ApiError(r.status, msg);
  }
  return data as T;
}

export const get = <T>(p: string) => req<T>("GET", p);
export const post = <T>(p: string, b?: unknown) => req<T>("POST", p, b ?? {});
export const put = <T>(p: string, b: unknown) => req<T>("PUT", p, b);
export const del = <T>(p: string) => req<T>("DELETE", p);
export const upload = <T>(p: string, data: Blob) => req<T>("POST", p, undefined, data);

export type RunState = {
  status: "stopped" | "starting" | "setup" | "running" | "error";
  port: number;
  backend: string;
  network: boolean;
  started: string;
  error: string;
  pid: number;
  url: string;
};

export type SpaceSummary = {
  slug: string;
  name: string;
  description: string;
  type: string;
  icon: string;
  version: string;
  port: number;
  size: number;
  has_tools: boolean;
  pending: number;
  models?: string[];
  /** Its space.json asks for the internet (it counts only once the user allows it). */
  asks_network?: boolean;
  state: RunState;
  error?: string;
};

export type ToolDef = { name: string; description: string; input_schema: Record<string, unknown> };

export type Manifest = {
  schema: number;
  name: string;
  slug: string;
  description: string;
  type: string;
  version: string;
  run: { command: string[]; setup: string[]; port: number; env: Record<string, string> };
  models: string[];
  permissions: { network: boolean };
  tools: ToolDef[];
  icon: string;
  image: string;
  created: string;
  updated: string;
};

export type Request = { id: string; slug: string; kind: "network" | "docker" | "delete"; reason: string; created: string };

export type Grants = { grants: Record<string, { network: boolean; docker: boolean }>; pending: Request[] };

export type SpaceDetail = {
  manifest: Manifest;
  readme: string;
  files: { path: string; size: number; dir: boolean }[];
  state: RunState;
  permissions: { network: boolean; docker: boolean };
  pending: Request[];
  path: string;
  size: number;
  runner: { has_ui: boolean; needs: string[]; label: string; label_en: string } | null;
};

export type Status = {
  app: string;
  version: string;
  platform: string;
  onboarded: boolean;
  spaces_dir: string | null;
  english: boolean;
  running: number;
  models_api_port: number;
  sandbox: { native: string; native_missing: string | null; docker: boolean };
  tools: Record<string, boolean>;
};

export type Settings = {
  spaces_dir: string | null;
  language: "system" | "es" | "en";
  theme: "system" | "light" | "dark";
  isolation: "auto" | "docker";
  ollama_url: string;
  llamacpp_url: string;
  onboarded: boolean;
  english: boolean;
};

/** What Spaces reaches on this computer (Settings → Permissions). */
export type Access = {
  platform: string;
  folder: {
    path: string;
    /** The place macOS asks about that holds it: "desktop", "documents"… */
    place: string | null;
    status: "ok" | "waiting" | "denied";
    /** Where it could live without macOS asking. */
    quiet: string | null;
  } | null;
  places: { id: string; path: string; writes: boolean; exists: boolean }[];
};

export type Template = {
  type: string;
  label: string;
  label_en: string;
  description: string;
  description_en: string;
  icon: string;
  has_ui: boolean;
  needs: string[];
  ready: boolean;
};

export type Model = { id: string; name: string; group: string; local: boolean };

export type Remote = {
  enabled: boolean;
  mode: "tailscale" | "ngrok" | "quick" | "named";
  url: string;
  local_url: string;
  running: boolean;
  listening: boolean;
  missing: string;
  fatal: string;
  error: string;
  action_url: string;
  installing: boolean;
  read_only: boolean;
  keep_awake: boolean;
  /** The app of the family that took the Tailscale URL and so turned this access off. */
  displaced_by: string;
  /** AI WorkStudio is installed: its URL carries Spaces and the rest of the family. */
  workstudio: boolean;
  hostname: string;
  ngrok_domain: string;
  has_ngrok_token: boolean;
  has_tunnel_token: boolean;
  tools: Record<string, boolean>;
  logs: string[];
};

/** Calls one of Spaces' MCP tools from the UI (the same thing an AI does). */
export async function mcpCall(name: string, args: Record<string, unknown>): Promise<{ text: string; isError: boolean }> {
  const r = await post<{ result?: { content: { text: string }[]; isError?: boolean }; error?: { message: string } }>("/api/mcp", {
    jsonrpc: "2.0",
    id: Date.now(),
    method: "tools/call",
    params: { name, arguments: args },
  });
  if (r.error) return { text: r.error.message, isError: true };
  return { text: r.result?.content.map((c) => c.text).join("\n") ?? "", isError: !!r.result?.isError };
}

export function fmtSize(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  if (n < 1024 * 1024 * 1024) return `${(n / 1024 / 1024).toFixed(1)} MB`;
  return `${(n / 1024 / 1024 / 1024).toFixed(2)} GB`;
}
