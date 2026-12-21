import { useCallback, useEffect, useRef, useState } from "react";
import {
  ArrowLeft, Play, Stop, ArrowClockwise, ArrowSquareOut, FolderOpen, Trash, FloppyDisk, File, Folder, Plugs,
  ShieldCheck, Globe, Cube, Warning,
} from "@phosphor-icons/react";
import { del, fmtSize, get, mcpCall, post, put, type SpaceDetail, type RunState } from "../lib/api";
import { pick, t } from "../lib/i18n";
import { go } from "../lib/route";
import { ask, Glyph, Markdown, StatusChip, Switch, toast } from "../components/ui";

type Tab = "app" | "tools" | "logs" | "files" | "manifest" | "permissions";

export function SpacePage({ slug, tab: initial, refresh }: { slug: string; tab?: string; refresh: () => void }) {
  const [d, setD] = useState<SpaceDetail | null>(null);
  const [err, setErr] = useState("");
  const [busy, setBusy] = useState(false);
  const [tab, setTab] = useState<Tab>((initial as Tab) || "app");

  const load = useCallback(async () => {
    try {
      setD(await get<SpaceDetail>(`/api/spaces/${slug}`));
      setErr("");
    } catch (e) {
      setErr((e as Error).message);
    }
  }, [slug]);

  useEffect(() => {
    void load();
    const id = setInterval(load, 2500);
    return () => clearInterval(id);
  }, [load]);

  useEffect(() => {
    if (initial) setTab(initial as Tab);
  }, [initial]);

  if (err && !d) {
    return (
      <div className="page">
        <button className="btn ghost" onClick={() => go("/")}>
          <ArrowLeft size={16} />
          {t("Volver")}
        </button>
        <p className="err-text" style={{ marginTop: 20 }}>{err}</p>
      </div>
    );
  }
  if (!d) return null;
  const m = d.manifest;
  const st = d.state;
  const on = st.status === "running" || st.status === "starting" || st.status === "setup";
  const hasUi = d.runner?.has_ui ?? false;

  const run = async () => {
    setBusy(true);
    try {
      await post(`/api/spaces/${slug}/run`);
      if (!hasUi) toast(t("Listo: las IA ya pueden llamar a sus herramientas."));
    } catch (e) {
      const msg = (e as Error).message;
      if (msg.startsWith("needs_approval")) {
        toast(t("Este space necesita tu permiso."), true);
        setTab("permissions");
      } else {
        toast(msg, true);
        setTab("logs");
      }
    } finally {
      setBusy(false);
      void load();
      refresh();
    }
  };
  const stop = async () => {
    setBusy(true);
    await post(`/api/spaces/${slug}/stop`).catch(() => {});
    setBusy(false);
    void load();
    refresh();
  };
  const remove = async () => {
    if (!(await ask(t("¿Borrar «{name}»?", { name: m.name }), { detail: t("Se borra la carpeta del space con todos sus archivos. No se puede deshacer."), ok: t("Borrar"), danger: true }))) return;
    try {
      await del(`/api/spaces/${slug}`);
      refresh();
      go("/");
    } catch (e) {
      toast((e as Error).message, true);
    }
  };

  const tabs: [Tab, string, number?][] = [
    ["app", hasUi ? t("App") : t("Acerca de")],
    ...(m.tools.length ? ([["tools", t("Herramientas")]] as [Tab, string][]) : []),
    ["logs", t("Registro")],
    ["files", t("Archivos")],
    ["manifest", "space.json"],
    ["permissions", t("Permisos"), d.pending.length],
  ];

  return (
    <div className="page wide">
      <div className="sp-head">
        <button className="icon-btn" onClick={() => go("/")} aria-label={t("Volver")}>
          <ArrowLeft size={18} />
        </button>
        <Glyph icon={m.icon} type={m.type} lg />
        <div style={{ minWidth: 0 }}>
          <div className="row">
            <span className="sp-title ellipsis">{m.name}</span>
            <StatusChip status={st.status} />
          </div>
          <div className="muted small ellipsis">
            {pick(d.runner?.label ?? m.type, d.runner?.label_en ?? m.type)} · v{m.version}
            {m.description ? ` · ${m.description}` : ""}
          </div>
        </div>
        <span className="spacer" />
        {on ? (
          <>
            <button className="btn" onClick={run} disabled={busy} title={t("Reiniciar")}>
              <ArrowClockwise size={15} />
              {t("Reiniciar")}
            </button>
            <button className="btn" onClick={stop} disabled={busy}>
              <Stop size={15} weight="fill" />
              {t("Detener")}
            </button>
          </>
        ) : (
          <button className="btn olive" onClick={run} disabled={busy}>
            <Play size={15} weight="fill" />
            {hasUi ? t("Ejecutar") : t("Preparar")}
          </button>
        )}
        <button className="icon-btn" title={t("Abrir la carpeta")} onClick={() => post(`/api/spaces/${slug}/open-folder`).catch((e) => toast(e.message, true))}>
          <FolderOpen size={18} />
        </button>
        <button className="icon-btn" title={t("Borrar")} onClick={remove}>
          <Trash size={18} />
        </button>
      </div>
      <div className="tabs">
        {tabs.map(([k, label, n]) => (
          <button key={k} className={`tab${tab === k ? " on" : ""}`} onClick={() => setTab(k)}>
            {label}
            {!!n && <span className="count">{n}</span>}
          </button>
        ))}
      </div>
      <div className="pane">
        {tab === "app" && <AppPane d={d} st={st} slug={slug} run={run} busy={busy} />}
        {tab === "tools" && <ToolsPane d={d} slug={slug} />}
        {tab === "logs" && <LogsPane slug={slug} />}
        {tab === "files" && <FilesPane d={d} slug={slug} reload={load} />}
        {tab === "manifest" && <ManifestPane slug={slug} reload={load} />}
        {tab === "permissions" && <PermissionsPane d={d} slug={slug} reload={load} />}
      </div>
    </div>
  );
}

