import { useCallback, useEffect, useState } from "react";
import { FolderOpen, ArrowClockwise, CheckCircle, XCircle, ArrowSquareOut } from "@phosphor-icons/react";
import { get, post, put, type Model, type Remote, type Settings, type SpaceSummary, type Status } from "../lib/api";
import { t } from "../lib/i18n";
import { go } from "../lib/route";
import { ask, CopyLine, Seg, Switch, Tabs, toast } from "../components/ui";
import { PermissionsSection } from "./Permissions";

type Tab = "general" | "permissions" | "models" | "connect";

export function SettingsView({ status, settings, spaces, tab: asked, onSettings, refresh }: { status: Status; settings: Settings; spaces: SpaceSummary[]; tab?: string; onSettings: (s: Settings) => void; refresh: () => void }) {
  const save = async (patch: Partial<Settings>) => {
    try {
      onSettings(await put<Settings>("/api/settings", patch));
    } catch (e) {
      toast((e as Error).message, true);
    }
  };
  const changeFolder = async () => {
    const r = await post<{ path: string | null }>("/api/pick-folder");
    if (!r.path) return;
    if (status.running > 0 && !(await ask(t("¿Cambiar de carpeta?"), { detail: t("Se detienen los spaces que están corriendo."), ok: t("Cambiar") }))) return;
    try {
      await post("/api/folder", { path: r.path });
      onSettings(await get<Settings>("/api/settings"));
      refresh();
      toast(t("Carpeta cambiada"));
    } catch (e) {
      toast((e as Error).message, true);
    }
  };

  const tabs: [Tab, string, number?][] = [
    ["general", t("General")],
    ["permissions", t("Permisos"), spaces.reduce((n, s) => n + s.pending, 0)],
    ["models", t("Modelos")],
    ["connect", t("Usar con otra IA")],
  ];
  const tab = tabs.find(([k]) => k === asked)?.[0] ?? "general";

  return (
    <div className="page set">
      <h1 className="h1" style={{ marginBottom: 18 }}>{t("Ajustes")}</h1>
      <Tabs value={tab} options={tabs} onChange={(k) => go(k === "general" ? "/settings" : `/settings/${k}`)} />
      <div style={{ height: 10 }} />

      {tab === "permissions" && <PermissionsSection spaces={spaces} refresh={refresh} onSettings={onSettings} changeFolder={changeFolder} />}
      {tab === "models" && <ModelsSection settings={settings} save={save} />}
      {tab === "connect" && <McpSection />}
      {tab === "general" && (
        <>

      <section className="set-sec">
        <h2 className="h2">{t("General")}</h2>
        <div className="card">
          <div className="set-row">
            <div className="txt">
              <b>{t("Carpeta de los spaces")}</b>
              <span className="mono">{settings.spaces_dir}</span>
            </div>
            <button className="btn" onClick={changeFolder}>
              <FolderOpen size={15} />
              {t("Cambiar…")}
            </button>
          </div>
          <div className="set-row">
            <div className="txt">
              <b>{t("Idioma")}</b>
            </div>
            <Seg
              value={settings.language}
              options={[
                ["system", t("Sistema")],
                ["es", "Español"],
                ["en", "English"],
              ]}
              onChange={(v) => save({ language: v })}
            />
          </div>
          <div className="set-row">
            <div className="txt">
              <b>{t("Tema")}</b>
              <span>{t("Claro, oscuro o el del sistema.")}</span>
            </div>
            <Seg
              value={settings.theme}
              options={[
                ["system", t("Sistema")],
                ["light", t("Claro")],
                ["dark", t("Oscuro")],
              ]}
              onChange={(v) => save({ theme: v })}
            />
          </div>
        </div>
      </section>

      <section className="set-sec">
        <h2 className="h2">{t("Aislamiento")}</h2>
        <p className="muted">{t("Cómo corren los spaces. Siempre ven solo su carpeta; internet y Docker van con tu permiso.")}</p>
        <div className="card">
          <div className="set-row">
            <div className="txt">
              <b>{t("Modo")}</b>
              <span>
                {t("Automático usa el aislamiento del sistema ({x}). Docker corre los spaces de Python y Node en contenedores.", {
                  x: status.sandbox.native === "sandbox-exec" ? t("el sandbox de macOS") : status.sandbox.native === "bubblewrap" ? "bubblewrap" : status.sandbox.native === "appcontainer" ? "AppContainer" : status.sandbox.native,
                })}
              </span>
              {status.sandbox.native_missing && <span className="err-text"> {t("No disponible en esta compu: {x}.", { x: status.sandbox.native_missing })}</span>}
            </div>
            <Seg
              value={settings.isolation}
              options={[
                ["auto", t("Automático")],
                ["docker", "Docker"],
              ]}
              onChange={(v) => save({ isolation: v })}
            />
          </div>
          <div className="set-row">
            <div className="txt">
              <b>{t("Herramientas")}</b>
              <span>{t("Lo que usan los distintos tipos de space.")}</span>
            </div>
            <div className="models">
              {Object.entries(status.tools).map(([k, ok]) => (
                <span key={k} className={`chip${ok ? " local" : ""}`}>
                  {ok ? <CheckCircle size={12} weight="fill" /> : <XCircle size={12} />}
                  {k}
                </span>
              ))}
            </div>
          </div>
        </div>
      </section>

      <section className="set-sec">
        <h2 className="h2">{t("Acerca de")}</h2>
        <div className="card">
          <div className="set-row">
            <div className="txt">
              <b>Spaces {status.version}</b>
              <span>{t("Parte de la familia AI WorkStudio. Para actualizar: `spaces update` en la terminal.")}</span>
            </div>
            <a className="btn" href="https://github.com/Lautaro005/Spaces" target="_blank" rel="noreferrer">
              <ArrowSquareOut size={15} />
              GitHub
            </a>
          </div>
        </div>
      </section>
        </>
      )}
    </div>
  );
}

