import { useMemo, useState } from "react";
import { Play, Stop, ArrowSquareOut, MagnifyingGlass, Plus, ShieldWarning } from "@phosphor-icons/react";
import { post, type SpaceSummary, type Status } from "../lib/api";
import { t } from "../lib/i18n";
import { Glyph, StatusChip, toast } from "../components/ui";
import { go } from "../lib/route";

const TYPES: Record<string, string> = { static: "Estático", gradio: "Gradio", streamlit: "Streamlit", node: "Node", docker: "Docker", tool: "Herramienta" };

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

  return (
    <div className="page">
      <div className="head">
        <div>
          <div className="h1">{t("Tus spaces")}</div>
          <p className="lead">{t("Mini apps que corren en tu compu, cada una en su carpeta y aislada del resto.")}</p>
        </div>
        <span className="spacer" />
        {spaces.length > 0 && (
          <div className="row" style={{ width: 260 }}>
            <MagnifyingGlass size={16} className="muted" />
            <input className="input" placeholder={t("Buscar")} value={q} onChange={(e) => setQ(e.target.value)} />
          </div>
        )}
        <button className="btn primary" onClick={onNew}>
          <Plus size={16} weight="bold" />
          {t("Nuevo space")}
        </button>
      </div>

      {status.sandbox.native_missing && (
        <div className="banner clay">
          <ShieldWarning size={20} weight="duotone" />
          <span>
            {status.sandbox.native === "bubblewrap"
              ? t("Falta bubblewrap (bwrap) para aislar los spaces. Instalalo con el gestor de paquetes o elegí Docker en Ajustes.")
              : t("El aislamiento de este sistema no está disponible: elegí Docker en Ajustes.")}
          </span>
        </div>
      )}

      {pending.map((s) => (
        <div className="banner" key={s.slug}>
          <ShieldWarning size={20} weight="duotone" />
          <span>{t("«{name}» te pide un permiso.", { name: s.name })}</span>
          <button className="btn sm" onClick={() => go(`/s/${s.slug}/permissions`)}>
            {t("Revisar")}
          </button>
        </div>
      ))}

      {spaces.length === 0 ? (
        <div className="empty">
          <img className="art" src="/logo.svg" alt="" />
          <div className="h2">{t("Todavía no hay spaces")}</div>
          <p className="muted" style={{ maxWidth: 460 }}>
            {t("Creá uno con una plantilla, o pedíselo a tu IA: conectá Spaces en Ajustes → Usar con otra IA y decile «haceme un space que…».")}
          </p>
          <button className="btn primary" onClick={onNew}>
            <Plus size={16} weight="bold" />
            {t("Crear el primero")}
          </button>
        </div>
      ) : (
        <div className="grid">
          {shown.map((s) => {
            const st = s.state.status;
            const on = st === "running" || st === "starting" || st === "setup";
            return (
              <div key={s.slug} className="card space-card" onClick={() => go(`/s/${s.slug}`)}>
                <div className="top">
                  <Glyph icon={s.icon} type={s.type} />
                  <div style={{ minWidth: 0, flex: 1 }}>
                    <div className="name ellipsis">{s.name}</div>
                    <div className="row" style={{ marginTop: 4, gap: 6 }}>
                      <span className="chip">{t(TYPES[s.type] ?? s.type)}</span>
                      <StatusChip status={st} />
                    </div>
                  </div>
                </div>
                <div className="desc">{s.error ? <span className="err-text">{s.error}</span> : s.description || <span className="muted">{t("Sin descripción")}</span>}</div>
                <div className="row" onClick={(e) => e.stopPropagation()}>
                  {on ? (
                    <button className="btn sm" disabled={busy[s.slug]} onClick={() => act(s, "stop")}>
                      <Stop size={14} weight="fill" />
                      {t("Detener")}
                    </button>
                  ) : (
                    <button className="btn sm olive" disabled={busy[s.slug]} onClick={() => act(s, "run")}>
                      <Play size={14} weight="fill" />
                      {s.type === "tool" ? t("Preparar") : t("Ejecutar")}
                    </button>
                  )}
                  <button className="btn sm ghost" onClick={() => go(`/s/${s.slug}`)}>
                    <ArrowSquareOut size={14} />
                    {t("Abrir")}
                  </button>
                  {s.pending > 0 && <span className="chip mustard">{t("Permiso")}</span>}
                </div>
              </div>
            );
          })}
          <button className="new-card" onClick={onNew}>
            <span className="row">
              <Plus size={18} />
              {t("Nuevo space")}
            </span>
          </button>
        </div>
      )}
    </div>
  );
}
