# 05. Plan de desarrollo

Una fase termina cuando se cumplen sus criterios en ejecución real, no cuando el código está escrito.

## Ajustes al orden original

1. **Cifrado y autenticación pasan a la Fase 2.** Añadirlos después obligaría a rehacer el protocolo y
   dejaría una versión insegura en circulación.
2. **La señalización y el relay mínimos pasan a la Fase 3**, porque las conexiones por Internet, previstas
   en esa fase, dependen de ellos. La Fase 4 los completa con cuentas, consola y operación.

## Fase 1. Diseño y arquitectura

Entregable: estos documentos. Aprobada el 2026-12-27.

## Fase 2. Primera versión Windows (LAN)

### 2.0 Pruebas técnicas previas

Completadas el 2026-12-27; las tres superadas. Ver [resultados y límites](07-pruebas-tecnicas.md).

| Prueba | Pregunta | Si falla |
|---|---|---|
| S1 | ¿La captura y H.264 por GPU funcionan con baja latencia en este equipo? | Codificación por software o SDK del fabricante |
| S2 | ¿WebCodecs en WebView2 entrega cada fotograma sin retenerlo? | Ventana nativa Direct3D 11 |
| S3 | ¿iroh conecta en LAN sin Internet y sin contactar servidores ajenos? ¿Permite cancelar flujos y distinguir directo de relay? | `quinn` para LAN y revisión del transporte |

### 2.1 Construcción

Hechos los pasos 1 a 8; faltan los criterios de salida que exigen dos equipos. Ver [la base](08-base.md),
[pantalla y control](09-pantalla-y-control.md) y [aplicación](10-aplicacion.md).

1. Espacio de trabajo, pruebas automáticas, `cargo-deny`.
2. Identidad, protocolo y OPAQUE.
3. Descubrimiento LAN y transporte.
4. Consentimiento, permisos e indicador visible.
5. Vídeo de un monitor.
6. Mouse, teclado y bloqueo local.
7. Interfaz principal y ventana de sesión.
8. Registro de conexiones.

**Criterios de salida**

- Dos equipos Windows se conectan en LAN con Internet desconectado.
- Contraseña errónea, rechazo y falta de respuesta impiden la sesión.
- Finalizar corta la sesión en menos de un segundo desde cualquiera de los lados.
- Sesión continua de 2 horas sin aumento sostenido de memoria o retraso.
- Latencia medida y publicada en `ESTADO.md`.

## Fase 3. Funciones avanzadas

Archivos; varios monitores; portapapeles; calidad adaptativa; servicio y elevación; reinicio e información
del equipo; señalización y relay mínimos; P2P.

**Criterios de salida**

- Un archivo de 5 GB se interrumpe, se reanuda y su SHA-256 coincide.
- Un aviso UAC se controla con permiso y permanece inaccesible sin él.
- Pruebas con escalas distintas, monitor conectado en caliente y Administrator Protection.
- Conexión entre dos redes distintas por P2P y, con UDP bloqueado, por relay.

## Fase 4. Infraestructura completa

Cuentas y roles; TOTP; dispositivos y revocación; invitaciones; acceso desatendido; consola; Docker
Compose; copias de seguridad; métricas.

**Criterios de salida**

- Despliegue desde cero en una VPS siguiendo solo la documentación.
- Restauración comprobada de una copia de seguridad.
- El relay rechaza dispositivos no registrados.
- Un servidor malicioso de prueba no logra autenticarse ni leer una sesión.

## Fase 5. Aplicación móvil

Android primero y después iOS, ambos con el mismo núcleo. Vídeo, gestos, teclado, zoom, monitores e
invitaciones por QR.

| Gesto | Acción |
|---|---|
| Toque | Clic izquierdo |
| Toque con dos dedos o pulsación larga | Clic derecho |
| Arrastre con un dedo | Mover el puntero |
| Doble toque y arrastre | Arrastrar |
| Dos dedos | Desplazar |
| Pellizco | Zoom local |

**Criterio de salida:** sesión real por Wi-Fi y datos móviles en teléfonos físicos de ambos sistemas.
iOS necesita macOS para compilar y una cuenta de desarrollador de Apple.

## Fase 6. Instalación y pruebas finales

Instalador, portátil, actualizaciones, firma, rendimiento, seguridad, conectividad y manuales.

**Criterios de salida**

- Instalar, actualizar y desinstalar en Windows 10 y 11 limpios, sin restos inesperados.
- El actualizador rechaza un paquete alterado y una versión anterior.
- Sin vulnerabilidades críticas o altas abiertas.

Habrá un instalador interno sin firmar desde la Fase 2 para poder probar.

## Entorno de desarrollo

Revisado el 2026-12-27:

| Herramienta | Estado | Necesaria desde |
|---|---|---|
| Node.js 24.21 | Instalado | Fase 2 |
| Docker Desktop | Instalado | Fase 3 |
| Rust 1.101 | Instalado | Fase 2 |
| Visual Studio Build Tools 2022 (C++ y SDK 26100) | Instalado | Fase 2 |
| Flutter, Android Studio | Falta | Fase 5 |
| Mac o compilación macOS | Por definir | Fase 5 |

GPU disponibles: Radeon RX 9060 XT e integrada AMD. También habrá que probar con Intel y NVIDIA.

Hace falta un **segundo equipo Windows** en la red para validar la Fase 2. Una máquina virtual Hyper-V
sirve para muchas pruebas, pero no para medir captura y codificación por GPU.

La ruta actual contiene espacios y una tilde ("Conexión remota"). Rust compila bien en ella; queda por
comprobar el instalador y Flutter. Si fallan, se moverá a algo como `C:\dev\dch-remote`.
