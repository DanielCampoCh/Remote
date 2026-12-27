# 02. Conexión y protocolo

## 1. Identidad

- Al primer arranque cada equipo genera un par de claves Ed25519. La clave pública es su identidad real.
- El **ID de 9 dígitos** es un alias legible, derivado de la clave pública. El servidor lo reserva al
  registrarse; si ya está ocupado, el equipo deriva el siguiente candidato.
- El ID **no es un secreto ni una prueba de identidad**. Solo sirve para encontrar el equipo. Lo que
  autentica es la contraseña (OPAQUE) o una clave ya autorizada.

## 2. Conexión LAN, sin servidores

```mermaid
sequenceDiagram
  participant C as Controlador
  participant H as Equipo asistido
  H-->>C: mDNS: ID, clave pública, direcciones
  C->>H: QUIC directo (TLS 1.3, claves de dispositivo)
  C->>H: OPAQUE con contraseña temporal
  H->>H: Ventana "¿Permitir a X controlar este equipo?"
  H-->>C: Aceptada, con lista de permisos
  H-->>C: Vídeo
  C->>H: Entrada
```

- Funciona sin Internet y sin servidor propio.
- El anuncio en la red se puede desactivar. No incluye el nombre del equipo salvo que se active.
- La búsqueda usa todas las interfaces IPv4 activas. Windows elige una sola por defecto, y un adaptador
  virtual como el de VirtualBox puede ganarle al Wi-Fi.
- Si la red bloquea mDNS (frecuente en Wi-Fi de invitados o entre VLAN), se puede escribir la IP. Un
  localizador (UDP 47110) responde con la clave pública y el puerto. Esa respuesta podría falsificarse, pero
  entonces OPAQUE falla: es quien confirma que se llegó al equipo correcto.
- Si dos equipos anuncian el mismo ID, no se elige ninguno y se pide conectar por IP.

## 3. Conexión por Internet

> Implementado con diferencias: el equipo se registra por QUIC (`dch-directorio/1`), no por WSS. Ver [servidor](12-servidor.md).

1. Ambos equipos mantienen una conexión WSS con `dch-server`, autenticada firmando un reto con su clave.
2. El controlador pide el ID. El servidor aplica límites de uso y devuelve clave pública, relay y
   direcciones candidatas.
3. La conexión empieza por el relay si hace falta e intenta pasar a P2P. El cambio no corta la sesión.
4. Se autentica y se pide consentimiento igual que en LAN.
5. La interfaz muestra la ruta real: LAN, P2P o relay, junto con RTT, pérdida y bitrate.

El relay reenvía paquetes ya cifrados y no tiene claves. Sí puede ver direcciones IP, claves públicas,
horarios y volumen. Si el servidor central cae, LAN sigue funcionando y las sesiones P2P activas no
dependen de él.

Los clientes no necesitan abrir puertos de entrada en Internet. Sí necesitan salida HTTPS (443/TCP), y
el P2P requiere que la red permita UDP. Un cortafuegos con inspección TLS puede impedir incluso el relay.

## 4. Canales

Todo viaja en una conexión QUIC, con ALPN `dch-remote/1`. Los mensajes usan Protocol Buffers para que
versiones distintas puedan entenderse; tienen tamaño máximo y se validan al llegar.

| Canal | Tipo | Prioridad | Uso |
|---|---|---|---|
| Control | Flujo bidireccional | Alta | Autenticación, permisos, monitores, calidad, cierre |
| Entrada | Flujo ordenado | Máxima | Teclas, botones, rueda. Nunca se pierden ni se reordenan |
| Puntero | Datagramas | — | Posición del mouse, con número de secuencia; se ignoran los atrasados |
| Vídeo | Un flujo por fotograma | Media | Cabecera con monitor, secuencia, tiempo, tamaño y si es clave |
| Archivos | Un flujo por archivo | Baja | No debe degradar el control |
| Portapapeles | Flujo | Media | Solo con permiso; límite de tamaño |

**La posición de cada clic viaja dentro del propio evento de clic**, para que un datagrama perdido no
haga pulsar en el lugar equivocado. Al cortar la conexión, el equipo asistido suelta todas las teclas
y botones que quedaran pulsados.

