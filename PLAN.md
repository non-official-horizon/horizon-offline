# Avatares de Ely.by en Manage Accounts

## Objetivo

Precargar al iniciar el cliente las caras de las cuentas guardadas de Ely.by. Si la cara ya está en caché, debe aparecer desde el primer fotograma de **Manage Accounts**, incluso sin conexión. Si el usuario entra antes de que haya una cara disponible, la fila debe mostrar un icono con un signo de interrogación (`?`) en el mismo espacio de **32 × 32 unidades de la interfaz**. Al terminar la descarga, la cara sustituye al icono sin parpadeo ni cambios de posición.

El mismo comportamiento debe funcionar al acceder desde el menú principal y desde **Switch Account** en el menú de pausa.

## Diagnóstico

- En [`title/accounts.rs`](crates/horizon-client/src/title/accounts.rs), `Title::open_accounts` crea una caché `Avatars` nueva en cada apertura. La primera consulta de una cuenta se inicia al dibujar su fila. Hasta que llega la respuesta, la rama de Ely.by no dibuja nada en el espacio de la cara, por lo que se ve el fondo de la fila.
- En [`skins.rs`](crates/horizon-client-render/src/skins.rs), `fetch_ely_face` consulta el perfil y vuelve a descargar la skin en cada actualización con éxito, incluso si es la misma. Ya existen validación de URLs de Ely.by, límites de descarga, procesamiento de skins y extracción de la cara y su capa exterior.
- La carga temprana de cuentas está en [`game.rs`](crates/horizon-client/src/game.rs) (`run`) y [`game/accounts.rs`](crates/horizon-client/src/game/accounts.rs) (`Options::load_accounts`). Ese punto ya dispone del directorio de datos del jugador y de las cuentas guardadas, antes de crear el menú.

## Comportamiento esperado

| Situación | Qué muestra la fila | Trabajo en segundo plano |
| --- | --- | --- |
| Hay una cara guardada y la comprobación sigue vigente | Cara guardada | Ninguna petición |
| Hay una cara guardada y ya toca comprobarla | Cara guardada | Consultar el perfil y descargar la skin solo si cambió su identificador |
| No hay entrada, o está dañada | `?` mientras no haya una cara disponible | Consultar el perfil y descargar una skin válida si existe |
| Ely.by confirma una nueva skin | Cara anterior o `?` hasta tener la nueva cara lista | Validar y publicar juntas la cara y su capa exterior; guardar el resultado |
| Un perfil válido confirma que no hay skin personalizada | `?` | Registrar la ausencia y respetar el mismo intervalo de comprobación |
| Falla el perfil, la descarga o la validación | Última cara válida, o `?` si nunca hubo una | Esperar antes de reintentar |
| La fila no cabe en el atlas o falta su espacio para la textura personalizada | `?` | Mantener disponible la cara en caché |
| La cuenta es local | Cara predeterminada actual | Ninguna consulta de avatares a Ely.by |

## Implementación

### 1. Compartir la caché entre el arranque y los menús

- Crear una instancia compartida por sesión del cliente y directorio de datos. `Options` puede conservar el acceso a la instancia y pasarlo a `Title::open_accounts`; cerrar la pantalla, pasar del menú de carga al menú definitivo o reconstruir `Title` no debe vaciarla.
- Iniciar la precarga justo después de cargar las cuentas en el arranque normal del cliente. Encolar los `Key::Ely { uuid }` guardados, dando prioridad a la cuenta activa de Ely.by, si existe. Precargar también las demás cuentas Ely.by aunque la activa sea local o se haya elegido con `--name`. Si una cuenta guardada necesita volver a iniciar sesión, su avatar público se puede consultar igualmente.
- Leer las entradas locales antes de las comprobaciones de red. La lectura local debe tener su propia ejecución o prioridad, de modo que las solicitudes lentas de Ely.by no impidan recuperar caras que ya están en disco. El menú podrá usar el resultado en cuanto esté en memoria; si se abre antes de que termine esa lectura, se verá temporalmente el `?`.
- Hacer la lectura de caché, las consultas HTTP, la decodificación y las escrituras fuera del hilo de dibujo. El juego debe poder terminar de arrancar sin esperar a Ely.by. Reutilizar las condiciones actuales de disponibilidad del menú de cuentas: sin precarga en servidor dedicado, servidor integrado, invitado de pantalla dividida o modos sin interfaz de cuentas. Las ejecuciones automatizadas deben poder probarlo sin peticiones reales.
- Reutilizar el límite actual de cuatro consultas simultáneas y deduplicar por UUID. Vaciar la cola de precarga aunque el menú no se abra. Si una fila visible todavía espera en cola, puede ganar prioridad sin duplicar el trabajo. Soltar el bloqueo de memoria antes de hacer E/S o decodificar.
- Comprobar que el resultado se refleja en la primera actualización de pantalla disponible, incluso si el usuario no mueve el cursor. Si el ciclo de dibujo no lo garantiza en alguna ruta, solicitar repintado al publicar el resultado, siguiendo el patrón existente de `request_redraw` en `game/accounts.rs`.

