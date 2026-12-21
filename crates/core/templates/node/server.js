import express from "express";

// Spaces gives every space its models through a local API (OpenAI format) and a token of its own.
const API = process.env.SPACES_API_URL || "http://127.0.0.1:47992/v1";
const TOKEN = process.env.SPACES_TOKEN || "";
const PORT = Number(process.env.PORT || 3000);

const app = express();
app.use(express.json({ limit: "1mb" }));
app.use(express.static("public"));

const call = (path, body) =>
  fetch(API + path, {
    method: body ? "POST" : "GET",
    headers: { Authorization: `Bearer ${TOKEN}`, "Content-Type": "application/json" },
    body: body ? JSON.stringify(body) : undefined,
  }).then((r) => r.json());

app.get("/api/models", async (_req, res) => {
  try {
    res.json((await call("/models")).data?.map((m) => m.id) ?? []);
  } catch {
    res.json([]);
  }
});

app.post("/api/ask", async (req, res) => {
  const { model, prompt } = req.body ?? {};
  if (!model || !prompt) return res.status(400).json({ error: "model and prompt" });
  const d = await call("/chat/completions", { model, messages: [{ role: "user", content: prompt }] });
  res.json({ answer: d.choices?.[0]?.message?.content ?? d.error?.message ?? "error" });
});

app.listen(PORT, "127.0.0.1", () => console.log(`{{name}} on http://127.0.0.1:${PORT}`));
