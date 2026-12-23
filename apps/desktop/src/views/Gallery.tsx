import { useMemo, useState } from "react";
import { MagnifyingGlass, Play, Plus, ShieldWarning, Stop } from "@phosphor-icons/react";
import { post, type SpaceSummary, type Status } from "../lib/api";
import { t } from "../lib/i18n";
import { Cartridge, plugged, SpaceIcon, State, toast } from "../components/ui";
import { go } from "../lib/route";

const TYPES: Record<string, string> = { static: "Página web", gradio: "Gradio", streamlit: "Streamlit", node: "Node", docker: "Docker", tool: "Herramienta" };

export function Gallery({ spaces, status, onNew, refresh }: { spaces: SpaceSummary[]; status: Status; onNew: () => void; refresh: () => void }) {
  const [q, setQ] = useState("");
  const [busy, setBusy] = useState<Record<string, boolean>>({});
  const shown = useMemo(() => {
    const s = q.trim().toLowerCase();
    return s ? spaces.filter((x) => `${x.name} ${x.description} ${x.type}`.toLowerCase().includes(s)) : spaces;
  }, [spaces, q]);
  const pending = spaces.filter((s) => s.pending > 0);

  const act = async (s: SpaceSummary, what: "run" | "stop") => {
    setBusy((b) => ({ ...b, [s.slug]: true }));
    try {
      await post(`/api/spaces/${s.slug}/${what}`);
    } catch (e) {
      const m = (e as Error).message;
      if (m.startsWith("needs_approval")) {
        toast(t("Este space necesita tu permiso: abrilo para verlo."), true);
        go(`/s/${s.slug}/permissions`);
      } else {
        toast(m, true);
      }
    } finally {
      setBusy((b) => ({ ...b, [s.slug]: false }));
      refresh();
    }
  };

  const running = spaces.filter((s) => s.state.status === "running").length;
  const count = [spaces.length === 1 ? t("1 en el estante") : t("{n} en el estante", { n: spaces.length }), running === 1 ? t("1 corriendo") : t("{n} corriendo", { n: running })].join(", ");
  const free = (
    <div className="slot">
      <button className="free" onClick={onNew}>
        <Plus size={20} />
        {t("Nuevo space")}
      </button>
      <div className="plank">
        <span className="state stopped">{t("Lugar libre")}</span>
      </div>
    </div>
  );

  return (
    <div className="page">
      <div className="head">
        <div>
          <h1 className="h1">{t("Tus spaces")}</h1>
          {spaces.length > 0 && <p className="lead">{count}.</p>}
        </div>
        <span className="spacer" />
        {spaces.length > 0 && (
          <div className="search">
            <MagnifyingGlass size={16} />
            <input className="input" type="search" aria-label={t("Buscar")} placeholder={t("Buscar")} value={q} onChange={(e) => setQ(e.target.value)} />
          </div>
        )}
        {spaces.length > 0 && (
          <button className="btn primary" onClick={onNew}>
            <Plus size={16} />
            {t("Nuevo space")}
          </button>
        )}
      </div>

      {status.sandbox.native_missing && (
        <div className="banner bad">
          <ShieldWarning size={20} />
          <span className="txt">
            {status.sandbox.native === "bubblewrap"
              ? t("Falta bubblewrap (bwrap) para aislar los spaces. Instalalo con el gestor de paquetes o elegí Docker en Ajustes.")
              : t("El aislamiento de este sistema no está disponible: elegí Docker en Ajustes.")}
          </span>
        </div>
      )}

      {pending.map((s) => (
        <div className="banner" key={s.slug}>
          <ShieldWarning size={20} />
          <span className="txt">{t("«{name}» te pide un permiso.", { name: s.name })}</span>
          <button className="btn sm" onClick={() => go(`/s/${s.slug}/permissions`)}>
            {t("Revisar")}
          </button>
        </div>
      ))}

      {spaces.length === 0 ? (
        <div className="empty">
          <div className="say">
            <h2 className="h2">{t("El estante está vacío")}</h2>
            <p>{t("Creá uno con una plantilla, o pedíselo a tu IA: conectá Spaces en Ajustes → Usar con otra IA y decile «haceme un space que…».")}</p>
            <div className="row wrap">
              <button className="btn primary" onClick={onNew}>
                <Plus size={16} />
                {t("Crear el primero")}
              </button>
              <button className="btn" onClick={() => go("/settings/connect")}>
                {t("Conectar una IA")}
              </button>
            </div>
          </div>
          {free}
        </div>
      ) : shown.length === 0 ? (
        <p className="lead">{t("Ningún space coincide con «{q}».", { q: q.trim() })}</p>
      ) : (
        <div className="shelves">
          {shown.map((s) => {
            const st = s.state.status;
            const on = plugged(st);
            const name = s.name ?? s.slug;
            return (
              <div key={s.slug} className="slot">
                <Cartridge on={on}>
                  <button className="name" onClick={() => go(`/s/${s.slug}`)} title={name}>
                    {name}
                  </button>
                  <div className={`desc${s.error ? " err-text" : ""}`}>{s.error || s.description || t("Sin descripción")}</div>
                  <div className="kind">
                    <SpaceIcon name={s.icon} size={16} />
                    {t(TYPES[s.type] ?? s.type ?? "")}
                    {s.pending > 0 && (
                      <span className="ask">
                        <ShieldWarning size={15} />
                        {t("Permiso")}
                      </span>
                    )}
                  </div>
                </Cartridge>
                <div className="plank">
                  <State status={st} />
                  {on ? (
                    <button className="btn" disabled={busy[s.slug]} aria-label={`${t("Detener")}: ${name}`} onClick={() => act(s, "stop")}>
                      <Stop size={14} weight="fill" />
                      {t("Detener")}
                    </button>
                  ) : (
                    <button className="btn" disabled={busy[s.slug]} aria-label={`${s.type === "tool" ? t("Preparar") : t("Ejecutar")}: ${name}`} onClick={() => act(s, "run")}>
                      <Play size={14} weight="fill" />
                      {s.type === "tool" ? t("Preparar") : t("Ejecutar")}
                    </button>
                  )}
                </div>
              </div>
            );
          })}
          {free}
        </div>
      )}
    </div>
  );
}