Hasta que el usuario acepta, el controlador no admite flujos de vídeo. El equipo asistido descarta toda entrada
sin permiso, en pausa o sin imagen. Los formatos binarios están en `dch-proto/src/media.rs`.

## 5. Vídeo

> Implementado: captura, codificación, confirmaciones, cursor aparte y petición de imagen completa. Pendiente: el
> control de calidad; hoy el bitrate es fijo y solo se adaptan los FPS.

```text
Desktop Duplication → textura GPU → BGRA a NV12 (GPU) → H.264 → QUIC → WebCodecs → pantalla
```

- Solo se envía cuando algo cambia. Una pantalla quieta casi no consume red.
- Sin fotogramas B, con modo de baja latencia y un fotograma clave solo al inicio, al cambiar de
  resolución o a petición del receptor.
- El cursor se envía aparte y lo dibuja el controlador, para que se sienta inmediato.
- **Control de calidad:** el receptor confirma cada fotograma. Si crece el tiempo de entrega o hay más
  de un fotograma pendiente, baja el bitrate, luego los FPS y por último la resolución. La recuperación
  es gradual. Modos: automático, nitidez, fluidez y ahorro de datos.
- Si se pierde la referencia de decodificación, el receptor pide un fotograma clave.
- Al cambiar de escritorio o resolución, la captura devuelve `ACCESS_LOST`: se recrea y se informa a la
  interfaz. No se muestra una imagen congelada como si fuera actual.

Objetivos por comprobar, no resultados: menos de 80 ms de captura a pantalla en LAN a 1080p y 30 FPS;
60 FPS con codificación por GPU.

## 6. Monitores

> Implementado: elegir uno. Pendiente: ver varios a la vez.

Cada monitor es una pista de vídeo independiente con su resolución, escala y posición. El controlador
elige uno, varios o todos; el equipo asistido reparte el bitrate y da prioridad al monitor activo. Las
coordenadas se envían relativas al monitor (0–65535) y se convierten en destino, lo que evita errores
con escalas distintas. Conectar o desconectar una pantalla actualiza la lista durante la sesión.

## 7. Archivos

> Implementado en `dch-files`. El permiso se da por sesión y un nombre repetido se guarda como «nombre (2)».

1. El emisor propone: nombre, tamaño, fecha y, en carpetas, la lista de contenido.
2. El equipo asistido autoriza por operación o por sesión, según lo que elija su usuario.
3. Se escribe en `nombre.dchpart` junto con un diario de avance.
4. Al terminar se compara el SHA-256 completo y solo entonces se renombra al nombre final. Si no
   coincide, no se entrega el archivo y se informa del error.
5. **Reanudación:** el receptor envía cuántos bytes tiene y el hash de ese tramo. Si el origen cambió, se
   empieza de nuevo.

Protecciones: se rechazan rutas con `..`, absolutas o con nombres reservados de Windows; no se siguen
enlaces ni puntos de reanálisis; se comprueba el espacio libre; nunca se sobrescribe sin preguntar; los
archivos recibidos llevan la marca de origen de Internet. Las operaciones usan los permisos del usuario
de la sesión, no los de SYSTEM.

## 8. Estados de una sesión

```mermaid
stateDiagram-v2
  [*] --> Conectando
  Conectando --> Autenticando
  Autenticando --> EsperandoConsentimiento: credencial válida
  Autenticando --> Cerrada: fallo o bloqueo
  EsperandoConsentimiento --> Activa: aceptada
  EsperandoConsentimiento --> Cerrada: rechazada o 60 s sin respuesta
  Activa --> Pausada: el usuario local bloquea la entrada
  Pausada --> Activa: el usuario local la reanuda
  Activa --> Reconectando: red perdida
  Reconectando --> Activa: token válido, menos de 2 min
  Reconectando --> Cerrada
  Activa --> Cerrada: cualquiera finaliza o caduca
  Cerrada --> [*]
```

"Activa" solo se muestra cuando el controlador ha decodificado un primer fotograma real.
