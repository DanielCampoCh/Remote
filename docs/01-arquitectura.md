# 01. Arquitectura

Estado: aprobada el 2026-12-27 y respaldada por las [pruebas técnicas](07-pruebas-tecnicas.md).
"DCH Remote" y el prefijo `dch-` son nombres provisionales.

## 1. Decisiones principales

| Área | Decisión | Por qué | Alternativa descartada |
|---|---|---|---|
| Núcleo | Rust | Acceso directo a las API de Windows, seguridad de memoria en código que procesa datos de red, y el mismo núcleo sirve en Android e iOS | C++: mismo rendimiento, más riesgo de fallos de memoria |
| Transporte | iroh 1.x (QUIC) | Conexión directa, perforación de NAT, relay propio y cifrado extremo a extremo en una sola biblioteca MIT/Apache-2.0 | WebRTC, ver §2 |
| Autenticación por contraseña | OPAQUE (`opaque-ke`, RFC 9807) | Ni el servidor ni un intermediario pueden probar contraseñas sin conexión | Enviar un hash: permite ataques de diccionario sobre contraseñas cortas |
| Captura | DXGI Desktop Duplication | Entrega texturas en GPU y puede capturar el escritorio seguro si el proceso es SYSTEM | Windows.Graphics.Capture: no cubre el escritorio seguro |
| Códec | H.264 mediante Media Foundation | Usa el codificador de la GPU, con respaldo por software de Windows. Se decodifica por hardware en PC, Android e iPhone | AV1: hardware aún desigual; se podrá añadir por negociación |
| Interfaz Windows | Tauri 2 + React + TypeScript | Interfaz de calidad comercial, instalador pequeño, varias ventanas | Flutter en escritorio, ver §2 |
| App móvil | Flutter + núcleo Rust | Gestos y vídeo nativo en ambos sistemas con un solo código | Tauri móvil: menos adecuado para vídeo y gestos |
| Servidor | Un binario Rust modular (`dch-server`) + relay aparte | Fácil de operar en una VPS; el relay se replica por separado | Microservicios: más operación sin beneficio a esta escala |
| Base de datos | PostgreSQL en el servidor, SQLite en cada equipo | El equipo debe funcionar en LAN sin servidor | |
| Despliegue | Docker Compose + Caddy (TLS automático) | Una VPS basta para empezar | Kubernetes |

## 2. Las dos decisiones discutibles

**iroh en lugar de WebRTC.** WebRTC tiene mejor control de congestión para vídeo, y esa es su
ventaja real. A cambio exige STUN, TURN y señalización separados, y `libwebrtc` es una dependencia
C++ muy grande. Con iroh, la identidad del equipo *es* su clave pública y archivos, entrada y vídeo
comparten conexión. Lo que perdemos lo debemos escribir nosotros: el control adaptativo de bitrate
([protocolo §5](02-protocolo.md)).

Riesgo: iroh evoluciona rápido (1.0 en junio de 2026, 1.7.0 en diciembre; requiere Rust 1.91).
Mitigación: versión fijada y todo su uso encerrado en el crate `dch-transport`.

> Por defecto, el perfil habitual de iroh (`N0`) usa servidores públicos de su fabricante. Este
> proyecto debe partir de un constructor vacío y añadir solo relays propios. Una prueba automática
> comprobará que no se contacta ningún host ajeno.

**Tauri en lugar de Flutter en escritorio.** Flutter en ambos lados evitaría dos interfaces, pero la
de escritorio (barra de herramientas, gestor de archivos en dos paneles, ventanas múltiples) y la
táctil comparten poco. La lógica sí se comparte: vive en `dch-client`, en Rust.

Riesgo: el vídeo se decodifica con WebCodecs dentro de WebView2, y no encontramos mediciones
publicadas de su latencia en este uso. La prueba S2 midió unos 2 ms
([resultados](07-pruebas-tecnicas.md)). Si en otros equipos no cumpliera, el vídeo se dibuja con Direct3D 11 en una ventana nativa y el
resto no cambia.

