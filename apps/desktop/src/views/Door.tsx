import { useState } from "react";
import { ArrowClockwise, GearSix } from "@phosphor-icons/react";
import { post } from "../lib/api";
import { t } from "../lib/i18n";
import { go } from "../lib/route";
import { toast } from "../components/ui";

export const openSystemSettings = () => post("/api/access/system-settings").catch((e: Error) => toast(e.message, true));

/** Shown instead of the shelf while macOS hasn't let Spaces into the spaces folder. */
export function Door({ code, path, refresh }: { code: string; path: string; refresh: () => void }) {
  const [busy, setBusy] = useState(false);
  const waiting = code === "folder_waiting";
  const retry = async () => {
    setBusy(true);
    await post("/api/access/retry").catch(() => {});
    setBusy(false);
    refresh();
  };
  return (
    <div className="page">
      <div className="door">
        <h1 className="h1">{waiting ? t("macOS te está preguntando") : t("macOS no deja abrir tu carpeta")}</h1>
        <p>
          {waiting
            ? t("Tocá «Permitir» en el aviso del sistema para que Spaces lea tus spaces. Pregunta una sola vez y esta pantalla sigue sola.")
            : t("Prendé Spaces en Ajustes del Sistema → Privacidad y seguridad → Archivos y carpetas, y volvé a probar. Tus spaces siguen ahí.")}
        </p>
        <p className="path mono">{path}</p>
        <div className="row wrap">
          {!waiting && (
            <>
              <button className="btn primary" onClick={openSystemSettings}>
                {t("Abrir Ajustes del Sistema")}
              </button>
              <button className="btn" onClick={retry} disabled={busy}>
                <ArrowClockwise size={16} />
                {t("Volver a probar")}
              </button>
            </>
          )}
          <button className={waiting ? "btn" : "btn ghost"} onClick={() => go("/settings/permissions")}>
            <GearSix size={16} />
            {t("Ver los permisos")}
          </button>
        </div>
      </div>
    </div>
  );
}
