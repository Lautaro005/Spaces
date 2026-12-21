import { useEffect, useState, type ReactNode } from "react";
import {
  Browser, SlidersHorizontal, ChartLine, FileJs, Cube, Wrench, Robot, Sparkle, ChatCircle, Image, MusicNote,
  Calculator, Table, Globe, Code, Lightning, Brain, Article, Camera, GameController, MapTrifold, Calendar,
  Palette, Translate, MagnifyingGlass, Database, Terminal, Microphone, VideoCamera, Notebook, PuzzlePiece,
  Check, Copy, X,
} from "@phosphor-icons/react";
import type { Icon as PhIcon } from "@phosphor-icons/react";
import { t } from "../lib/i18n";

// The `icon` of space.json is a Phosphor name; these are the ones the app knows (the rest show a cube).
const ICONS: Record<string, PhIcon> = {
  browser: Browser, "sliders-horizontal": SlidersHorizontal, "chart-line": ChartLine, "file-js": FileJs, cube: Cube,
  wrench: Wrench, robot: Robot, sparkle: Sparkle, "chat-circle": ChatCircle, image: Image, "music-note": MusicNote,
  calculator: Calculator, table: Table, globe: Globe, code: Code, lightning: Lightning, brain: Brain, article: Article,
  camera: Camera, "game-controller": GameController, "map-trifold": MapTrifold, calendar: Calendar, palette: Palette,
  translate: Translate, "magnifying-glass": MagnifyingGlass, database: Database, terminal: Terminal,
  microphone: Microphone, "video-camera": VideoCamera, notebook: Notebook, "puzzle-piece": PuzzlePiece,
};

export function SpaceIcon({ name, size = 22 }: { name: string; size?: number }) {
  const I = ICONS[name] ?? Cube;
  return <I size={size} weight="duotone" />;
}

export function Glyph({ icon, type, lg }: { icon: string; type: string; lg?: boolean }) {
  return (
    <div className={`glyph t-${type}${lg ? " lg" : ""}`}>
      <SpaceIcon name={icon} size={lg ? 26 : 22} />
    </div>
  );
}

export function Switch({ on, onChange, disabled }: { on: boolean; onChange: (v: boolean) => void; disabled?: boolean }) {
  return <button className={`switch${on ? " on" : ""}`} role="switch" aria-checked={on} disabled={disabled} onClick={() => onChange(!on)} />;
}

export function Seg<T extends string>({ value, options, onChange }: { value: T; options: [T, string][]; onChange: (v: T) => void }) {
  return (
    <div className="seg">
      {options.map(([v, label]) => (
        <button key={v} className={v === value ? "on" : ""} onClick={() => onChange(v)}>
          {label}
        </button>
      ))}
    </div>
  );
}

const STATUS: Record<string, string> = { running: "Corriendo", starting: "Arrancando", setup: "Preparando", error: "Error", stopped: "Detenido" };

export function StatusChip({ status }: { status: string }) {
  const cls = status === "running" ? "olive" : status === "error" ? "clay" : status === "stopped" ? "" : "mustard";
  return (
    <span className={`chip ${cls}`}>
      <span className={`dot ${status}`} />
      {t(STATUS[status] ?? status)}
    </span>
  );
}

let toastSet: ((m: { text: string; err?: boolean } | null) => void) | null = null;
export function toast(text: string, err = false) {
  toastSet?.({ text, err });
}

export function Toaster() {
  const [m, setM] = useState<{ text: string; err?: boolean } | null>(null);
  useEffect(() => {
    toastSet = setM;
    return () => {
      toastSet = null;
    };
  }, []);
  useEffect(() => {
    if (!m) return;
    const id = setTimeout(() => setM(null), m.err ? 6000 : 2600);
    return () => clearTimeout(id);
  }, [m]);
  return m ? <div className={`toast${m.err ? " err" : ""}`}>{m.text}</div> : null;
}

export function Dialog({ children, onClose, small }: { children: ReactNode; onClose: () => void; small?: boolean }) {
  useEffect(() => {
    const k = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", k);
    return () => window.removeEventListener("keydown", k);
  }, [onClose]);
  return (
    <div className="overlay" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className={`dialog${small ? " sm" : ""}`} role="dialog" aria-modal="true">
        {children}
      </div>
    </div>
  );
}

type Ask = { text: string; detail?: string; ok: string; danger?: boolean; resolve: (v: boolean) => void };
let askSet: ((a: Ask | null) => void) | null = null;