### 2. Guardar un registro por cuenta

- Usar un directorio de caché derivado del mismo `player_dir` que usa el gestor de cuentas; ruta propuesta: `.horizon-cache/ely-avatars/<uuid-en-32-hex>.json`. La clave es el UUID, por lo que un cambio de nombre conserva la cara. La ruta nunca se forma con el nombre de la cuenta ni con la URL remota.
- Guardar un registro versionado con la fecha de la última confirmación y, si hay una skin personalizada, su identificador (la URL canónica validada o el hash que contiene) y los **512 bytes RGBA** de la vista previa (`16 × 8`: cara y capa exterior de `8 × 8` cada una). Una marca explícita de «sin skin» permite distinguir ese resultado confirmado de un archivo ausente o ilegible. La caché no necesita guardar el PNG completo, perfiles, tokens ni credenciales.
- Poner un límite de lectura acorde a un registro pequeño (por ejemplo, **4 KiB** para JSON con los píxeles como arreglo de bytes). Validar versión, timestamp, estado, identificador y longitud exacta de los píxeles. Tratar un registro incompleto, inválido o de una versión desconocida como una ausencia recuperable. Una fecha futura o un cambio del reloj no debe impedir futuras comprobaciones de una imagen válida.
- Escribir cada resultado completo en un temporal único del mismo directorio y reemplazar el archivo de destino de forma atómica. Usar como referencia `write_profiles` en [`horizon-account-manager/src/lib.rs`](crates/horizon-account-manager/src/lib.rs), que ya contempla el reemplazo en Windows. Si falla la escritura, conservar el archivo anterior cuando exista y usar el nuevo resultado válido en memoria durante esa sesión. Limpiar los temporales de escritura fallida.
- Contextos concurrentes deben leer registros completos. Dentro del proceso, los trabajos deben verificar que siguen vigentes antes de publicar o escribir. Si dos clientes comparten el mismo directorio, comprobar bajo un bloqueo breve por entrada que una respuesta antigua no sobreescribe un registro más reciente; mantener ese bloqueo fuera de la red y de la interfaz.
- Las cuentas ya guardadas se incorporan automáticamente en el primer arranque con esta versión. No se requiere migración de `horizon-accounts.json` ni cambios en el formato de las credenciales.

### 3. Actualizar solo lo necesario

- En `skins.rs`, separar la consulta de la referencia de skin de la descarga de la vista previa. Reutilizar las comprobaciones existentes de UUID y URL permitida, HTTPS, límites de tiempo y tamaño, decodificación, tratamiento de skins antiguas y `face_layers`. Mantener el comportamiento de `ely_own_textures` y del uso de skins dentro del mundo.
- Diferenciar tres resultados de perfil: **skin válida** con una referencia canónica, **sin skin** confirmado y **fallo**. Una respuesta truncada, un UUID distinto, una propiedad de texturas malformada o una URL de skin que no pasa la validación son fallos; ninguno debe borrar la cara anterior. Comprobar esta distinción en el flujo de avatares, porque el análisis de texturas existente puede reducir entradas inválidas a una referencia ausente.
- Si el identificador coincide con el registro y los píxeles están disponibles, actualizar solo la fecha de comprobación. Si el identificador cambió o faltan píxeles, descargar y procesar la nueva imagen. Publicar la nueva referencia solo junto con la cara validada. Si la descarga falla, conservar tanto la cara como la referencia anteriores para que un reintento siga detectando el cambio pendiente.
- Al confirmar un perfil sin skin, retirar la cara previa de memoria y guardar el estado confirmado en disco. Si falla el almacenamiento, mostrar `?` en esa sesión y volver a comprobar cuando corresponda. No tratar un error HTTP o de decodificación como confirmación de que la skin se quitó.
- Política propuesta: considerar vigente durante **5 minutos** una comprobación exitosa (con skin o sin ella); tras un fallo, esperar **60 segundos** antes de volver a intentarlo en esa sesión. Usar un reloj monotónico para la espera en memoria y una marca de tiempo persistida para decidir si hace falta comprobar tras reiniciar. Programar comprobaciones al arrancar y, cuando venza el intervalo, al abrir la pantalla o mientras la fila esté visible. Una skin cambiada se detecta en la próxima comprobación; volver a abrir la pantalla repetidamente no provoca más descargas.