function ModelsSection({ settings, save }: { settings: Settings; save: (p: Partial<Settings>) => Promise<void> }) {
  const [models, setModels] = useState<Model[] | null>(null);
  const [ollama, setOllama] = useState(settings.ollama_url);
  const [llama, setLlama] = useState(settings.llamacpp_url);
  const load = useCallback(() => {
    setModels(null);
    void get<Model[]>("/api/models").then(setModels).catch(() => setModels([]));
  }, []);
  useEffect(load, [load]);
  const groups = new Map<string, Model[]>();
  for (const m of models ?? []) groups.set(m.group, [...(groups.get(m.group) ?? []), m]);
  return (
    <section className="set-sec">
      <h2 className="h2">{t("Modelos")}</h2>
      <p className="muted">
        {t("Los mismos que AI WorkStudio (lee sus modelos ocultos y propios). Un space solo usa los que su space.json permite, por la API local de Spaces: nunca ve tus claves.")}
      </p>
      <div className="card">
        <div className="set-row">
          <div className="txt col" style={{ gap: 10 }}>
            {models === null && <span className="muted">{t("Buscando modelos…")}</span>}
            {models?.length === 0 && <span className="muted">{t("No encontré modelos. Abrí Ollama o llama.cpp, o instalá Claude Code, Codex o Gemini CLI.")}</span>}
            {[...groups.entries()].map(([g, ms]) => (
              <div key={g}>
                <div className="label">{g}</div>
                <div className="models">
                  {ms.map((m) => (
                    <span key={m.id} className={`chip${m.local ? " local" : ""}`} title={m.id}>
                      {m.name}
                    </span>
                  ))}
                </div>
              </div>
            ))}
          </div>
          <button className="icon-btn" onClick={load} title={t("Actualizar")} aria-label={t("Actualizar")}>
            <ArrowClockwise size={16} />
          </button>
        </div>
        <div className="set-row">
          <div className="txt">
            <b>Ollama</b>
            <span>{t("Vacío = automático (127.0.0.1:11434).")}</span>
          </div>
          <input className="input mono" aria-label="Ollama" value={ollama} placeholder="http://127.0.0.1:11434" onChange={(e) => setOllama(e.target.value)} onBlur={() => ollama !== settings.ollama_url && save({ ollama_url: ollama })} />
        </div>
        <div className="set-row">
          <div className="txt">
            <b>llama.cpp</b>
            <span>{t("Vacío = automático (la app de WorkStudio en 9931 o llama-server en 8080).")}</span>
          </div>
          <input className="input mono" aria-label="llama.cpp" value={llama} placeholder="http://127.0.0.1:9931" onChange={(e) => setLlama(e.target.value)} onBlur={() => llama !== settings.llamacpp_url && save({ llamacpp_url: llama })} />
        </div>
      </div>
    </section>
  );
}

/** Display name of an app of the family that can hold the Tailscale URL. */
const APP_NAMES: Record<string, string> = { brain: "brain", spaces: "Spaces", openblocks: "OpenBlocks", lumina: "Lumina", workstudio: "AI WorkStudio" };

const MODES: [Remote["mode"], string][] = [
  ["tailscale", "Tailscale Funnel"],
  ["ngrok", "ngrok"],
  ["quick", "Cloudflare"],
  ["named", "Cloudflare (nombre)"],
];

