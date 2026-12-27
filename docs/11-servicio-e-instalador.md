# 11. Servicio de Windows e instalador

Fecha: 2026-12-27. Con el instalador, el equipo recibe ayuda mediante un servicio: arranca con Windows y la
conexión continúa al cambiar de usuario. El programa portátil sigue funcionando sin él.

## Qué cambia respecto al portátil

| | Portátil | Instalado |
|---|---|---|
| Permiso de administrador | No | Solo al instalar |
| La sesión sigue al cambiar de usuario o bloquear | No | Sí, con el permiso de administrador concedido |
| Ver y usar avisos de administrador | No | Sí, con ese permiso |
| Arranque con Windows | Opcional, en Ajustes | Siempre; cada usuario tiene el icono junto al reloj |
| ID y contraseña | De cada usuario | Uno por equipo |

## Procesos

| Proceso | Cuenta | Hace | Red |
|---|---|---|---|
| `dch-service servicio` | SYSTEM | Arranca los otros dos y cambia de usuario | No |
| `dch-service red` | LocalService sin privilegios | Identidad, contraseñas, sesión, historial | Sí |
| `dch-service pantalla` | El usuario; SYSTEM solo con permiso de administrador | Imagen, mouse, teclado y barra roja | No |
| `dch-app` | Cada usuario | Pregunta, ventanas, portapapeles y archivos | Solo para ayudar a otros |

Hablan entre sí con mensajes de una lista cerrada; no existe «ejecutar comando». La aplicación usa la tubería
local `dch-remote`, que rechaza conexiones de red.

## Reglas

- **Aceptar sigue siendo obligatorio.** Pregunta la aplicación del usuario que está usando el equipo. Si nadie
  ha iniciado sesión, o cerró la aplicación del todo, la solicitud se rechaza. No hay acceso desatendido.
- **El permiso de administrador nunca viene marcado.** Incluye avisos de administrador, bloqueo y las sesiones
  de otros usuarios. Vale solo para esa sesión.
- **Sin ese permiso, otro usuario queda fuera.** Si cambia quien usa el equipo, su pantalla, su portapapeles y
  sus archivos no entran en la sesión.
- **Con ese permiso, sí entran**, aunque ese otro usuario no haya sido preguntado: es lo que se acepta. La barra
  roja se ve también en su escritorio.
- **La barra roja la dibuja el proceso que captura.** Sin barra visible no envía imagen ni aplica entrada.
- **«Cambiar de usuario»** muestra la pantalla de inicio de sesión sin cerrar los programas abiertos. La
  contraseña de Windows se escribe allí como pulsaciones cifradas; DCH Remote no la guarda ni la registra.
- **Los ajustes de recepción son del equipo**: cualquier usuario que lo esté usando puede cambiarlos.

Si alguien lograra controlar el proceso de red, podría pedir al supervisor una pantalla con permisos de SYSTEM.
La barra roja seguiría apareciendo, pero es la frontera más delicada y conviene revisarla antes de distribuir.

## Instalar

El archivo es `target\release\bundle\nsis\DCH Remote_0.1.1_x64-setup.exe`. Sirve para Windows 10 y 11 de 64 bits,
pide permiso de administrador e instala WebView2 si falta, para lo que necesita Internet. Además:

- registra el servicio **DCH Remote** (`DCHRemote`);
- permite la entrada UDP a los dos programas en redes privadas y de dominio. En las públicas, solo desde equipos de la
  misma red: Windows marca así muchas Wi-Fi domésticas;
- abre la aplicación al iniciar sesión, junto al reloj. Cada usuario puede desactivarlo en *Configuración →
  Aplicaciones → Inicio*, pero entonces nadie podrá aceptar conexiones en su sesión hasta que la abra.

No está firmado: SmartScreen avisará y **Smart App Control lo bloqueará** donde esté activo. La solución es firmarlo.

Al desinstalar se quitan el servicio, las reglas y los accesos. La identidad y el historial se conservan salvo que
marques la casilla de borrar datos; los de otros usuarios de Windows quedan en sus perfiles.

## Datos y registro

- Equipo: `C:\Windows\ServiceProfiles\LocalService\AppData\Local\DCH Remote`.
- Usuario (ayuda dada a otros): `%LOCALAPPDATA%\DCH Remote`.
- Errores del servicio: `dch-service.log`, en la carpeta del programa.

## Compilar

```powershell
npm --prefix apps/desktop run instalador
```

La primera vez descarga NSIS y el instalador de WebView2.

## Probar

```powershell
cargo test -p dch-service
```

```powershell
node tests/servicio.mjs
```

Usan los procesos reales con la cuenta actual, sin instalar nada. Cubren imagen, teclado, portapapeles, archivos,
barra, historial, rechazo sin aplicación y reinicio del servicio.

La 0.1.0 se instaló en un equipo el 2026-12-27: el servicio quedó en marcha y la aplicación abre.

**Sigue sin comprobarse:** cambio de usuario, bloqueo, avisos de administrador, cortafuegos, WebView2 en un equipo sin
él, actualización y desinstalación.
