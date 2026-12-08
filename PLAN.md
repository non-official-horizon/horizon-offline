# X-Ray: Height limit

## Comportamiento

- En el menú de hacks, al hacer clic derecho sobre **X-Ray**, mostrar **Height limit** justo debajo de **Asignar tecla** y encima de **Listo**. El valor es una coordenada Y entera y admite alturas negativas.
- El límite es inclusivo y usa la coordenada del bloque en el mundo. Con `11`, X-Ray puede resaltar minerales en `Y=11` o menos; nunca en `Y=12` o más, aunque el jugador esté por encima del límite.
- El valor predeterminado será **Sin límite**, para conservar el comportamiento de las configuraciones existentes. Cambiarlo surtirá efecto sin reiniciar el juego ni volver a activar X-Ray.
- El ajuste será global para X-Ray dentro de la carpeta de juego. Se aplicará en la dimensión activa y solo a los minerales de chunks que el cliente ya tiene cargados, dentro del radio actual de 24 bloques.

## Implementación

1. En `crates/horizon-client-render/src/extras.rs`, representar la altura como `Option<i32>` y guardarla en `horizon-extras.txt` junto a `xray`, mediante el mismo recorrido de carga y guardado. Si la clave falta o contiene un valor inválido, cargar **Sin límite**. Al restablecer el ajuste, quitar el valor numérico persistido.
2. En `crates/horizon-client/src/game/hacks.rs`, ampliar `draw_module_keybind` solo para X-Ray. Cargar el valor guardado al abrir el panel, mantener un borrador durante la edición y aplicarlo al pulsar **Listo**. Aceptar enteros con signo; el campo puede estar vacío o contener un `-` mientras se escribe. Si se intenta confirmar un valor inválido (incluidos decimales o desbordamientos), indicar el error junto al campo y conservar el último ajuste válido. Ofrecer una acción explícita **Sin límite**.
3. Separar el foco del campo de la captura de **Asignar tecla**. Al escribir o pegar en el campo, consumir ese texto sin activar atajos ni reasignar la tecla. Permitir editar la altura aunque el atajo esté desactivado. Registrar el campo y sus acciones para la navegación del panel, y añadir las traducciones en `crates/horizon-client/assets/horizon/lang/`.
4. Pasar el ajuste desde `xray_primitives` a `Xray::draw` en `crates/horizon-client/src/game/hacks/xray.rs`. Omitir las secciones cuya Y mínima supere el límite; en la sección que lo contiene, comparar la Y mundial del bloque (`origen de la sección + Y local`). Aplicar el filtro antes de seleccionar los 256 contornos más cercanos. Conservar en caché todos los minerales de cada sección escaneada, de modo que al subir o quitar el límite reaparezcan los minerales elegibles en el siguiente fotograma.

## Verificación

- Abrir el panel con clic derecho sobre X-Ray y comprobar que el control queda debajo de **Asignar tecla** y que escribir en él no reasigna la tecla.
- Con minerales cercanos en `Y=10`, `11` y `12`, comprobar que un límite de `11` resalta únicamente los dos primeros.
- Repetir con un límite negativo y con minerales a ambos lados de un límite de sección (por ejemplo, `Y=-1` y `Y=0`).
- Situar al jugador por encima del límite, con minerales dentro del radio a ambos lados de la altura elegida. En una zona con más de 256 candidatos, comprobar que los minerales descartados por altura no ocupan plazas.
- Probar una configuración antigua, un valor inválido en disco y un entero fuera de rango en el campo. Las dos primeras deben abrir con **Sin límite**; la última debe mostrar un error sin sustituir el valor anterior.
- Bajar y subir el valor con X-Ray activo, confirmar que los contornos se actualizan sin recargar chunks, reiniciar para verificar el guardado y comprobar que **Sin límite** recupera el comportamiento anterior.

# Proxy para multijugador

## Interfaz

