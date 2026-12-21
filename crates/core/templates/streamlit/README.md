# {{name}}

{{description}}

Space de **Streamlit**. Spaces lo prepara con `uv sync` (crea `.venv` en esta carpeta) y lo corre con
`uv run streamlit run app.py` en el puerto de `space.json` (variable `PORT`).

- `spaces_api.py` habla con tus modelos a través de Spaces (`SPACES_API_URL` + `SPACES_TOKEN`):
  `spaces_api.models()` y `spaces_api.chat(modelo, mensajes)`. Solo los modelos de `models` en
  `space.json`.
- Sin permiso de internet, el space solo puede bajar sus dependencias al prepararse.