### 4. Integrar el icono y las altas y bajas

- En `Screen::draw_list` de `title/accounts.rs`, dibujar siempre una de las dos representaciones en el mismo `face_xy`: la cara con su capa exterior, o un icono de `?`. Usar un elemento gráfico propio del HUD, con contraste suficiente sobre filas normales y seleccionadas. Si es un recurso nuevo, incorporarlo al HUD con el mecanismo que ya usa el proyecto; el signo forma parte del icono decorativo.
- Conservar el tamaño de **32 × 32**, el recorte vertical al desplazar, el espacio para el nombre y la posición del foco. El icono no es un control ni añade una parada de navegación: el nombre y el estado de la cuenta siguen en la fila. Probar diferentes escalas de interfaz y la recreación del atlas.
- Al añadir o volver a autenticar una cuenta Ely.by con éxito, actualizar el conjunto de cuentas conocido y encolar su avatar enseguida, sin esperar a que se dibuje su fila. Mantener cualquier cara válida durante la comprobación.
- Al eliminar una cuenta con éxito, retirar su entrada y sus trabajos pendientes; ignorar resultados tardíos de esa instancia de la cuenta, incluso si el mismo UUID se vuelve a añadir. Eliminar su archivo de caché en segundo plano cuando sea posible. Si el gestor detecta cambios externos al releer la lista, reconciliar la cola con la lista válida; un error al leer las cuentas no debe purgar una caché válida.

## Verificación

### Regresiones dirigidas

Usar un proveedor simulado, un reloj controlable y un directorio temporal para comprobar resultados y número de peticiones, sin depender de Ely.by ni de cuentas reales:

- [ ] Sin caché: se encola al arrancar; primero puede verse `?`, luego aparece la cara correcta con ambas capas. La cuenta activa se prioriza y las demás también se completan sin abrir el menú.
- [ ] La cara se reutiliza al reabrir la pantalla y, en otra sesión, se obtiene de disco; con la comprobación vigente no hay peticiones de perfil ni de imagen.
- [ ] Caché vencida con la misma referencia: se consulta el perfil sin volver a descargar la imagen. Con una referencia distinta, se muestra la anterior hasta que la nueva esté lista.
- [ ] Si el perfil confirma que ya no hay skin, se muestra `?` y se conserva ese estado al reiniciar. Si la skin se añade de nuevo, se recupera en la siguiente comprobación.
- [ ] Fallos de red, perfil inválido, descarga o imagen inválida: conservar la cara previa y respetar la espera. Si una skin cambió y su primera descarga falló, reintentar ese cambio más adelante.
- [ ] Caché corrupta, fecha futura, directorio sin permiso de escritura y reemplazo interrumpido: arranque y navegación siguen funcionando; una escritura fallida no trunca un registro válido.
- [ ] Varias aperturas, suficientes cuentas para llenar la cola y una eliminación durante una descarga: se respeta el límite de concurrencia, no se duplican peticiones por UUID ni se publican resultados obsoletos.

### Comprobación visual y de integración

- [ ] Abrir **Manage Accounts** inmediatamente tras iniciar con caché vacía y red lenta: el icono ocupa el rectángulo completo reservado a la cara y nunca se ve un hueco negro antes de que llegue el avatar.
- [ ] Abrir con caché disponible, también sin conexión: está la cara desde el primer fotograma, sin destello del `?`. Confirmarlo tras cerrar y reabrir el menú y tras reiniciar el cliente.
- [ ] Probar **Switch Account** desde el menú de pausa, una lista mixta de cuentas locales y Ely.by, filas seleccionadas, desplazamiento y distintas escalas. Verificar que las caras corresponden a sus cuentas, que la superposición se ve correctamente y que nombre, selección y controles no se desplazan.
- [ ] Confirmar que las peticiones lentas no retrasan el menú principal y que el avatar se actualiza sin interacción del usuario.
- [ ] Usar carpetas temporales aisladas para cualquier ejecución del juego, incluidas las variables y `--game-dir` indicados en [`AGENTS.md`](AGENTS.md). Ejecutar las comprobaciones ligeras del repositorio; correr pruebas unitarias y compilaciones pesadas únicamente con autorización explícita.
