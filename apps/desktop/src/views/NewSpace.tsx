import { useEffect, useState } from "react";
import { get, post, type Manifest, type Template } from "../lib/api";
import { pick, t } from "../lib/i18n";
import { CloseX, Dialog, SpaceIcon } from "../components/ui";

export function NewSpace({ onClose, onCreated }: { onClose: () => void; onCreated: (slug: string) => void }) {
  const [templates, setTemplates] = useState<Template[]>([]);
  const [type, setType] = useState("static");
  const [name, setName] = useState("");
  const [description, setDescription] = useState("");
  const [err, setErr] = useState("");
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    void get<Template[]>("/api/templates").then(setTemplates);
  }, []);

  const create = async () => {
    if (!name.trim()) return setErr(t("Ponele un nombre."));
    setBusy(true);
    setErr("");
    try {
      const m = await post<Manifest>("/api/spaces", { name: name.trim(), type, description: description.trim() });
      onCreated(m.slug);
    } catch (e) {
      setErr((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog onClose={onClose}>
      <div className="row">
        <div className="h2">{t("Nuevo space")}</div>
        <span className="spacer" />
        <CloseX onClick={onClose} />
      </div>
      <p className="muted small" style={{ margin: "4px 0 18px" }}>
        {t("Arranca con una plantilla que funciona; después la cambiás vos o una IA.")}
      </p>
      <div className="col" style={{ gap: 14 }}>
        <div>
          <label className="label">{t("Nombre")}</label>
          <input className="input" autoFocus value={name} onChange={(e) => setName(e.target.value)} placeholder={t("Ej.: Resumidor de PDFs")} onKeyDown={(e) => e.key === "Enter" && create()} />
        </div>
        <div>
          <label className="label">{t("Descripción")}</label>
          <input className="input" value={description} onChange={(e) => setDescription(e.target.value)} placeholder={t("Qué hace, en una línea")} />
        </div>
        <div>
          <label className="label">{t("Tipo")}</label>
          <div className="types">
            {templates.map((tp) => (
              <button key={tp.type} className={`type${type === tp.type ? " on" : ""}`} disabled={!tp.ready} onClick={() => setType(tp.type)} title={tp.ready ? "" : t("Necesita {x}", { x: tp.needs.join(", ") })}>
                <div className="row">
                  <div className={`glyph t-${tp.type}`} style={{ width: 30, height: 30, borderRadius: 9 }}>
                    <SpaceIcon name={tp.icon} size={17} />
                  </div>
                  <b>{pick(tp.label, tp.label_en)}</b>
                </div>
                <span>{pick(tp.description, tp.description_en)}</span>
                {!tp.ready && <span className="tiny" style={{ color: "var(--clay-ink)" }}>{t("Necesita {x}", { x: tp.needs.join(", ") })}</span>}
              </button>
            ))}
          </div>
        </div>
      </div>
      {err && <p className="err-text" style={{ marginTop: 12 }}>{err}</p>}
      <div className="foot">
        <button className="btn ghost" onClick={onClose}>
          {t("Cancelar")}
        </button>
        <button className="btn primary" onClick={create} disabled={busy}>
          {t("Crear space")}
        </button>
      </div>
    </Dialog>
  );
}
