import { useCallback, useEffect, useState } from "react";
import { SquaresFour, GearSix, Plus } from "@phosphor-icons/react";
import { get, type Settings, type SpaceSummary, type Status } from "./lib/api";
import { applyTheme, setLang, t } from "./lib/i18n";
import { Asker, Toaster } from "./components/ui";
import { Gallery } from "./views/Gallery";
import { SpacePage } from "./views/SpacePage";
import { SettingsView } from "./views/Settings";
import { Welcome } from "./views/Welcome";
import { NewSpace } from "./views/NewSpace";
import { go } from "./lib/route";

type Route = { view: "gallery" } | { view: "space"; slug: string; tab?: string } | { view: "settings" };

function parse(): Route {
  const h = decodeURIComponent(location.hash.replace(/^#\/?/, ""));
  if (h.startsWith("s/")) {
    const [, slug, tab] = h.split("/");
    return { view: "space", slug, tab };
  }
  if (h === "settings") return { view: "settings" };
  return { view: "gallery" };
}


const platform = new URLSearchParams(location.search).get("desktop") ?? "";

export function App() {
  const [status, setStatus] = useState<Status | null>(null);
  const [settings, setSettings] = useState<Settings | null>(null);
  const [spaces, setSpaces] = useState<SpaceSummary[]>([]);
  const [route, setRoute] = useState<Route>(parse);
  const [creating, setCreating] = useState(false);
  const [failed, setFailed] = useState("");

  const applySettings = useCallback((s: Settings) => {
    setSettings(s);
    setLang(s.english ? "en" : "es");
    applyTheme(s.theme);
  }, []);

  const refresh = useCallback(async () => {
    try {
      const st = await get<Status>("/api/status");
      setStatus(st);
      if (st.spaces_dir) setSpaces(await get<SpaceSummary[]>("/api/spaces"));
      setFailed("");
    } catch (e) {
      setFailed(String(e));
    }
  }, []);

  useEffect(() => {
    void get<Settings>("/api/settings").then(applySettings).catch((e) => setFailed(String(e)));
    void refresh();
    const id = setInterval(refresh, 3000);
    const onHash = () => setRoute(parse());
    window.addEventListener("hashchange", onHash);
    return () => {
      clearInterval(id);
      window.removeEventListener("hashchange", onHash);
    };
  }, [applySettings, refresh]);

  useEffect(() => {
    document.documentElement.classList.toggle("mac", platform === "mac");
  }, []);

  if (failed && !status) {
    return (
      <div className="welcome">
        <div className="box">
          <div className="h1">Spaces</div>
          <p className="muted">{failed}</p>
        </div>
      </div>
    );
  }
  if (!status || !settings) return null;
  if (!status.spaces_dir) {
    return (
      <>
        <Welcome
          english={settings.english}
          onDone={async () => {
            applySettings(await get<Settings>("/api/settings"));
            await refresh();
          }}
        />
        <Toaster />
      </>
    );
  }

  const pending = spaces.reduce((n, s) => n + s.pending, 0);
  const running = spaces.filter((s) => s.state.status === "running");
  const current = route.view === "space" ? route.slug : "";

  return (
    <div className="shell">
      <aside className="side">
        <div className="brand" data-tauri-drag-region>
          <img src="/logo.svg" alt="" />
          <b>Spaces</b>
        </div>
        <button className={`nav${route.view === "gallery" ? " on" : ""}`} onClick={() => go("/")}>
          <SquaresFour size={18} weight="duotone" />
          {t("Tus spaces")}
          {pending > 0 && <span className="count">{pending}</span>}
        </button>
        <button className="nav" onClick={() => setCreating(true)}>
          <Plus size={18} />
          {t("Nuevo space")}
        </button>
        <button className={`nav${route.view === "settings" ? " on" : ""}`} onClick={() => go("/settings")}>
          <GearSix size={18} weight="duotone" />
          {t("Ajustes")}
        </button>
        {running.length > 0 && <div className="side-sec">{t("Corriendo")}</div>}
        {running.map((s) => (
          <button key={s.slug} className={`side-item${current === s.slug ? " on" : ""}`} onClick={() => go(`/s/${s.slug}`)}>
            <span className="dot running" />
            <span className="ellipsis">{s.name}</span>
          </button>
        ))}
        <div className="side-foot">
          Spaces {status.version}
          <br />
          <span className="ellipsis" title={status.spaces_dir}>
            {status.spaces_dir}
          </span>
        </div>
      </aside>
      <main className="main">
        {platform === "mac" && <div className="drag" data-tauri-drag-region />}
        {route.view === "gallery" && <Gallery spaces={spaces} status={status} onNew={() => setCreating(true)} refresh={refresh} />}
        {route.view === "space" && <SpacePage key={route.slug} slug={route.slug} tab={route.tab} refresh={refresh} />}
        {route.view === "settings" && (
          <SettingsView
            status={status}
            settings={settings}
            onSettings={applySettings}
            refresh={refresh}
          />
        )}
      </main>
      {creating && (
        <NewSpace
          onClose={() => setCreating(false)}
          onCreated={(slug) => {
            setCreating(false);
            void refresh();
            go(`/s/${slug}`);
          }}
        />
      )}
      <Asker />
      <Toaster />
    </div>
  );
}
