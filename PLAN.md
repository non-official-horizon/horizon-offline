# Plan: autocompletado personalizado por servidor de Minecraft

## Objetivo y alcance

Permitir que el jugador personalice el autocompletado del chat multijugador de Horizon desde Ajustes o editando archivos JSON: añadir comandos, ocultar comandos de la lista y añadir o sustituir sugerencias de argumentos. Un mismo perfil puede servir para varias IPs o dominios mediante `alias`.

Los perfiles se aplican al escribir comandos en el chat. Pulsar Tab completa texto; pulsar Enter sigue enviando el comando escrito por la ruta normal. El servidor decide qué comandos acepta y qué permisos exige. El perfil no afecta al chat normal, a los bloques de comandos, a los diálogos ni a la seguridad de los comandos firmados o ejecutados desde un clic. Tampoco traduce protocolos ni hace falta instalar nada en el servidor.

## 1. Ubicación, nombre y selección del perfil

Guardar los archivos en `<game-dir>/custom-commands/`. Resolver el directorio de juego efectivo después de aplicar `--game-dir`, como hace el cliente en [`game.rs`](crates/horizon-client/src/game.rs#L792). Si se pasa `--player-dir`, el selector toma los servidores guardados del `servers.dat` del jugador y los perfiles siguen en el directorio de juego. El directorio es opcional; Horizon no crea archivos de ejemplo al arrancar.

Formato: `<ip-o-dominio>.<puerto>.json`. Ejemplos:

| Dirección de conexión | Archivo |
| --- | --- |
| `play.ejemplo.net` o `play.ejemplo.net:25565` | `play.ejemplo.net.25565.json` |
| `play.ejemplo.net:25566` | `play.ejemplo.net.25566.json` |
| `192.168.1.20:25565` | `192.168.1.20.25565.json` |
| `[2001:db8::1]:25565` | `~ipv6-20010db8000000000000000000000001.25565.json` |

- Usar la dirección que el jugador eligió antes de resolver DNS, SRV o el túnel. No deducir que dos dominios comparten perfil porque resuelven a la misma IP. Los alias tampoco alteran la conexión.
- Reutilizar [`horizon_protocol::servers::parse_address`](crates/horizon-protocol/src/servers.rs#L163) para la sintaxis y validar adicionalmente el host antes de usarlo como nombre de archivo. Normalizar dominios a minúsculas, con IDNA en ASCII cuando corresponda y sin el punto final de un FQDN. Canonicalizar IPv4 e IPv6. Para IPv6, usar 32 dígitos hexadecimales en minúsculas con el prefijo reservado `~ipv6-`; así las distintas formas de escribir la misma IP comparten el perfil y el nombre funciona en Windows. Rechazar separadores de ruta, caracteres de control, hosts inválidos y puertos fuera de `1..=65535`.
- Separar el puerto de un nombre de perfil por el último punto anterior a `.json`. Un alias es una dirección de conexión (`host`, `host:puerto`, IPv6 sin puerto o `[IPv6]:puerto`). Si omite el puerto, hereda **el del archivo que declara el alias**, incluso cuando no sea `25565`. Una dirección de conexión sin puerto conserva el valor por defecto de Minecraft (`25565`).
- Dar prioridad al nombre exacto. Solo cuando el archivo exacto no existe, buscar alias en los otros perfiles válidos; deduplicar alias equivalentes del mismo archivo. Si varios perfiles válidos reclaman la misma dirección, no elegir por orden de directorio: registrar el conflicto y usar el autocompletado habitual. Un archivo exacto inválido se registra y vuelve al comportamiento habitual, sin sustituirlo silenciosamente por un alias.
- Leer archivos regulares de nombres válidos dentro del directorio. Limitar tanto el tamaño leído como la cantidad de entradas de un perfil. Archivo ilegible, JSON inválido, versión no soportada o perfil ambiguo no deben impedir la conexión. Registrar el problema una vez por intento con el archivo y la causa; una carpeta inexistente o un servidor sin perfil son situaciones normales.
- Cargar el perfil una vez por conexión; releer al reconectar o al transferir a otra dirección. La reconfiguración de un backend detrás del mismo proxy conserva el perfil del endpoint y reconstruye sus reglas sobre el árbol nuevo. No leer archivos ni resolver nombres al pulsar teclas.

## 2. Contrato JSON v1

Ejemplo: `custom-commands/play.ejemplo.net.25565.json`.

```json
{
  "version": 1,
  "alias": [
    "mc.ejemplo.net",
    "192.168.1.20",
    "192.168.1.20:25566"
  ],
  "add": [
    {
      "command": "warp",
      "arguments": [
        {
          "name": "destino",
          "type": "word",
          "suggestions": ["spawn", "tienda", "minas"]
        }
      ]
    },
    {
      "command": "spawn"
    }
  ],
  "hide": ["/plugins"],
  "suggestions": [
    {
      "path": "/server <servidor>",
      "mode": "append",
      "values": ["survival", "creative"]
    },
    {
      "path": "/kit <nombre>",
      "mode": "replace",
      "values": ["inicio", "granja"]
    }
  ]
}
```

| Campo | Comportamiento |
| --- | --- |
| `version` | Obligatorio. Esta implementación acepta `1`. |
| `alias` | Direcciones adicionales del mismo perfil. Opcional, por defecto `[]`. |
| `add` | Comandos raíz adicionales. `command` es el literal sin `/`; `arguments` es una secuencia opcional. Cada argumento tiene `name`, `type: "word"` y una lista opcional `suggestions`. Se sugiere texto, no se registra un ejecutor. |
| `hide` | Literales raíz con `/`. Se ocultan al completar el nombre del comando; siguen siendo analizables y se pueden escribir y enviar manualmente. |
| `suggestions` | Reglas para un argumento existente en el árbol efectivo, incluido uno añadido por `add`. Cada regla tiene `path`, `mode` (`append` o `replace`) y `values`. |

`add`, `hide` y `suggestions` también son opcionales. `path` es la ruta Brigadier: `/` inicial, literales y nombres de argumentos entre `< >`, por ejemplo `/party invite <jugador>`. `<jugador>` debe ser el nombre anunciado por el servidor, no la traducción ni un valor introducido por el jugador. `append` conserva las sugerencias originales y suma las locales; `replace` sustituye las de ese argumento. `replace` con `[]` las suprime. Si una regla apunta a un argumento añadido localmente, el modo se aplica sobre su lista `arguments[].suggestions`.

- Validar con tipos de `serde` y `serde_json`. Rechazar campos desconocidos, tipos no soportados, literales o rutas mal formados y reglas repetidas para la misma ruta. Las sugerencias de `word` deben ser aceptables para el parser `Word`; para una regla sobre un nodo del servidor, validar texto utilizable en el chat sin presuponer que su parser es `Word`. Rechazar valores vacíos, saltos de línea y caracteres de control.
- Una vez validada la estructura, resolver las reglas contra cada árbol recibido. Si un `add` colisiona con un literal anunciado o local, conservar la definición existente; usar `suggestions` para cambiar las opciones del servidor. Si una ruta no existe, ignorar esa regla y conservar las demás. No advertir por rutas de servidor antes de recibir su árbol. `hide` prevalece en la lista raíz aunque el comando se haya añadido con `add`.
- Para v1, admitir rutas directas de literales y argumentos; no clonar ni sobreescribir nodos compartidos al seguir redirecciones Brigadier. Una regla sobre una ruta que solo existe a través de un redirect no se aplica; se puede configurar la ruta canónica. Quedan fuera los árboles nuevos con bifurcaciones, los alias de comandos que reescriben lo enviado y la descarga de perfiles.

## 3. Integración en el cliente

1. **Cargador del perfil.** Añadir un módulo de gameplay, por ejemplo [`game/custom_commands.rs`](crates/horizon-client/src/game/custom_commands.rs), con lectura, resolución dirección → archivo y validación. Separar la resolución pura del acceso a disco para probar ambos pasando una ruta de instancia explícita. Usar logs para los avisos; si se muestra alguno en la interfaz, usar claves de traducción del juego.
2. **Estado por conexión.** Cargar en `join_server` de [`game/remote.rs`](crates/horizon-client/src/game/remote.rs#L1014) para conexiones de red con dirección de servidor, incluyendo entrada directa, lista guardada, LAN y transferencias. Excluir el `Pipe` del servidor integrado y Studio/reproducciones, aunque también tengan un `Remote`. Guardar el perfil seleccionado y su vista compilada en la conexión; descartarlos al salir o cambiar de servidor.
3. **Árbol de presentación.** Conservar el árbol sin personalización que ya usan la firma y `verify_command` en [`game/remote_chat.rs`](crates/horizon-client/src/game/remote_chat.rs#L248), así como los otros editores. El `ChatScreen` del multijugador usa una vista propia cuando hay un perfil. Sin perfil, todos conservan sus rutas actuales. Antes del primer `C::Commands`, la vista personalizada parte de un árbol vacío más los comandos locales de Horizon y los definidos por `add`: así una lista inventada de comandos vanilla no oculta una definición local ni sugiere comandos que el servidor nunca anunció. Aplicar esa misma base cuando el árbol recibido no tiene comandos.
4. **Reconstrucción de la vista.** En `C::Commands` de [`game/remote.rs`](crates/horizon-client/src/game/remote.rs#L5243), decodificar con `network::from_packet` como ahora. Recrear la vista desde el árbol recién recibido y el perfil, manteniendo los redirects, parsers, permisos y proveedores del servidor. Al entrar en `Event::Reconfiguring`, invalidar la vista del backend anterior y volver a la base temporal; al recibir el siguiente árbol, recompilar las rutas. Si el chat ya está abierto al cambiar el árbol, invalidar el parseo, las sugerencias visibles y las solicitudes pendientes, y volver a calcular sin tocar el texto ni el cursor.
5. **Construcción y políticas.** Reutilizar los nodos y el parser de [`horizon-command`](crates/horizon-command/src/lib.rs#L840) para los literales y argumentos adicionales. Los valores JSON deben tener almacenamiento propio; `Suggests::Fixed` está definido para listas estáticas de Rust. Resolver las reglas contra los nodos de la vista, fuera del bucle de teclado. Aplicar `hide` al producir candidatos raíz, sin quitar nodos del árbol de parseo. Mantener la metadata de autocompletado separada de los identificadores de ejecución.
6. **Completar y combinar.** Extender la ruta de `client_suggestions_asking` y `ChatScreen::update_command_info` / `server_suggestions` en [`horizon-client-render/src/chat.rs`](crates/horizon-client-render/src/chat.rs#L1487) para usar la política compilada solo en el chat que la recibe. Reutilizar el contexto Brigadier, `SuggestionsBuilder` y `merge_suggestions`. Filtrar por lo que se ha escrito hasta el cursor, respetar los rangos de reemplazo (incluidos UTF-16 del servidor y UTF-8 internos) y el sufijo detrás del cursor. Para `append`, deduplicar coincidencias entre las dos fuentes tras normalizar rangos y conservar el tooltip del servidor cuando ambas ofrecen el mismo texto. Mantener intacto el comportamiento de las listas sin reglas.
7. **Respuestas tardías o ausentes.** En un `append` con `AskServer`, mostrar las opciones locales de inmediato cuando haya coincidencias; combinar la respuesta si todavía corresponde al mismo chat, entrada, cursor y árbol. No reemplazar una sugerencia que el usuario ya aplicó. Para `replace`, omitir el proveedor original de ese nodo, incluida su solicitud remota. Si otro nodo elegible del mismo contexto también requiere `AskServer` y la respuesta no permite atribuir candidatos por nodo, omitir esa regla de `replace` en el contexto ambiguo; no suprimir las sugerencias ajenas. Filtrar también los candidatos remotos que propongan un comando raíz oculto, usando el texto resultante de aplicar su reemplazo, no solo el fragmento recibido. No aplicar `hide` a argumentos cuyo valor tenga el mismo nombre.

## 4. Servidores antiguos y proxies

- Si ViaVersion o una combinación de traductores presenta al cliente un protocolo compatible con Horizon, el perfil se aplica igual que en un servidor actualizado. ViaRewind por sí solo cubre la dirección contraria: clientes antiguos entrando a servidores más nuevos.
- Si un proxy entrega un árbol parcial, `add` rellena los comandos ausentes. Si entrega un árbol vacío o no envía `Commands`, `add` y sus listas estáticas funcionan igualmente gracias a la vista inicial. Una regla para un argumento no anunciado solo puede aplicarse si el perfil define ese argumento en `add`.
- Las sugerencias dinámicas dependen de lo que anuncie y responda el servidor o proxy. No crear un protocolo de completado legado ni consultar el servidor para descubrir comandos ausentes del árbol. Si una versión antigua ya funciona por el adaptador de Horizon, probar el comportamiento con él; [`HORIZON_OLDER_SERVERS`](crates/horizon-client/src/net.rs#L723) es experimental y este trabajo no amplía su cobertura.

## 5. Ajustes → Comandos por servidor

- **Selector de servidor.** Abrir la pantalla desde los ajustes de Horizon, tanto en el menú principal como en pausa. Mostrar una lista con los servidores guardados y los perfiles existentes, con filtro por nombre o dirección. Preseleccionar el servidor actual si hay una conexión de red y ofrecer **Añadir dirección** para un servidor que no esté guardado. Mostrar la dirección y el puerto efectivos del perfil. Si se accede por un alias, indicar qué perfil se está editando y a qué otras direcciones se aplicarán los cambios.
- **Editor de un perfil.** Agrupar las reglas en tres listas: **Comandos añadidos**, **Comandos ocultos** y **Sugerencias de argumentos**. Cada lista permite añadir, editar y quitar filas. Un comando añadido solo requiere su nombre; los argumentos opcionales se despliegan al editarlo. Para cambiar sugerencias, pedir la ruta del argumento, ofrecer **Añadir a las sugerencias** o **Reemplazar sugerencias** y editar los valores en una lista. Mostrar los alias en una sección plegable. Ninguna operación requiere editar JSON a mano ni conectarse al servidor.
- **Validación y navegación.** Reutilizar las reglas de dirección, resolución y validación del formato v1. Señalar errores junto al campo correspondiente y explicar conflictos de alias o archivos inválidos. Validar la sintaxis al editar; comprobar si una ruta existe solo cuando se dispone del árbol del servidor correspondiente. Reutilizar los controles y el estilo de Ajustes, con etiquetas traducibles, foco visible y navegación por teclado, ratón y mando.
- **Guardar y cancelar.** Guardar explícitamente en el mismo archivo JSON que usa el cargador. Mantener el borrador si falla la escritura, proteger el archivo anterior mediante un reemplazo atómico y avisar si cambió en disco desde que se abrió. Si el perfil existente no se puede leer o validar, mostrar el problema sin sobrescribirlo. Al volver o cambiar de servidor con cambios pendientes, ofrecer guardar, descartar o seguir editando. Confirmar antes de eliminar un perfil e indicar qué direcciones pueden verse afectadas. Mostrar que los cambios se aplican en la próxima conexión.

## 6. Verificación y orden de entrega

1. **Formato y resolución.** Pruebas sobre un directorio temporal para coincidencia exacta, puerto por defecto y no estándar, IPv4/IPv6, mayúsculas, alias con puerto heredado y explícito, duplicados, nombre exacto con prioridad, JSON inválido y ausencia de perfil. Verificar que no se generan rutas fuera de `custom-commands/` y que un archivo inválido no bloquea el acceso al servidor.
2. **Compilación de reglas.** Probar un árbol conocido y uno vacío: `add` con y sin argumentos, colisión con un comando real, `hide` sin romper el parseo, `append` y `replace` sobre un argumento existente y sobre uno local, `replace` vacío, ruta inexistente o redirigida y reconstrucción ante un árbol con otros nodos.
3. **Comportamiento del chat.** Integrar una prueba donde Tab completa `/warp t` a `/warp tienda`, preservando texto detrás del cursor. Simular una respuesta remota con valores duplicados, tooltips y rangos UTF-16; comprobar que se combinan una sola vez, que `replace` no pide el proveedor sustituido y que una respuesta antigua tras editar, mover el cursor o cambiar el árbol no modifica la lista. Comprobar que `append` sigue mostrando sus valores cuando el servidor no responde.
4. **Regresiones de conexión y seguridad.** Verificar que el perfil no se filtra a otra dirección ni al servidor integrado, que la reconfiguración elimina las reglas del árbol anterior y que la transferencia selecciona el perfil del destino. Comprobar que un perfil no cambia qué argumentos se firman (`/msg` o `/tell`), ni hace que un comando recibido por un clic omita la confirmación. Comparar el chat sin perfil, el texto sin `/` y el editor de bloques de comandos con su comportamiento actual.
5. **Editor en Ajustes.** Crear un perfil sin conexión, editarlo desde una dirección que coincida por alias y comprobar que se guarda en el mismo JSON y se aplica al reconectar. Verificar que cancelar conserva el archivo, que un fallo de escritura conserva el borrador y el archivo anterior, y que un cambio externo o un JSON inválido no se sobrescriben. Recorrer con teclado y mando la selección de servidor, la edición y el guardado.
6. **Prueba manual y documentación.** Probar el mismo perfil por nombre exacto y por alias en un servidor actual; repetir en un servidor antiguo detrás de un proxy compatible cuando esté disponible. Cubrir la ausencia de árbol con una prueba controlada aunque no se disponga de un servidor legado. Documentar el acceso desde Ajustes, la ubicación, el esquema, un ejemplo, la reconexión y los límites en [`docs/native-client.md`](docs/native-client.md). Ejecutar comprobaciones ligeras de formato y diff; las pruebas unitarias y compilaciones pesadas se ejecutan solo con autorización explícita, de acuerdo con [`AGENTS.md`](AGENTS.md). Cualquier partida de prueba debe usar la instancia y variables temporales que indica ese archivo.

**Criterio de aceptación:** desde Ajustes, el jugador puede elegir un servidor, añadir `/warp` con la sugerencia `tienda`, ocultar un comando y modificar las sugerencias de un argumento sin editar JSON. Tras guardar y conectar por el dominio principal o un alias, puede completar `/warp tienda` incluso sin árbol recibido, y Enter sigue enviando exactamente el comando que escribió o completó.
