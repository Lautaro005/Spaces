// Spaces serves this page and proxies /_spaces/v1 to your models (the ones space.json allows),
// so no key ever lives in the page.
const API = "/_spaces/v1";
const sel = document.getElementById("model");
const out = document.getElementById("out");

fetch(API + "/models").then((r) => r.json()).then((d) => {
  for (const m of d.data || []) sel.add(new Option(m.id, m.id));
  if (!sel.options.length) out.textContent = "No hay modelos permitidos: agregalos en «models» de space.json.";
}).catch(() => { out.textContent = "La API de modelos no respondió."; });

document.getElementById("ask").addEventListener("submit", async (e) => {
  e.preventDefault();
  const prompt = document.getElementById("prompt").value.trim();
  if (!prompt || !sel.value) return;
  out.textContent = "…";
  try {
    const r = await fetch(API + "/chat/completions", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ model: sel.value, messages: [{ role: "user", content: prompt }] }),
    });
    const d = await r.json();
    out.textContent = d.choices ? d.choices[0].message.content : (d.error?.message || "Error");
  } catch (err) {
    out.textContent = String(err);
  }
});
