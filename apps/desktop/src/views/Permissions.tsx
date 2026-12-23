import { useCallback, useEffect, useState } from "react";
import { ArrowRight, FolderOpen, Warning } from "@phosphor-icons/react";
import { get, post, type Access, type Grants, type Remote, type Settings, type SpaceSummary } from "../lib/api";
import { t } from "../lib/i18n";
import { go } from "../lib/route";
import { ask, Switch, toast } from "../components/ui";
import { openSystemSettings } from "./Door";
import { ASKED } from "./SpacePage";

const PLACES: Record<string, string> = {
  desktop: "el Escritorio",
  documents: "Documentos",
  downloads: "Descargas",
  icloud: "iCloud Drive",
  cloud: "una nube sincronizada",
  volume: "otro disco",
};

const USES: Record<string, [string, string]> = {
  own: ["Datos de Spaces", "Ajustes, permisos, registros y el Python de los spaces."],
  workstudio: ["Ajustes de AI WorkStudio", "Para mostrar los mismos modelos que elegiste ahí."],
  opencue: ["Agentes de OpenCue", "La lista de agentes, para usarlos como modelos."],
  family: ["Turno de la URL de Tailscale", "Qué app de la familia la tiene."],
};

/** Everything Spaces may touch, in one place: the folder, each space, other apps and the outside. */
export function PermissionsSection({ spaces, refresh, onSettings, changeFolder }: { spaces: SpaceSummary[]; refresh: () => void; onSettings: (s: Settings) => void; changeFolder: () => Promise<void> }) {
  const [a, setA] = useState<Access | null>(null);
  const [g, setG] = useState<Grants | null>(null);
  const [r, setR] = useState<Remote | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    const fail = () => {};
    await Promise.all([get<Access>("/api/access").then(setA, fail), get<Grants>("/api/approvals").then(setG, fail), get<Remote>("/api/remote").then(setR, fail)]);
  }, []);
  useEffect(() => {
    void load();
    const id = setInterval(load, 3000);
    return () => clearInterval(id);
  }, [load]);

  const act = async (f: () => Promise<unknown>) => {
    setBusy(true);
    try {
      await f();
    } catch (e) {
      toast((e as Error).message, true);
    } finally {
      setBusy(false);
      void load();
      refresh();
    }
  };
  const set = (s: SpaceSummary, p: { network?: boolean; docker?: boolean }) =>
    act(async () => {
      await post(`/api/spaces/${s.slug}/permissions`, p);
      if (s.state.status === "running") toast(t("Reiniciá el space para aplicar el cambio."));
    });
  const move = async (to: string) => {
    const ok = await ask(t("¿Mover tu carpeta a {to}?", { to }), {
      detail: t("Se mueve entera, con todos tus spaces, y se detienen los que estén corriendo. Los de Python preparan su entorno de nuevo la próxima vez."),
      ok: t("Mover"),
    });
    if (!ok) return;
    await act(async () => {
      await post("/api/folder/move", { path: to });
      onSettings(await get<Settings>("/api/settings"));
      toast(t("Carpeta cambiada"));
    });
  };

  const f = a?.folder;
  const mac = a?.platform === "macos";
  return (
    <>
      <section className="set-sec">
        <h2 className="h2">{t("Carpeta de los spaces")}</h2>
        {f && (
          <div className="card">
            <div className="set-row">
              <FolderOpen size={22} />
              <div className="txt">
                <b className="mono">{f.path}</b>
                <span className={f.status === "denied" ? "err-text" : ""}>
                  {f.status === "ok" ? t("Spaces puede leer y escribir acá.") : f.status === "waiting" ? t("macOS está esperando tu respuesta en el aviso.") : t("macOS no deja entrar a Spaces.")}
                </span>
              </div>
              {f.status === "denied" && (
                <button className="btn" disabled={busy} onClick={() => act(() => post("/api/access/retry"))}>
                  {t("Volver a probar")}
                </button>
              )}
              <button className="btn" onClick={() => changeFolder().then(load)}>
                {t("Cambiar…")}
              </button>
            </div>
            {f.place && (
              <div className="set-row">
                <Warning size={22} />
                <div className="txt">
                  <b>{t("Está en {place}, donde macOS pide permiso", { place: t(PLACES[f.place] ?? f.place) })}</b>
                  <span>{t("Puede volver a preguntar cuando actualizás Spaces. En {to} no pregunta.", { to: f.quiet ?? "" })}</span>
                </div>
                {f.quiet && f.status === "ok" && (
                  <button className="btn primary" disabled={busy} onClick={() => move(f.quiet!)}>
                    {t("Mover ahí")}
                  </button>
                )}
              </div>
            )}
            {mac && (
              <div className="set-row">
                <div className="txt">
                  <b>{t("Permisos de macOS")}</b>
                  <span>{t("Archivos y carpetas, en Privacidad y seguridad. Ahí ves lo que le diste a Spaces y lo podés sacar.")}</span>
                </div>
                <button className="btn" onClick={openSystemSettings}>
                  {t("Abrir Ajustes del Sistema")}
                </button>
              </div>
            )}
          </div>
        )}
      </section>

      <section className="set-sec">
        <h2 className="h2">{t("Lo que puede cada space")}</h2>
        <p className="muted">{t("Todos ven solo su carpeta. Internet y Docker los decidís vos: una IA solo los puede pedir.")}</p>
        {g?.pending.map((p) => (
          <div key={p.id} className="banner" style={{ margin: "12px 0 0" }}>
            <Warning size={20} />
            <div className="txt">
              <b>
                {spaces.find((s) => s.slug === p.slug)?.name ?? p.slug}: {t(ASKED[p.kind] ?? p.kind)}
              </b>
              {p.reason && <div className="small muted">{p.reason}</div>}
            </div>
            <button className="btn sm" disabled={busy} onClick={() => act(() => post(`/api/approvals/${p.id}`, { approve: false }))}>
              {t("Rechazar")}
            </button>
            <button className={`btn sm ${p.kind === "delete" ? "danger" : "primary"}`} disabled={busy} onClick={() => act(() => post(`/api/approvals/${p.id}`, { approve: true }))}>
              {p.kind === "delete" ? t("Borrar") : t("Aprobar")}
            </button>
          </div>
        ))}
        <div className="card">
          {spaces.length === 0 && (
            <div className="set-row">
              <span className="muted">{t("Todavía no hay spaces")}</span>
            </div>
          )}
          {spaces.map((s) => {
            const own = g?.grants[s.slug];
            return (
              <div key={s.slug} className="set-row">
                <div className="txt">
                  <b>{s.name ?? s.slug}</b>
                  <span>
                    {t("Modelos")}: {s.models?.join(", ") || t("ninguno")}
                    {s.asks_network && !own?.network && `. ${t("Su space.json pide internet.")}`}
                  </span>
                </div>
                {s.type === "docker" && (
                  <span className="with">
                    Docker
                    <Switch label={`${s.name}: Docker`} on={!!own?.docker} disabled={busy || !g} onChange={(v) => set(s, { docker: v })} />
                  </span>
                )}
                {!s.error && (
                  <span className="with">
                    Internet
                    <Switch label={`${s.name}: Internet`} on={!!own?.network} disabled={busy || !g} onChange={(v) => set(s, { network: v })} />
                  </span>
                )}
              </div>
            );
          })}
        </div>
      </section>

      <section className="set-sec">
        <h2 className="h2">{t("Otras carpetas que usa Spaces")}</h2>
        <p className="muted">{t("Ninguna está en Escritorio, Documentos ni Descargas.")}</p>
        <div className="card">
          {a?.places.map((p) => (
            <div key={p.id} className="set-row">
              <div className="txt">
                <b>{t(USES[p.id]?.[0] ?? p.id)}</b>
                <span>{t(USES[p.id]?.[1] ?? "")} </span>
                <div className="mono muted">{p.path}</div>
              </div>
              <span className="small">{!p.exists ? t("No está en esta compu") : p.writes ? t("Lee y escribe") : t("Solo lee")}</span>
            </div>
          ))}
        </div>
      </section>

      <section className="set-sec">
        <h2 className="h2">{t("Acceso desde afuera")}</h2>
        <div className="card">
          <div className="set-row">
            <div className="txt">
              <b>{r?.enabled ? t("Prendido: se llega por URL") : t("Apagado: solo esta compu")}</b>
              <span>{r?.enabled ? (r.read_only ? t("Solo lectura") : t("Lectura y escritura")) : t("Ninguna IA de la nube llega a tus spaces.")}</span>
            </div>
            <button className="btn" onClick={() => go("/settings/connect")}>
              {t("Configurar")}
              <ArrowRight size={15} />
            </button>
          </div>
        </div>
      </section>
    </>
  );
}
