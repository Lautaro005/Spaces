# {{name}}

{{description}}

Space de **Docker**. Spaces construye el `Dockerfile` de esta carpeta (o usa `image` de
`space.json`) y lo corre con el puerto publicado solo en `127.0.0.1`, sin privilegios, con límites
de memoria y CPU, y la carpeta montada en `/space`. La app escucha en la variable `PORT`.

- Correr un space de Docker pide tu confirmación en la app la primera vez.
- Los modelos: `SPACES_API_URL` (apunta a `host.docker.internal`) + `SPACES_TOKEN`. En Linux,
  Docker no llega al loopback de la compu, así que todavía no hay modelos dentro de Docker.
