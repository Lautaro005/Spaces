// Shared by every page: language (es/en), install box, latest release, docs table of contents.
(() => {
  const root = document.documentElement;
  const saved = (() => { try { return localStorage.getItem("sp-lang"); } catch { return null; } })();
  const fromUrl = new URLSearchParams(location.search).get("lang");
  let lang = fromUrl || saved || ((navigator.language || "es").toLowerCase().startsWith("es") ? "es" : "en");
  if (lang !== "es" && lang !== "en") lang = "es";
  const RAW = "https://raw.githubusercontent.com/Lautaro005/Spaces/main";
  const T = {
    es: { copy: "Copiar", copied: "¡Copiado!", unix: "Instala la app (en macOS, en Aplicaciones) y el comando spaces.", win: "En PowerShell. Instala la app para tu usuario y el comando spaces.", dl: (ext, tag) => `Descargar ${ext} · ${tag}`, latest: (t) => `Última versión: ${t}`, on: "Corriendo", off: "Detenida", running: (n) => `${n} corriendo` },
    en: { copy: "Copy", copied: "Copied!", unix: "Installs the app (on macOS, in Applications) and the spaces command.", win: "In PowerShell. Installs the app for your user and the spaces command.", dl: (ext, tag) => `Download ${ext} · ${tag}`, latest: (t) => `Latest version: ${t}`, on: "Running", off: "Stopped", running: (n) => `${n} running` },
  };
  const listeners = [];
  const setLang = (l) => {
    lang = l;
    root.lang = l;
    try { localStorage.setItem("sp-lang", l); } catch {}
    document.querySelectorAll("[data-set-lang]").forEach((b) => { b.classList.toggle("on", b.dataset.setLang === l); b.setAttribute("aria-pressed", String(b.dataset.setLang === l)); });
    const title = document.querySelector(`meta[name="title-${l}"]`);
    if (title) document.title = title.content;
    listeners.forEach((f) => f());
  };
  document.querySelectorAll("[data-set-lang]").forEach((b) => b.addEventListener("click", () => setLang(b.dataset.setLang)));

  const isWin = /Windows/i.test(navigator.userAgent);
  const cmds = { unix: `curl -fsSL ${RAW}/install.sh | sh`, win: `irm ${RAW}/install.ps1 | iex` };
  document.querySelectorAll("[data-install]").forEach((box) => {
    let os = isWin ? "win" : "unix";
    const copy = box.querySelector("[data-copy]");
    const render = () => {
      box.querySelectorAll("[data-os]").forEach((b) => { b.classList.toggle("on", b.dataset.os === os); b.setAttribute("aria-pressed", String(b.dataset.os === os)); });
      box.querySelector("[data-cmd]").textContent = cmds[os];
      const note = box.querySelector("[data-note]");
      if (note) note.textContent = T[lang][os];
      box.querySelector(".p").textContent = os === "win" ? ">" : "$";
      copy.textContent = T[lang].copy;
    };
    box.querySelectorAll("[data-os]").forEach((b) => b.addEventListener("click", () => { os = b.dataset.os; render(); }));
    copy.addEventListener("click", async () => {
      try { await navigator.clipboard.writeText(cmds[os]); copy.textContent = T[lang].copied; setTimeout(() => (copy.textContent = T[lang].copy), 1500); } catch {}
    });
    listeners.push(render);
  });

  // Latest release: point the download link at this system's installer.
  const dl = document.querySelector("[data-download]");
  const ver = document.querySelectorAll("[data-version]");
  if (dl || ver.length) {
    let rel = null, asset = null;
    const paint = () => {
      if (!rel) return;
      if (dl && asset) { dl.href = asset.browser_download_url; dl.textContent = T[lang].dl(asset.name.split(".").pop().toUpperCase(), rel.tag_name); }
      ver.forEach((v) => (v.textContent = T[lang].latest(rel.tag_name)));
    };
    fetch("https://api.github.com/repos/Lautaro005/Spaces/releases/latest")
      .then((r) => (r.ok ? r.json() : null))
      .then((r) => {
        if (!r) return;
        rel = r;
        const ua = navigator.userAgent;
        const want = /Windows/i.test(ua) ? /x64-setup\.exe$/ : /Mac/i.test(ua) ? /\.dmg$/ : /\.AppImage$/;
        asset = (r.assets || []).find((a) => want.test(a.name));
        paint();
      })
      .catch(() => {});
    listeners.push(paint);
  }

  // The shelf: a click plugs a cartridge in or takes it out.
  const rack = document.querySelector("[data-rack]");
  if (rack) {
    const slots = [...rack.querySelectorAll(".slot")];
    const on = (s) => s.getAttribute("aria-pressed") === "true";
    const paint = () => {
      slots.forEach((s) => {
        s.querySelector(".cart").classList.toggle("in", on(s));
        s.querySelector("[data-state]").textContent = T[lang][on(s) ? "on" : "off"];
      });
      document.querySelector("[data-running]").textContent = T[lang].running(slots.filter(on).length);
    };
    slots.forEach((s) => s.addEventListener("click", () => {
      s.setAttribute("aria-pressed", String(!on(s)));
      s.querySelector(".cart").classList.remove("first");
      paint();
    }));
    listeners.push(paint);
  }

  // Ask, build, test, plug in: the cartridge follows the scroll. Without motion it stays finished.
  const build = document.querySelector("[data-build]");
  if (build && !matchMedia("(prefers-reduced-motion: reduce)").matches) {
    const steps = [...build.querySelectorAll(".step")];
    const stage = build.querySelector(".stage");
    const clamp = (x) => Math.max(0, Math.min(1, x));
    let queued = false;
    const update = () => {
      queued = false;
      // On a phone the stage covers the top: read from the middle of what is left.
      const top = getComputedStyle(stage).top === "0px" ? stage.offsetHeight : 0;
      const eye = top + (innerHeight - top) / 2;
      let step = 1;
      steps.forEach((s, k) => { if (s.getBoundingClientRect().top < eye) step = k + 1; });
      // It comes down during the last step and goes in once it is centred.
      const last = steps[3].getBoundingClientRect();
      const p = clamp((eye - last.top + last.height * 0.5) / (last.height * 0.9));
      const plug = p * p * (3 - 2 * p);
      stage.style.setProperty("--plug", clamp(plug / 0.85).toFixed(3));
      stage.style.setProperty("--seat", clamp((plug - 0.85) / 0.15).toFixed(3));
      build.dataset.step = step === 4 && plug < 0.97 ? 3 : step;
    };
    const ask = () => { if (!queued) { queued = true; requestAnimationFrame(update); } };
    addEventListener("scroll", ask, { passive: true });
    addEventListener("resize", ask);
    update();
  }

  // Docs: highlight the section on screen.
  const toc = document.querySelectorAll(".toc a");
  // English sections use "<id>-en" anchors.
  const fixToc = () => toc.forEach((a) => {
    const base = (a.dataset.id ||= a.getAttribute("href").slice(1));
    const id = lang === "en" && document.getElementById(base + "-en") ? base + "-en" : base;
    a.setAttribute("href", "#" + id);
  });
  listeners.push(fixToc);
  fixToc();
  if (toc.length) {
    const map = new Map([...toc].map((a) => [a.dataset.id, a]));
    const io = new IntersectionObserver((es) => {
      es.forEach((e) => {
        if (e.isIntersecting) {
          toc.forEach((a) => a.classList.remove("on"));
          map.get(e.target.id)?.classList.add("on");
        }
      });
    }, { rootMargin: "-80px 0px -70% 0px" });
    toc.forEach((a) => {
      const base = a.dataset.id;
      map.set(base + "-en", a);
      [base, base + "-en"].forEach((id) => { const el = document.getElementById(id); if (el) io.observe(el); });
    });
  }

  setLang(lang);
})();