## 3. Componentes

```mermaid
flowchart LR
  subgraph PC_A["Técnico: Windows o móvil"]
    UIA["Interfaz"] --- CL["dch-client"]
  end
  subgraph PC_B["Equipo asistido: Windows"]
    HOST["dch-host: red, autenticación y permisos"] --- AG["dch-agent: captura, entrada, archivos"]
    HOST --- SVC["dch-service: SYSTEM, sin red"]
    UIB["Interfaz e indicador de sesión"] --- HOST
  end
  subgraph VPS["Infraestructura propia"]
    SRV["dch-server: señalización, autenticación, API, consola"] --- DB[(PostgreSQL)]
    REL["iroh-relay"]
  end
  CL <-->|"1. LAN o P2P directo, cifrado E2E"| HOST
  CL <-.->|"2. Respaldo: paquetes cifrados"| REL
  REL <-.-> HOST
  CL -->|"HTTPS / WSS"| SRV
  HOST -->|"HTTPS / WSS"| SRV
  REL -->|"¿dispositivo autorizado?"| SRV
```

Una sola aplicación de Windows cumple los dos papeles: recibir y realizar conexiones. El rol se
elige por sesión.

### Procesos en el equipo asistido

El código que lee datos de Internet nunca corre como SYSTEM.

| Proceso | Cuenta | Responsabilidad | Red |
|---|---|---|---|
| `dch-app` | Usuario | Interfaz, consentimiento, indicador visible | No, salvo en modo portátil |
| `dch-host` | Cuenta de servicio restringida | Conexiones, autenticación, permisos, auditoría | Sí |
| `dch-agent` | Usuario de la sesión | Captura, entrada, portapapeles y archivos con *sus* permisos | No |
| `dch-service` | LocalSystem | Arrancar procesos en la sesión activa; captura y entrada en el escritorio seguro si se autorizó | No |

Se comunican por *named pipes* con ACL y mensajes de tipo cerrado: no existe un mensaje "ejecutar
comando". En la Fase 2 (y en modo portátil) los papeles de app, host y agente corren en un solo
proceso sin privilegios, con las mismas fronteras de código. El servicio llega en la Fase 3.

> Construido: `red` y `pantalla` son modos de `dch-service.exe`, en lugar de `dch-host` y `dch-agent` separados. Ver
> [servicio e instalador](11-servicio-e-instalador.md).

### Servidor

> Construido: un solo proceso con relay, directorio y SQLite. PostgreSQL, cuentas y consola son de la Fase 4. Ver
> [servidor](12-servidor.md).

`dch-server` contiene módulos separados para señalización, autenticación, API y consola. Se pueden
dividir en procesos si algún día hace falta. `iroh-relay` corre aparte y consulta a `dch-server`,
mediante su control de acceso HTTP, si un dispositivo puede usarlo; así no queda abierto a terceros.

Tablas iniciales:

| Tabla | Contenido |
|---|---|
| `devices` | ID numérico, clave pública, nombre, plataforma, versión, última conexión, revocación |
| `users` | Correo, verificador OPAQUE, TOTP cifrado, rol |
| `user_devices` | Relación usuario–dispositivo y permisos |
| `invitations` | Hash del token, equipo destino, caducidad, uso |
| `connection_log` | Origen, destino, inicio, fin, ruta (LAN/P2P/relay), bytes, motivo de cierre |
| `audit_events` | Acciones administrativas en la consola |

El servidor nunca almacena contenido de sesiones, contraseñas de equipos ni nombres de archivos
transferidos. Esos registros quedan en los equipos.

## 4. Estructura del repositorio