function AppPane({ d, st, slug, run, busy }: { d: SpaceDetail; st: RunState; slug: string; run: () => void; busy: boolean }) {
  const [nonce, setNonce] = useState(0);
  const hasUi = d.runner?.has_ui ?? false;
  if (hasUi && st.status === "running" && st.url) {
    return (
      <>
        <div className="frame-bar">
          <span className="chip mono">{st.url}</span>
          <span className="chip">
            {st.network ? <Globe size={12} /> : <ShieldCheck size={12} />}
            {st.network ? t("Con internet") : t("Sin internet")}
          </span>
          {st.backend && <span className="chip">{st.backend}</span>}
          <span className="spacer" />
          <button className="btn sm ghost" onClick={() => setNonce((n) => n + 1)}>
            <ArrowClockwise size={14} />
            {t("Recargar")}
          </button>
          <button className="btn sm ghost" onClick={() => post(`/api/spaces/${slug}/open`).catch((e) => toast(e.message, true))}>
            <ArrowSquareOut size={14} />
            {t("Abrir en el navegador")}
          </button>
        </div>
        <div className="frame-wrap">
          <iframe key={nonce} src={st.url} title={d.manifest.name} />
        </div>
      </>
    );
  }
  return (
    <div style={{ overflow: "auto", flex: 1, display: "flex", flexDirection: "column", gap: 14 }}>
      {hasUi && (
        <div className="idle" style={{ minHeight: 220 }}>
          <div className="col" style={{ alignItems: "center", gap: 12 }}>
            {st.status === "error" ? (
              <>
                <Warning size={30} weight="duotone" color="var(--clay)" />
                <div className="err-text" style={{ maxWidth: 520 }}>{st.error}</div>
              </>
            ) : st.status === "setup" || st.status === "starting" ? (
              <div className="muted">{st.status === "setup" ? t("Preparando el entorno (la primera vez tarda un poco)…") : t("Arrancando…")}</div>
            ) : (
              <div className="muted">{t("El space está detenido.")}</div>
            )}
            {st.status !== "setup" && st.status !== "starting" && (
              <button className="btn olive" onClick={run} disabled={busy}>
                <Play size={15} weight="fill" />
                {t("Ejecutar")}
              </button>
            )}
          </div>
        </div>
      )}
      {d.readme && (
        <div className="card pad">
          <Markdown text={d.readme} />
        </div>
      )}
      <div className="card pad small muted">
        <div className="mono ellipsis">{d.path}</div>
        <div>
          {fmtSize(d.size)} · {t("Modelos permitidos")}: {d.manifest.models.join(", ") || t("ninguno")}
        </div>
      </div>
    </div>
  );
}

