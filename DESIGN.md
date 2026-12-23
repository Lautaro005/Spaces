# Spaces: diseño

Un estante de cartuchos. Cada space es un cartucho: **enchufado = corriendo**; detenido = afuera de la ranura, con los
contactos a la vista. El objeto dice el estado, no decora. Es la dirección común de la familia AI WorkStudio, con el
objeto, el color y el ancho de letra propios de Spaces.

## Base (app: `apps/desktop/src/styles.css`, sitio: `site/assets/site.css`)

- **Color:** neutros de la familia (`--desk`, `--bar`, `--card`, `--ink`, `--muted`, `--rule`, `--edge`) y rosa `#f2549f`
  con texto tinta. El rosa es relleno, nunca texto ni línea fina. En la app marca solo lo que está corriendo; en el sitio
  llena el inicio y el cierre. `--danger` solo para errores y borrar. Claro y oscuro.
- **Letra:** Archivo variable; títulos 800 con ancho 74%. JetBrains Mono solo en comandos, rutas y código.
- **Forma:** esquina 12 px, borde de 1,5 px (2 px en cartuchos). Sombra solo en modales. Sin degradados ni brillos.
- **Controles:** el botón principal es tinta y hay uno por pantalla; lo elegido va con relleno tinta. 36 px en la app, 44 px
  en el sitio y en el celular. Los estados llevan círculo lleno o vacío y la palabra.
- **Movimiento:** 120 a 320 ms, `cubic-bezier(.23, 1, .32, 1)`, solo `transform` y `opacity`; con movimiento reducido no se
  mueve nada. En la app se mueve el cartucho al enchufarse y nada más.
- **Textos:** español e inglés, frases cortas, sin etiquetas arriba de los títulos, sin numerar secciones y sin datos
  inventados.

## El sitio

Pedila, enchufala (los cinco cartuchos se pueden enchufar) → el recorrido con scroll en el que un pedido se vuelve
cartucho y entra en la ranura (el momento principal; en el celular queda fijo arriba) → funciones → tipos → MCP y modelos
→ familia → preguntas → instalar. Las capturas se sacan de la app con `./preview.sh`.