```text
/
├─ README.md, ESTADO.md
├─ docs/
├─ crates/
│  ├─ dch-proto/       mensajes y versión del protocolo (sin E/S)
│  ├─ dch-crypto/      identidad, OPAQUE, invitaciones
│  ├─ dch-transport/   único crate que conoce iroh
│  ├─ dch-session/     estados de sesión y permisos (sin E/S, muy probado)
│  ├─ dch-media/       captura, codificación, control de calidad
│  ├─ dch-input/       mouse, teclado, portapapeles
│  ├─ dch-files/       transferencias
│  ├─ dch-client/      lógica del controlador, compartida con móvil
│  ├─ dch-host/        lógica del equipo asistido
│  ├─ dch-store/       historial y ajustes (SQLite)
│  ├─ dch-lab/         consola de diagnóstico de red
│  ├─ dch-ipc/         named pipes entre procesos
│  ├─ dch-service/     servicio de Windows
│  └─ dch-server/      señalización, autenticación, API
├─ apps/
│  ├─ desktop/         Tauri + React
│  ├─ admin/           consola web
│  └─ mobile/          Flutter
├─ deploy/             Docker Compose, Caddy, relay
├─ installer/          NSIS, firma
└─ tests/              pruebas de extremo a extremo
```

Cada carpeta se crea en la fase que la implementa. No habrá módulos vacíos que aparenten existir.

## 5. Compatibilidad

| Plataforma | Soporte |
|---|---|
| Windows 11 x64 | Principal |
| Windows 10 22H2 x64 | Compatible y probado; Microsoft ya terminó su soporte general |
| Windows Server 2019 o posterior | Mejor esfuerzo; sin GPU usa codificación por software |
| Ediciones "N" de Windows | Se detecta la ausencia de Media Foundation y se indica qué instalar |
| Windows ARM64 | Posterior |
| Android 10+, iOS 16.4+ | Fase 5; se confirma el mínimo al empezarla |

## 6. Retos técnicos

| Reto | Consecuencia | Respuesta |
|---|---|---|
| Latencia sobre redes variables | Imagen con retraso acumulado | Nunca encolar fotogramas viejos; descartar *antes* de codificar |
| Texto borroso con H.264 4:2:0 | Mala lectura en soporte técnico | Mejorar la calidad cuando la pantalla está quieta |
| Escritorio seguro de UAC | Un proceso normal ni lo ve ni lo controla | Servicio SYSTEM con permiso explícito ([Windows](04-windows.md)) |
| Administrator Protection en Windows 11 | La elevación usa otra cuenta y otro perfil | Pruebas específicas; no asumir que el proceso elevado comparte perfil |
| NAT simétrico y redes corporativas | No hay P2P | Relay propio sobre HTTPS |
| Teclados de distinto idioma | Caracteres equivocados | Dos modos: tecla física y texto Unicode |
| Antivirus y SmartScreen | Falsos positivos en herramientas de control remoto | Firma, sin ofuscación, reputación gradual |
| Compilar para iPhone | Requiere macOS | Mac propio o servicio de compilación macOS |

## 7. Licencias

Se aceptan MIT, Apache-2.0, BSD, ISC, Zlib y MPL-2.0. `cargo-deny` bloqueará las demás en la
compilación. RustDesk es AGPL-3.0: puede estudiarse como producto, pero **no se copiará su código**,
porque obligaría a publicar este proyecto bajo la misma licencia.

H.264 tiene patentes. Usar el codificador que aporta Windows o la GPU evita distribuir uno propio,
pero si el producto se comercializa conviene una revisión legal.

## Fuentes

- [iroh 1.0](https://iroh.computer/blog/v1), [constructor de iroh](https://docs.rs/iroh/latest/iroh/endpoint/struct.Builder.html), [iroh-relay](https://docs.rs/crate/iroh-relay/latest)
- [Desktop Duplication](https://learn.microsoft.com/en-us/windows/win32/api/dxgi1_2/nf-dxgi1_2-idxgioutput1-duplicateoutput)
- [Codificador H.264 de Media Foundation](https://learn.microsoft.com/en-us/windows/win32/medfound/h-264-video-encoder)
- [WebCodecs, orden y latencia](https://github.com/w3c/webcodecs/issues/698)
- [opaque-ke](https://docs.rs/crate/opaque-ke/latest)
