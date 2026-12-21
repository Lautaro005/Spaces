# {{name}}

{{description}}

Space de tipo **herramienta**: no tiene interfaz. Cada función de `tool.py` declarada en `tools` de
`space.json` aparece como tool MCP (`<slug>__<función>`) para cualquier IA conectada a Spaces.

- Protocolo: una línea JSON por stdin (`{"tool": "...", "args": {...}}`) y una por stdout
  (`{"result": ...}` o `{"error": "..."}`). Los logs van a stderr.
- Para usar un modelo: `spaces_api.chat(modelo, mensajes)` (solo los de `models` en `space.json`).