function ToolsPane({ d, slug }: { d: SpaceDetail; slug: string }) {
  const tools = d.manifest.tools;
  const [name, setName] = useState(tools[0]?.name ?? "");
  const [args, setArgs] = useState("{}");
  const [out, setOut] = useState<{ text: string; isError: boolean } | null>(null);
  const [busy, setBusy] = useState(false);
  const tool = tools.find((x) => x.name === name);

  useEffect(() => {
    const props = (tool?.input_schema?.properties ?? {}) as Record<string, { type?: string }>;
    const sample: Record<string, unknown> = {};
    for (const [k, v] of Object.entries(props)) sample[k] = v.type === "number" || v.type === "integer" ? 0 : v.type === "boolean" ? false : "";
    setArgs(JSON.stringify(sample, null, 2));
  }, [tool]);

  const call = async () => {
    let parsed: unknown;
    try {
      parsed = JSON.parse(args || "{}");
    } catch {
      return setOut({ text: t("Los argumentos no son un JSON válido."), isError: true });
    }
    setBusy(true);
    setOut(null);
    try {
      setOut(await mcpCall("call_tool", { slug, tool: name, args: parsed }));
    } catch (e) {
      setOut({ text: (e as Error).message, isError: true });
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="tool-box">
      <div className="col" style={{ minHeight: 0 }}>
        <div className="card pad col" style={{ gap: 10 }}>
          <div className="row small muted">
            <Plugs size={16} />
            {t("Las IA conectadas a Spaces las ven como")} <code className="mono">{slug.replace(/-/g, "_")}__{name}</code>
          </div>
          <select className="select" value={name} onChange={(e) => setName(e.target.value)}>
            {tools.map((x) => (
              <option key={x.name} value={x.name}>
                {x.name}
              </option>
            ))}
          </select>
          {tool?.description && <div className="small muted">{tool.description}</div>}
          <label className="label">{t("Argumentos (JSON)")}</label>
          <textarea className="textarea" rows={8} value={args} onChange={(e) => setArgs(e.target.value)} spellCheck={false} />
          <div className="row">
            <span className="spacer" />
            <button className="btn primary" onClick={call} disabled={busy || !name}>
              <Play size={14} weight="fill" />
              {busy ? t("Llamando…") : t("Probar")}
            </button>
          </div>
        </div>
      </div>
      <div className="col" style={{ minHeight: 0 }}>
        <label className="label">{t("Resultado")}</label>
        <div className={`result${out?.isError ? " err" : ""}`} style={{ flex: 1 }}>
          {out ? out.text : <span style={{ opacity: 0.6 }}>{t("Probá una herramienta para ver lo que devuelve.")}</span>}
        </div>
      </div>
    </div>
  );
}

function LogsPane({ slug }: { slug: string }) {
  const [lines, setLines] = useState<string[]>([]);
  const box = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  useEffect(() => {
    let live = true;
    const tick = async () => {
      try {
        const r = await get<{ lines: string[] }>(`/api/spaces/${slug}/logs?lines=1500`);
        if (live) setLines(r.lines);
      } catch {
        /* the next tick tries again */
      }
    };
    void tick();
    const id = setInterval(tick, 1500);
    return () => {
      live = false;
      clearInterval(id);
    };
  }, [slug]);
  useEffect(() => {
    if (stick.current && box.current) box.current.scrollTop = box.current.scrollHeight;
  }, [lines]);
  return (
    <div
      className="logs"
      ref={box}
      onScroll={(e) => {
        const el = e.currentTarget;
        stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 40;
      }}
    >
      {lines.length === 0 && <span style={{ opacity: 0.6 }}>{t("Todavía no hay registro: ejecutá el space.")}</span>}
      {lines.map((l, i) => (
        <div key={i} className={l.startsWith("[spaces]") ? (l.includes("error") ? "err" : "sys") : /error|traceback|exception/i.test(l) ? "err" : ""}>
          {l}
        </div>
      ))}
    </div>
  );
}

function FilesPane({ d, slug, reload }: { d: SpaceDetail; slug: string; reload: () => void }) {
  const files = d.files.filter((f) => !f.dir);
  const [cur, setCur] = useState<string>("");
  const [text, setText] = useState<string | null>(null);
  const [orig, setOrig] = useState("");
  const [binary, setBinary] = useState(false);
  const fileIn = useRef<HTMLInputElement>(null);

  const open = async (p: string) => {
    if (text !== null && text !== orig && !(await ask(t("¿Descartar los cambios sin guardar?"), { ok: t("Descartar"), danger: true }))) return;
    setCur(p);
    const r = await get<{ text?: string; binary?: boolean }>(`/api/spaces/${slug}/file?path=${encodeURIComponent(p)}`);
    setBinary(!!r.binary);
    setText(r.text ?? null);
    setOrig(r.text ?? "");
  };
  const save = async () => {
    if (text === null) return;
    try {
      await put(`/api/spaces/${slug}/file`, { path: cur, content: text });
      setOrig(text);
      toast(t("Guardado"));
      reload();
    } catch (e) {
      toast((e as Error).message, true);
    }
  };
  const removeFile = async () => {
    if (!(await ask(t("¿Borrar {f}?", { f: cur }), { ok: t("Borrar"), danger: true }))) return;
    try {
      await del(`/api/spaces/${slug}/file?path=${encodeURIComponent(cur)}`);
      setCur("");
      setText(null);
      reload();
    } catch (e) {
      toast((e as Error).message, true);
    }
  };

  return (
    <div className="files">
      <div className="file-list">
        {d.files.map((f) => (
          <button key={f.path} className={`file${cur === f.path ? " on" : ""}`} onClick={() => !f.dir && open(f.path)} disabled={f.dir} style={{ paddingLeft: 9 + (f.path.split("/").length - 1) * 14 }}>
            {f.dir ? <Folder size={15} /> : <File size={15} />}
            <span className="ellipsis">{f.path.split("/").pop()}</span>
            {!f.dir && <span className="sz">{fmtSize(f.size)}</span>}
          </button>
        ))}
        <div style={{ padding: 8 }}>
          <input
            ref={fileIn}
            type="file"
            hidden
            onChange={async (e) => {
              const f = e.target.files?.[0];
              if (!f) return;
              const r = await fetch(`/api/spaces/${slug}/upload?path=${encodeURIComponent(f.name)}`, { method: "POST", headers: { "X-Spaces": "1" }, body: f });
              if (!r.ok) toast((await r.json().catch(() => ({ error: r.statusText }))).error, true);
              else toast(t("Subido"));
              e.target.value = "";
              reload();
            }}
          />
          <button className="btn sm" style={{ width: "100%" }} onClick={() => fileIn.current?.click()}>
            {t("Subir archivo")}
          </button>
        </div>
        {files.length === 0 && <div className="muted small" style={{ padding: 10 }}>{t("Sin archivos")}</div>}
      </div>
      <div className="editor">
        {!cur ? (
          <div className="idle">
            <span className="muted">{t("Elegí un archivo para verlo o editarlo.")}</span>
          </div>
        ) : binary ? (
          <div className="idle">
            <span className="muted">{t("Es un archivo binario: no se puede editar acá.")}</span>
          </div>
        ) : (
          <>
            <div className="row">
              <span className="mono ellipsis">{cur}</span>
              {text !== orig && <span className="chip mustard">{t("Sin guardar")}</span>}
              <span className="spacer" />
              {cur !== "space.json" && (
                <button className="btn sm ghost danger" onClick={removeFile}>
                  <Trash size={14} />
                  {t("Borrar")}
                </button>
              )}
              <button className="btn sm primary" onClick={save} disabled={text === orig}>
                <FloppyDisk size={14} />
                {t("Guardar")}
              </button>
            </div>
            <textarea
              className="textarea"
              value={text ?? ""}
              spellCheck={false}
              onChange={(e) => setText(e.target.value)}
              onKeyDown={(e) => {
                if ((e.metaKey || e.ctrlKey) && e.key === "s") {
                  e.preventDefault();
                  void save();
                }
              }}
            />
            {cur !== "space.json" && <div className="tiny muted">{t("Los cambios se ven al reiniciar el space (los estáticos, al recargar).")}</div>}
          </>
        )}
      </div>
    </div>
  );
}

function ManifestPane({ slug, reload }: { slug: string; reload: () => void }) {
  const [text, setText] = useState("");
  const [orig, setOrig] = useState("");
  const [err, setErr] = useState("");
  useEffect(() => {
    void get<{ text: string }>(`/api/spaces/${slug}/file?path=space.json`).then((r) => {
      setText(r.text);
      setOrig(r.text);
    });
  }, [slug]);
  const save = async () => {
    try {
      JSON.parse(text);
    } catch {
      return setErr(t("No es un JSON válido."));
    }
    try {
      await put(`/api/spaces/${slug}/file`, { path: "space.json", content: text });
      setOrig(text);
      setErr("");
      toast(t("Guardado"));
      reload();
    } catch (e) {
      setErr((e as Error).message);
    }
  };
  return (
    <div className="editor" style={{ flex: 1 }}>
      <div className="row">
        <span className="small muted">{t("Nombre, tipo, comando, puerto, modelos, permisos pedidos y herramientas del space.")}</span>
        <span className="spacer" />
        {err && <span className="err-text">{err}</span>}
        <button className="btn sm primary" onClick={save} disabled={text === orig}>
          <FloppyDisk size={14} />
          {t("Guardar")}
        </button>
      </div>
      <textarea className="textarea" value={text} onChange={(e) => setText(e.target.value)} spellCheck={false} />
    </div>
  );
}

function PermissionsPane({ d, slug, reload }: { d: SpaceDetail; slug: string; reload: () => void }) {
  const set = async (p: { network?: boolean; docker?: boolean }) => {
    try {
      await post(`/api/spaces/${slug}/permissions`, p);
      reload();
      if (d.state.status === "running") toast(t("Reiniciá el space para aplicar el cambio."));
    } catch (e) {
      toast((e as Error).message, true);
    }
  };
  const answer = async (id: string, approve: boolean) => {
    try {
      await post(`/api/approvals/${id}`, { approve });
      if (approve && d.pending.find((r) => r.id === id)?.kind === "delete") {
        go("/");
        return;
      }
      reload();
    } catch (e) {
      toast((e as Error).message, true);
    }
  };
  const KIND: Record<string, string> = { network: "Acceso a internet", docker: "Correr con Docker", delete: "Borrar el space" };
  return (
    <div style={{ overflow: "auto" }}>
      {d.pending.map((r) => (
        <div key={r.id} className="banner">
          <Warning size={20} weight="duotone" />
          <div>
            <b>{t(KIND[r.kind] ?? r.kind)}</b>
            {r.reason && <div className="small">{t("Motivo")}: {r.reason}</div>}
            <div className="tiny">{t("Lo pidió una IA por MCP.")}</div>
          </div>
          <button className="btn sm" onClick={() => answer(r.id, false)}>
            {t("Rechazar")}
          </button>
          <button className={`btn sm ${r.kind === "delete" ? "danger" : "primary"}`} style={{ marginLeft: 0 }} onClick={() => answer(r.id, true)}>
            {t("Aprobar")}
          </button>
        </div>
      ))}
      <div className="card" style={{ padding: "0 20px" }}>
        <div className="perm">
          <ShieldCheck size={24} weight="duotone" color="var(--olive)" />
          <div className="txt">
            <b>{t("Aislado en su carpeta")}</b>
            <span className="small muted">{t("Solo puede leer y escribir dentro de su carpeta. Siempre activo.")}</span>
          </div>
        </div>
        <div className="perm">
          <Globe size={24} weight="duotone" />
          <div className="txt">
            <b>{t("Acceso a internet")}</b>
            <span className="small muted">
              {t("Sin esto, solo llega a sí mismo y a la API de modelos de Spaces. La preparación (instalar dependencias) sí puede descargar.")}
              {d.manifest.permissions.network && !d.permissions.network && ` ${t("Su space.json lo pide.")}`}
            </span>
          </div>
          <Switch on={d.permissions.network} onChange={(v) => set({ network: v })} />
        </div>
        {d.manifest.type === "docker" && (
          <div className="perm">
            <Cube size={24} weight="duotone" />
            <div className="txt">
              <b>{t("Correr con Docker")}</b>
              <span className="small muted">{t("Construye y corre su Dockerfile en un contenedor sin privilegios. Un contenedor tiene red para publicar su puerto.")}</span>
            </div>
            <Switch on={d.permissions.docker} onChange={(v) => set({ docker: v })} />
          </div>
        )}
      </div>
    </div>
  );
}