- Añadir un botón **Proxy** en la esquina superior derecha de la lista de servidores de **Multijugador**. Abre un panel con el estilo de **Conexión directa** y vuelve a la lista conservando la selección.
- Mostrar un selector de tipo, **Servidor** y **Puerto**. **Sin proxy** será la opción predeterminada y ocultará los demás campos. Mostrar **Usuario** y **Contraseña** solo cuando el tipo los admita; SOCKS4 y SOCKS4a pueden usar un identificador de usuario sin contraseña.
- Usar **Guardar** y **Cancelar**, validar la dirección y el puerto junto al campo correspondiente y registrar los controles para teclado, mando y narración. Enmascarar la contraseña y conservarla solo durante la sesión del juego. Usar las traducciones y los controles existentes de Horizon.
- Al abrir el panel, editar una copia de la configuración activa. **Guardar** valida el host o IP del proxy y un puerto entre `1` y `65535`, aplica el cambio y actualiza los pings. **Cancelar** vuelve a la lista sin aplicar ni guardar el borrador. Si el tipo es **Sin proxy**, permitir guardar aunque los campos ocultos estén vacíos.

## Protocolos y alcance

| Tipo | Transporte y resolución del servidor de Minecraft |
| --- | --- |
| HTTP | Túnel TCP con `CONNECT`; el proxy resuelve el destino si recibe un nombre |
| HTTPS | Túnel TCP con `CONNECT` sobre TLS, validando el nombre y el certificado del proxy; misma resolución del destino que HTTP |
| SOCKS4 | TCP con resolución local a IPv4 |
| SOCKS4a | TCP con resolución del nombre en el proxy |
| SOCKS5 | TCP con resolución local o en el proxy; admitir enlaces `socks5h://` como selección de DNS remoto si se ofrece pegar una URL |

- Cubrir los proxies que pueden transportar la conexión TCP de Minecraft. Una VPN o un túnel SSH puede usarse mediante su proxy SOCKS o HTTP local. Un proxy exclusivamente UDP o un proxy HTTP que no admita `CONNECT` no sirve para esa conexión.
- Usar el mismo proxy para consultar el estado de servidores, entrar desde la lista o por conexión directa, reconectar y seguir transferencias del servidor. Mantener separadas la detección LAN, las partidas integradas, el túnel de Amigos y las solicitudes web de autenticación de Microsoft.
- Si el proxy falla, mostrar el motivo y permitir volver a configurarlo; no abrir una conexión directa automáticamente.

## Implementación

1. En `crates/horizon-client/src/multiplayer.rs`, reutilizar el diseño y el manejo de foco de **Conexión directa**. Guardar el tipo, la dirección, el puerto y el modo DNS de SOCKS5 en las opciones de Horizon, separados de `servers.dat`. Mantener las credenciales en memoria durante la sesión; excluirlas de archivos, mensajes de error y registros. Mostrar que hay que introducirlas de nuevo tras reiniciar si el proxy las requiere.
2. En `crates/horizon-client/src/net.rs`, hacer que `connect_tcp`, `ping` y `ping_legacy` usen la misma selección de ruta. Incluir la consulta `older_server` cuando esté activada. Pasar la configuración a los flujos de conexión y transferencia de `crates/horizon-client/src/game/remote.rs`, conservando las cookies y la intención del handshake de transferencia. Las rutas LAN, integrada y de Amigos mantienen sus conectores actuales.
3. En `crates/horizon-protocol/src/connection.rs`, separar el destino Minecraft del endpoint del proxy. Mantener la resolución SRV existente para la conexión directa y la resolución local; con DNS remoto, pasar el nombre Minecraft sin resolverlo localmente y usar el puerto indicado o `25565` cuando no haya consulta SRV. Usar en el handshake el host y el puerto que correspondan al servidor Minecraft.
4. Establecer plazos para abrir el socket y negociar el túnel; distinguir rechazo de credenciales, fallo TLS, rechazo del destino y tiempo de espera. En HTTPS, conservar TLS durante toda la conexión con el proxy. Verificar que el transporte admita el ciclo actual de lectura, escritura, cierre y cancelación de `Connection`; el login, el cifrado y la compresión de Minecraft se aplican sobre el túnel una vez abierto.
5. En `ping_all`, lanzar los nuevos pings con la configuración guardada e ignorar respuestas de lotes anteriores, incluidos sus cambios de icono. Si falla la negociación del proxy, mostrar el motivo disponible en la lista o en la pantalla de conexión. Una consulta de estado antigua, si procede tras un fallo de protocolo Minecraft, debe usar también el proxy.

