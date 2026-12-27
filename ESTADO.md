# Estado de funcionalidades

Actualizado: 2026-12-27.

Estados: **Pendiente** · **En desarrollo** · **Implementada** (con pruebas automáticas) ·
**Verificada** (probada en equipos reales, con fecha y evidencia).

## Resumen

| Fase | Estado |
|---|---|
| 1. Diseño y arquitectura | Aprobada el 2026-12-27 |
| 2. Windows en LAN | Implementada; el usuario confirmó la conexión entre dos equipos el 2026-12-27. Falta la sesión de 2 horas |
| 3. Funciones avanzadas | En desarrollo. El usuario informó el 2026-12-27 de una prueba correcta con otro equipo, sin detallar qué funciones |
| 4. Infraestructura | En desarrollo: servidor mínimo; faltan cuentas y consola |
| 5. Móvil | Pendiente |
| 6. Instalación y pruebas | En desarrollo: instalador sin firmar; instalado en un equipo |

## Detalle

| Funcionalidad | Fase | Estado |
|---|---|---|
| Pruebas técnicas S1, S2 y S3 | 2 | Superadas en un solo equipo el 2026-12-27 ([detalle](docs/07-pruebas-tecnicas.md)) |
| Identidad e ID del dispositivo | 2 | Implementada |
| Contraseña temporal y protección contra fuerza bruta | 2 | Implementada |
| Cifrado de extremo a extremo | 2 | Implementada en LAN |
| Descubrimiento y conexión LAN | 2 | Verificada entre dos equipos por el usuario el 2026-12-27, con la versión anterior |
| Consentimiento y finalización inmediata | 2 | Implementada, con ventana propia ([detalle](docs/10-aplicacion.md)) |
| Indicador visible de sesión | 2 | Implementada; si se bloquea, la sesión se cierra y se abre otro |
| Caducidad de sesiones | 2 | Implementada y configurable |
| Reconexión tras perder la red | 2 | Un corte de menos de 30 s no cierra la sesión; la reconexión posterior está pendiente |
| Visualización de pantalla | 2 | Implementada; imagen comprobada en 12 tamaños con cada GPU y codificador de un equipo, y también sin tarjeta gráfica ([detalle](docs/09-pantalla-y-control.md)) |
| Mouse, teclado y combinaciones | 2 | Implementada: con el visor delante, todo el teclado va al otro equipo (corregido el 2026-12-27; antes Alt+Tab y la tecla Windows no llegaban) |
| Bloqueo local de la entrada remota | 2 | Implementada, con botón en el indicador; falta el atajo global |
| Pantalla completa | 2 | Implementada |
| Pantalla principal, historial y configuración | 2 | Implementada |
| Registro de conexiones | 2 | Implementada, solo local |
| Inicio con Windows e icono junto al reloj | 6 | Implementada; el arranque real no se ha comprobado |
| Estado y calidad de la conexión | 2 | En desarrollo: el visor muestra ruta y tiempo de respuesta |
| Latencia medida | 2 | p50 8,5–9,5 ms y p99 10,0–17,1 ms de captura a confirmación, en un solo equipo; falta entre dos |
| Transferencia de archivos, carpetas y reanudación | 3 | Implementada; falta la prueba con 5 GB |
| Registro de transferencias | 3 | Implementada: nombre, tamaño y resultado, en el historial |
| Portapapeles | 3 | Implementada, solo texto; falta probarla entre dos equipos |
| Múltiples monitores | 3 | Implementada, de uno en uno; sin pantallas giradas |
| Calidad adaptativa | 3 | Pendiente |
| Servicio de Windows y cambio de usuario | 3 | Implementada; instalada y en marcha en un equipo el 2026-12-27. **Sin probar el cambio de usuario** ([detalle](docs/11-servicio-e-instalador.md)) |
| Avisos de administrador (UAC) | 3 | Implementada con el servicio y permiso aparte; **sin probar** |
| Registro administrativo | 3 | Pendiente |
| Ctrl+Alt+Supr | 3 | Pendiente |
| Reinicio, apagado e información del equipo | 3 | Pendiente |
| Servidor propio, relay y conexión por Internet | 3 | Implementada; probada en un equipo. **Sin probar en Internet real** ([detalle](docs/12-servidor.md)) |
| Cuentas, roles y TOTP | 4 | Pendiente |
| Dispositivos de confianza y revocación | 4 | Pendiente |
| Invitaciones | 4 | Pendiente |
| Acceso desatendido | 4 | Pendiente |
| Consola administrativa | 4 | Pendiente |
| Despliegue con Docker | 4 | En desarrollo: imagen construida y probada en un equipo; falta una VPS con dominio |
| Licencia AGPL-3.0, avisos de terceros y compilación automática | 6 | GitHub genera el instalador; todas las pruebas pasan allí, incluida la sesión completa por el servicio |
| Firma del instalador (SignPath Foundation) | 6 | Pendiente: proyecto publicado; SignPath exige además reputación pública |
| Acceso por Internet sin costo (VPS gratuita de Oracle) | 4 | En desarrollo: instalador en `deploy/oracle`; cuenta creada, a la espera de capacidad gratuita en Bogotá |
| Varias conexiones salientes a la vez | 2 | Implementada; probada con dos equipos simultáneos |
| Aplicación Android | 5 | Pendiente |
| Aplicación iOS | 5 | Pendiente |
| Instalador | 6 | Implementada; descarga WebView2 si falta. La 0.1.0 se instaló en un equipo el 2026-12-27; faltan la actualización y la desinstalación ([detalle](docs/11-servicio-e-instalador.md)) |
| Actualizaciones firmadas | 6 | Pendiente |
| Firma digital de Windows | 6 | Pendiente; requiere certificado |

## Fuera de la primera versión

Audio remoto, chat, grabación de sesiones, impresión remota, control de celulares, y macOS o Linux como
equipos asistidos.
