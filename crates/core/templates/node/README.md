# {{name}}

{{description}}

Space de **Node**. Spaces lo prepara con `npm install --ignore-scripts` y lo corre con `npm start`
en el puerto de `space.json` (variable `PORT`). Para Vite, cambiá `start` por
`vite --host 127.0.0.1 --port $PORT` y sumá `vite` a las dependencias.

- Los modelos se usan a través de Spaces: `SPACES_API_URL` + `SPACES_TOKEN` (formato OpenAI). Solo
  los de `models` en `space.json`.