## Verificación y cierre

- Con proxies locales, comprobar estado y login con HTTP, HTTPS, SOCKS4, SOCKS4a y SOCKS5. Usar un destino que solo pueda resolver el proxy para probar el DNS remoto, y comprobar el manejo de IPv4, IPv6 donde sea compatible y puertos no predeterminados.
- Probar credenciales válidas, incorrectas y ausentes, certificados HTTPS válidos y rechazados, y proxies que no responden o deniegan el túnel. Confirmar que ningún fallo abre una conexión directa y que cancelar devuelve el control al juego.
- Probar la lista, la conexión directa, la reconexión, una transferencia y el ping antiguo. Cambiar de proxy con pings pendientes y verificar que solo los resultados nuevos actualizan la lista. Probar **Cancelar**, el reinicio con credenciales de sesión y **Sin proxy**. Comprobar que LAN, Amigos, partidas integradas y autenticación de Microsoft mantienen sus rutas.
- Al completar la implementación, añadir una entrada **Multiplayer Proxy** en `MILESTONES.md`, en inglés y con el formato existente. Indicar dónde está el botón **Proxy** y qué protocolos admite.

# Module menu arrastrable

## Comportamiento

- Mover el **Module menu** manteniendo pulsado el botón izquierdo sobre su encabezado y arrastrando. Un clic sin arrastrar seguirá expandiendo o plegando la lista.
- Recordar la posición al soltar el encabezado. Al volver a abrir el menú, incluso después de reiniciar Horizon, aparecerá donde se dejó. Si todavía no hay una posición guardada, abrirá arriba a la izquierda como ahora.
- Mantener el encabezado accesible si cambia el tamaño de la ventana o la escala de interfaz, y conservar el desplazamiento de la lista cuando no quepa completa.

## Implementación

1. En `crates/horizon-client/src/game/hacks.rs`, iniciar un posible arrastre solo al pulsar el botón izquierdo sobre el encabezado. Registrar la posición del cursor y su desplazamiento respecto al encabezado en coordenadas de interfaz. Si se suelta antes de superar el umbral de movimiento, ejecutar el clic habitual; si se supera, mover el panel y consumir la liberación aunque el cursor esté sobre una fila o fuera del menú.
2. Usar el mismo origen para el dibujo, los objetivos de interacción, el foco y el recorte de las filas. Recalcular la altura disponible bajo el encabezado al mover el panel para que la rueda siga dando acceso a la lista. Limitar la posición según el tamaño visible del encabezado y la escala actual.
3. En `crates/horizon-client-render/src/extras.rs`, persistir las coordenadas relativas al recorrido disponible en `horizon-extras.txt`; si falta un componente o su valor es inválido, usar la posición inicial. Guardar una vez al soltar tras un arrastre. Si se cierra el menú o se pierde el foco antes de soltar, limpiar el estado de pulsación y volver a la última posición confirmada. Un cambio temporal de resolución ajusta el dibujo sin reescribir la preferencia.

## Verificación

- Hacer clic con y sin pequeñas variaciones de posición; en ambos casos debe plegarse o expandirse la lista. Arrastrar y soltar sobre una fila o fuera del menú no debe plegarlo, activar módulos ni abrir editores.
- Arrastrar el panel abierto y plegado. Confirmar que filas, rueda y editor de atajos reaccionan en su posición nueva, y que al moverlo hacia abajo se puede desplazar la lista hasta su última fila.
- Cerrar o quitar el foco a mitad del arrastre y comprobar que no queda enganchado. Completar otro arrastre y verificar que su posición se conserva al cerrar, reabrir y reiniciar. Reducir la ventana, cambiar la escala y restaurar el tamaño para comprobar que el encabezado sigue accesible.

# Eliminar el hueco en Horizon Settings

## Problema y comportamiento esperado

- En la captura, **Commands by Server** ocupa una fila por sí solo y deja un hueco a la derecha, aunque hay botones en las filas siguientes. En `crates/horizon-client-render/src/options_ui.rs`, `Page::Horizon` fija esa fila con una segunda columna vacía.
- Agrupar los botones visibles de dos en dos, de izquierda a derecha y en el orden actual. **Splitscreen…** quedará al lado de **Commands by Server**. Si queda un botón sin pareja, centrarlo en la última fila con el mismo ancho que los demás.