/** A confirmation in the app's own style (no `confirm()`). */
export function ask(text: string, opts: { detail?: string; ok?: string; danger?: boolean } = {}): Promise<boolean> {
  return new Promise((resolve) => {
    if (!askSet) return resolve(false);
    askSet({ text, detail: opts.detail, ok: opts.ok ?? t("Aceptar"), danger: opts.danger, resolve });
  });
}

export function Asker() {
  const [a, setA] = useState<Ask | null>(null);
  useEffect(() => {
    askSet = setA;
    return () => {
      askSet = null;
    };
  }, []);
  if (!a) return null;
  const done = (v: boolean) => {
    a.resolve(v);
    setA(null);
  };
  return (
    <Dialog small onClose={() => done(false)}>
      <div className="h2">{a.text}</div>
      {a.detail && <p className="muted" style={{ marginTop: 8 }}>{a.detail}</p>}
      <div className="foot">
        <button className="btn ghost" onClick={() => done(false)}>
          {t("Cancelar")}
        </button>
        <button className={`btn ${a.danger ? "danger" : "primary"}`} autoFocus onClick={() => done(true)}>
          {a.ok}
        </button>
      </div>
    </Dialog>
  );
}

export function CopyLine({ text, label }: { text: string; label?: string }) {
  const [done, setDone] = useState(false);
  return (
    <div className="code-line">
      <span>{label ?? text}</span>
      <button
        className="icon-btn"
        title={t("Copiar")}
        onClick={() => {
          void navigator.clipboard?.writeText(text).then(() => {
            setDone(true);
            setTimeout(() => setDone(false), 1500);
          });
        }}
      >
        {done ? <Check size={16} /> : <Copy size={16} />}
      </button>
    </div>
  );
}

export function CloseX({ onClick }: { onClick: () => void }) {
  return (
    <button className="icon-btn" onClick={onClick} aria-label={t("Cerrar")}>
      <X size={18} />
    </button>
  );
}

/** A small, safe Markdown renderer for README files (text only: no HTML, no images, no links out of http/https). */
export function Markdown({ text }: { text: string }) {
  const body = text.replace(/^---\n[\s\S]*?\n---\n/, "");
  const blocks: ReactNode[] = [];
  const lines = body.split("\n");
  let i = 0;
  const inline = (s: string, key: number): ReactNode[] => {
    const out: ReactNode[] = [];
    const re = /(`[^`]+`|\*\*[^*]+\*\*|\[[^\]]+\]\((https?:\/\/[^)\s]+)\))/g;
    let last = 0;
    let m: RegExpExecArray | null;
    let n = 0;
    while ((m = re.exec(s))) {
      if (m.index > last) out.push(s.slice(last, m.index));
      const tok = m[0];
      if (tok.startsWith("`")) out.push(<code key={`${key}-${n++}`}>{tok.slice(1, -1)}</code>);
      else if (tok.startsWith("**")) out.push(<b key={`${key}-${n++}`}>{tok.slice(2, -2)}</b>);
      else {
        const label = tok.slice(1, tok.indexOf("]("));
        out.push(
          <a key={`${key}-${n++}`} href={m[2]} target="_blank" rel="noreferrer">
            {label}
          </a>,
        );
      }
      last = m.index + tok.length;
    }
    if (last < s.length) out.push(s.slice(last));
    return out;
  };
  while (i < lines.length) {
    const l = lines[i];
    if (l.startsWith("```")) {
      const code: string[] = [];
      i++;
      while (i < lines.length && !lines[i].startsWith("```")) code.push(lines[i++]);
      i++;
      blocks.push(
        <pre key={i}>
          <code>{code.join("\n")}</code>
        </pre>,
      );
      continue;
    }
    const h = /^(#{1,3})\s+(.*)$/.exec(l);
    if (h) {
      const H = (`h${h[1].length}` as "h1" | "h2" | "h3");
      blocks.push(<H key={i}>{inline(h[2], i)}</H>);
      i++;
      continue;
    }
    if (/^\s*[-*]\s+/.test(l)) {
      const items: ReactNode[] = [];
      while (i < lines.length && /^\s*[-*]\s+/.test(lines[i])) {
        items.push(<li key={i}>{inline(lines[i].replace(/^\s*[-*]\s+/, ""), i)}</li>);
        i++;
      }
      blocks.push(<ul key={`u${i}`}>{items}</ul>);
      continue;
    }
    if (l.trim()) {
      const para: string[] = [];
      while (i < lines.length && lines[i].trim() && !/^(#{1,3}\s|```|\s*[-*]\s)/.test(lines[i])) para.push(lines[i++]);
      blocks.push(<p key={`p${i}`}>{inline(para.join(" "), i)}</p>);
      continue;
    }
    i++;
  }
  return <div className="md">{blocks}</div>;
}
