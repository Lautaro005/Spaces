# {{name}}

{{description}}

Space **estático**: Spaces sirve `index.html`, `style.css` y `app.js` tal cual, sin instalar nada.

- Para usar un modelo, la página llama a `/_spaces/v1/chat/completions` (formato OpenAI). Spaces lo
  manda al modelo elegido si está en `models` de `space.json`.
- La página no tiene acceso a internet salvo que le des el permiso en la app.
