import { useState } from "react";
import { FolderOpen } from "@phosphor-icons/react";
import { post, put } from "../lib/api";
import { setLang, t } from "../lib/i18n";
import { Cartridge, Seg, toast } from "../components/ui";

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
      const m = (e as Error).message;
      toast(m === "folder_denied" || m === "folder_waiting" ? t("macOS no dejó entrar a esa carpeta. Elegí otra, por ejemplo ~/Spaces.") : m, true);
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
      <div className="hello">
        <div>
          <h1 className="h1">{t("Tu estante de mini apps")}</h1>
          <p>{t("Tu IA las hace, vos las enchufás. Corren en tu compu, cada una aislada en su carpeta.")}</p>
        </div>
        <div aria-hidden="true">
          <div className="stand">
            <Cartridge on={false} className="a">
              <span className="name">Pomodoro</span>
            </Cartridge>
            <Cartridge on={false}>
              <span className="name">{t("Recortar PDF")}</span>
            </Cartridge>
            <Cartridge on={false} className="b">
              <span className="name">{t("Tablero")}</span>
            </Cartridge>
          </div>
          <div className="floor" />
        </div>
      </div>
      <div className="do">
        <div>
          <label className="label" htmlFor="folder">
            {t("Carpeta de tus spaces")}
          </label>
          <div className="row">
            <input id="folder" className="input mono" value={path} onChange={(e) => setPath(e.target.value)} onKeyDown={(e) => e.key === "Enter" && choose(path)} />
            <button className="btn" onClick={browse} disabled={busy}>
              <FolderOpen size={16} />
              {t("Buscar…")}
            </button>
          </div>
          <p className="hint" style={{ marginTop: 8 }}>
            {t("Cada space es una subcarpeta con su código. En Mac, mejor fuera de Escritorio y Documentos: ahí el sistema pide permiso.")}
          </p>
        </div>
        <ul className="muted" style={{ paddingLeft: 18, display: "grid", gap: 8, maxWidth: "60ch" }}>
          <li>{t("Creá un space desde acá o pedíselo a una IA por MCP (Claude, Codex, WorkStudio…).")}</li>
          <li>{t("Cada space corre aislado: solo ve su carpeta, y para internet o Docker te pide permiso.")}</li>
        </ul>
        <div className="row wrap">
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
  );
}