## Implementación

1. En `Page::Horizon`, construir primero la lista de botones en el orden actual. Elegir `Page::SplitProfiles` para el invitado de pantalla dividida y `Page::SplitSetup` en el flujo normal. Incluir **AI Agent** solo si **No AI** está desactivado y conservar siempre el interruptor **No AI**.
2. Transformar la lista en filas de dos con `Row::Buttons`. Reutilizar el ancho de 150 unidades, la separación, el posicionamiento y el registro de controles del diseño existente. Usar el diseño de un solo botón centrado únicamente para una última fila impar y conservar **Done** en el pie.

## Verificación

- Con **No AI** activado, comprobar que hay tres filas completas: **Extras… / PvP & HUD…**, **Commands by Server / Splitscreen…**, **Replay Studio… / Discord Rich Presence**, seguidas de **No AI** centrado. Al desactivarlo, verificar que **AI Agent… / No AI** ocupa la última fila completa.
- Abrir **Splitscreen…** como jugador principal e invitado, comprobar que **Done** vuelve a la pantalla anterior y recorrer los botones con teclado y mando. Repetir con una ventana pequeña, varias escalas y una traducción de etiquetas largas.

# Capturas de pantalla en pantalla completa

## Comportamiento esperado

- La tecla de captura de Horizon (**F2** por defecto) debe guardar el fotograma correcto en `screenshots/` tanto en modo ventana como en pantalla completa, sin tener que salir de ese modo. Mostrar la confirmación solo cuando se haya escrito la imagen.

## Diagnóstico

1. Reproducir el fallo en Windows con una carpeta de juego temporal y una escena reconocible. Comparar ventana, pantalla completa sin bordes y exclusiva donde esté disponible. Anotar el modo, el backend gráfico, el tamaño de la superficie, la configuración HDR, la calidad de captura, el mensaje en chat y si el PNG falta, está negro o tiene dimensiones incorrectas.
2. Seguir la solicitud desde el evento de teclado en `crates/horizon-client/src/game.rs` y `screenshot_shortcut` / `take_screenshot` en `crates/horizon-client/src/game/chat.rs`. Comprobar si el atajo configurable llega al juego y si `ScreenshotRequest` sigue pendiente cuando **F11** provoca un cambio de tamaño o una reconfiguración de la superficie. Revisar `apply_fullscreen` y `toggle_fullscreen` en `crates/horizon-client/src/game/options.rs` si el fallo coincide con la transición.
3. En `crates/horizon-client-render/src/gfx.rs`, identificar la textura que se copia, su formato y su tamaño, y comprobar si falla la adquisición de superficie, la lectura GPU o la escritura del PNG. Verificar cómo `game.rs` entrega `screenshot_result` a `finish_screenshot` y distinguir un fallo de guardado de uno de renderizado.

## Corrección y verificación

- Corregir la etapa que falle según la reproducción. Si la transición interrumpe un fotograma, conservar la solicitud hasta que haya uno capturable o comunicar el error definitivo. Si la superficie no admite `COPY_SRC`, reutilizar la textura intermedia de `crates/horizon-client-render/src/gfx/readback.rs` con el tamaño y formato actuales. Mantener la ruta existente para capturas escaladas y el archivo adicional HDR cuando corresponda.
- Capturar con **F2** o con el atajo reasignado en cada modo disponible, tras iniciar ya en pantalla completa y justo después de entrar y salir con **F11**. Abrir el PNG y comprobar que muestra la escena esperada, con el HUD según su estado y las dimensiones correspondientes a la resolución y calidad elegidas. Si HDR está disponible, comprobar el PNG y el archivo HDR adicional.
- Confirmar que el mensaje de éxito aparece cuando el archivo existe y se puede abrir, y que una ruta de escritura inaccesible muestra un error en vez de éxito. Usar modo ventana como control de regresión.
- Una vez verificada la corrección, añadir una entrada **Fullscreen Screenshots** en `MILESTONES.md`, en inglés y con el formato existente, indicando que las capturas con **F2** se guardan correctamente en pantalla completa.