function McpSection() {
  const [info, setInfo] = useState<{ command: string; args: string[] } | null>(null);
  const [r, setR] = useState<Remote | null>(null);
  const [test, setTest] = useState<{ ok: boolean; code?: string; tools?: number; detail?: string } | null>(null);
  const [token, setToken] = useState("");
  const load = useCallback(() => {
    void get<Remote>("/api/remote").then(setR);
  }, []);
  useEffect(() => {
    void get<{ command: string; args: string[] }>("/api/mcp").then(setInfo);
    load();
    const id = setInterval(load, 3000);
    return () => clearInterval(id);
  }, [load]);
  const conf = async (patch: Record<string, unknown>) => {
    try {
      setR(await put<Remote>("/api/remote", patch));
    } catch (e) {
      const msg = (e as Error).message;
      const kept = msg.startsWith("funnel_kept:") ? msg.slice("funnel_kept:".length) : "";
      toast(kept ? t("{app} no soltó la URL de Tailscale (puede ser una versión vieja). Apagá su acceso por URL a mano y volvé a probar.", { app: APP_NAMES[kept] ?? t("La otra app") }) : msg, true);
      load();
    }
  };
  const openWorkStudio = () => post("/api/workstudio/open").catch((e: Error) => toast(e.message, true));
  const takenBy = r?.fatal.startsWith("funnel_taken:") ? r.fatal.slice("funnel_taken:".length) : "";
  const takenName = APP_NAMES[takenBy] ?? takenBy;
  const snippet = info ? JSON.stringify({ mcpServers: { spaces: { command: info.command, args: info.args } } }, null, 2) : "";
  const missing: Record<string, string> = {
    no_tailscale: t("Instalá Tailscale e iniciá sesión."),
    no_ngrok: t("Instalá ngrok y cargá tu token."),
    no_cloudflared: t("Falta cloudflared: Spaces lo puede bajar."),
  };
  return (
    <section className="set-sec">
      <h2 className="h2">{t("Usar con otra IA")}</h2>
      <p className="muted">{t("Spaces es un servidor MCP: tu IA puede crear, editar, ejecutar, probar y usar tus spaces.")}</p>
      <div className="card">
        <div className="set-row">
          <div className="txt col" style={{ gap: 8 }}>
            <b>{t("En esta compu (stdio)")}</b>
            <span>{t("Para Claude Desktop, Claude Code, Codex, Cursor… AI WorkStudio ya lo trae.")}</span>
            {info && <CopyLine text={`${info.command} mcp`} />}
            {info && <CopyLine text={snippet} label={t("Configuración JSON (mcpServers)")} />}
          </div>
        </div>
        {r && (
          <div className="set-row">
            <div className="txt col" style={{ gap: 10 }}>
              <div className="row">
                <b>{t("Por URL (agentes en la nube)")}</b>
                <span className="spacer" />
                <Switch label={t("Por URL (agentes en la nube)")} on={r.enabled} onChange={(v) => conf({ enabled: v })} />
              </div>
              <span>{t("Publica el MCP con un túnel y un token secreto en la URL. Para Claude.ai, ChatGPT y otros en la web.")}</span>
              {r.workstudio && (
                <div className="tip">
                  <span>
                    <b>{t("Recomendado: conectá con AI WorkStudio.")}</b>{" "}
                    {t("Su URL trae Spaces, brain y el resto de la familia juntos, así tu IA se conecta una sola vez y no app por app. En WorkStudio: MCP → Usar con otra IA → Acceso por URL.")}
                  </span>
                  <button className="btn sm" onClick={openWorkStudio}>
                    {t("Abrir WorkStudio")}
                  </button>
                </div>
              )}
              {!r.enabled && r.displaced_by && (
                <span className="err-text">
                  {t("{app} tomó la URL de Tailscale, así que el acceso por URL de Spaces se apagó: Tailscale da una sola URL por compu.", { app: APP_NAMES[r.displaced_by] ?? r.displaced_by })}
                  {r.displaced_by === "workstudio" && ` ${t("Tu IA llega a Spaces con la URL de WorkStudio.")}`}
                </span>
              )}
              <Seg value={r.mode} options={MODES.map(([k, l]) => [k, t(l)])} onChange={(v) => conf({ mode: v })} />
              {r.mode === "ngrok" && (
                <div className="row">
                  <input className="input mono" aria-label={t("Token de ngrok")} placeholder={r.has_ngrok_token ? t("Token guardado") : t("Token de ngrok")} value={token} onChange={(e) => setToken(e.target.value)} />
                  <button className="btn" onClick={() => conf({ ngrok_authtoken: token }).then(() => setToken(""))} disabled={!token}>
                    {t("Guardar")}
                  </button>
                </div>
              )}
              {r.mode === "named" && (
                <div className="row">
                  <input className="input mono" aria-label={t("Token del túnel")} placeholder={r.has_tunnel_token ? t("Token guardado") : t("Token del túnel")} value={token} onChange={(e) => setToken(e.target.value)} />
                  <input className="input mono" aria-label={t("Dominio")} placeholder="spaces.example.com" defaultValue={r.hostname} onBlur={(e) => e.target.value !== r.hostname && conf({ hostname: e.target.value })} />
                  <button className="btn" onClick={() => conf({ tunnel_token: token }).then(() => setToken(""))} disabled={!token}>
                    {t("Guardar")}
                  </button>
                </div>
              )}
              {r.mode === "tailscale" && !takenBy && (
                <span className="muted tiny">{t("La URL de Tailscale no lleva puerto y hay una sola por compu: la usa una app de la familia a la vez. Si otra la tiene, Spaces te pregunta antes de tomarla.")}</span>
              )}
              {r.enabled && takenBy && (
                <div className="col" style={{ gap: 8 }}>
                  <span className="err-text">
                    {takenBy === "other"
                      ? t("La URL de Tailscale (el puerto 443) la usa otro programa, y Tailscale da una sola por compu. Apagalo o usá ngrok o Cloudflare.")
                      : takenBy === "workstudio"
                        ? t("La URL de Tailscale la usa AI WorkStudio, que ya incluye a Spaces: conectá tu IA con la URL de WorkStudio y listo. Si igual la querés en Spaces, WorkStudio deja de publicar la suya.")
                        : t("La URL de Tailscale la usa {app}, y Tailscale da una sola por compu. Si la usás en Spaces, {app} deja de publicar la suya. Mejor: conectá las dos por AI WorkStudio.", { app: takenName })}
                  </span>
                  {takenBy !== "other" && (
                    <div className="row wrap">
                      <button className="btn sm" onClick={() => conf({ takeover: true })}>
                        {t("Usar en Spaces (dar de baja la de {app})", { app: takenName })}
                      </button>
                      {takenBy === "workstudio" ? (
                        <button className="btn sm ghost" onClick={() => conf({ enabled: false })}>
                          {t("Seguir con WorkStudio")}
                        </button>
                      ) : (
                        r.workstudio && (
                          <button className="btn sm ghost" onClick={openWorkStudio}>
                            {t("Conectar por WorkStudio")}
                          </button>
                        )
                      )}
                    </div>
                  )}
                </div>
              )}
              {r.missing && <span className="err-text">{missing[r.missing] ?? r.missing}</span>}
              {r.missing === "no_cloudflared" && (
                <button className="btn sm" disabled={r.installing} onClick={() => post("/api/remote/install").then(load)}>
                  {r.installing ? t("Bajando…") : t("Bajar cloudflared")}
                </button>
              )}
              {r.action_url && (
                <a className="btn sm" href={r.action_url} target="_blank" rel="noreferrer">
                  {t("Activar en Tailscale")}
                </a>
              )}
              {((r.fatal && !takenBy) || r.error) && <span className="err-text">{(!takenBy && r.fatal) || r.error}</span>}
              {r.enabled && !r.url && !r.missing && !r.fatal && <span className="muted">{t("Abriendo el túnel…")}</span>}
              {r.url && (
                <>
                  <CopyLine text={r.url} />
                  <div className="row wrap">
                    <span className="chip local">{r.read_only ? t("Solo lectura") : t("Lectura y escritura")}</span>
                    <span className="spacer" />
                    <button
                      className="btn sm"
                      onClick={async () => {
                        setTest(null);
                        setTest(await post("/api/remote/test", { url: r.url }));
                      }}
                    >
                      {t("Probar la URL")}
                    </button>
                    <button
                      className="btn sm ghost"
                      onClick={async () => {
                        if (await ask(t("¿Generar una URL nueva?"), { detail: t("La URL de ahora deja de funcionar."), ok: t("Generar") })) setR(await post("/api/remote/regenerate"));
                      }}
                    >
                      {t("Nueva URL")}
                    </button>
                  </div>
                  {test && (
                    <span role="status" className={test.ok ? "" : "err-text"}>
                      {test.ok ? t("Funciona: {n} herramientas.", { n: test.tools ?? 0 }) : `${t("No respondió")} (${test.code}) ${test.detail ?? ""}`}
                    </span>
                  )}
                </>
              )}
              <div className="row small">
                <Switch label={t("Solo lectura")} on={r.read_only} onChange={(v) => conf({ read_only: v })} />
                <span>{t("Solo lectura (las IA de la nube pueden ver y probar, pero no crear, editar ni borrar)")}</span>
              </div>
            </div>
          </div>
        )}
      </div>
    </section>
  );
}
