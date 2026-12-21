import { useState } from "react";
import { FolderOpen } from "@phosphor-icons/react";
import { post, put } from "../lib/api";
import { setLang, t } from "../lib/i18n";
import { Seg, toast } from "../components/ui";

export function Welcome({ english, onDone }: { english: boolean; onDone: () => void }) {
  const [, force] = useState(0);
  const [path, setPath] = useState("~/Spaces");
  const [busy, setBusy] = useState(false);
  const [lang, setL] = useState<"es" | "en">(english ? "en" : "es");

  const choose = async (p: string) => {
    if (!p.trim()) return;
    setBusy(true);
    try {
      await post("/api/folder", { path: p });
      onDone();
    } catch (e) {
      toast(String((e as Error).message), true);
    } finally {
      setBusy(false);
    }
  };

  const browse = async () => {
    const r = await post<{ path: string | null }>("/api/pick-folder");
    if (r.path) await choose(r.path);
  };

  return (
    <div className="welcome">
      <div className="box">
        <img src="/logo.svg" alt="" />
        <div>
          <div className="h1">{t("Bienvenido a Spaces")}</div>
          <p className="lead">
            {t("Mini apps hechas con IA que corren en tu compu: guardalas, abrilas cuando quieras y dejá que tus agentes las creen y las usen.")}
          </p>
        </div>
        <div className="steps">
          <div className="step">
            <span className="n">1</span>
            <span>{t("Elegí una carpeta: cada space es una subcarpeta con su código y su space.json.")}</span>
          </div>
          <div className="step">
            <span className="n">2</span>
            <span>{t("Creá un space desde acá o pedíselo a una IA por MCP (Claude, Codex, WorkStudio…).")}</span>
          </div>
          <div className="step">
            <span className="n">3</span>
            <span>{t("Cada space corre aislado: solo ve su carpeta, y para internet o Docker te pide permiso.")}</span>
          </div>
        </div>
        <div className="card pad col" style={{ gap: 10 }}>
          <label className="label">{t("Carpeta de tus spaces")}</label>
          <div className="row">
            <input className="input mono" value={path} onChange={(e) => setPath(e.target.value)} onKeyDown={(e) => e.key === "Enter" && choose(path)} />
            <button className="btn" onClick={browse} disabled={busy}>
              <FolderOpen size={16} />
              {t("Buscar…")}
            </button>
          </div>
          <div className="row">
            <Seg
              value={lang}
              options={[
                ["es", "Español"],
                ["en", "English"],
              ]}
              onChange={async (l) => {
                setL(l);
                setLang(l);
                force((n) => n + 1);
                await put("/api/settings", { language: l });
              }}
            />
            <span className="spacer" />
            <button className="btn primary" onClick={() => choose(path)} disabled={busy}>
              {t("Empezar")}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
