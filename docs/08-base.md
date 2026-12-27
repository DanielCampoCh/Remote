# 08. Base de la Fase 2

Fecha: 2026-12-27. Identidad, protocolo, contraseña temporal y conexión LAN cifrada.
La imagen y el control están en [pantalla y control](09-pantalla-y-control.md).

## Componentes

| Crate | Qué hace |
|---|---|
| `dch-proto` | Mensajes, versión, límites de tamaño y limpieza de nombres |
| `dch-crypto` | Clave del equipo protegida con DPAPI, ID, contraseña y OPAQUE |
| `dch-session` | Estados, permisos, plazos y límite de intentos |
| `dch-transport` | Conexión, descubrimiento mDNS y localizador por IP |
| `dch-host` | Autenticación, consentimiento y sesión en el equipo asistido |
| `dch-client` | Conexión desde el controlador |
| `dch-lab` | Herramienta para probar entre dos equipos |

## Compilar y probar

Desde la raíz del proyecto, cada comando por separado:

```powershell
cargo test --workspace
```

```powershell
cargo test -p dch-transport --test mdns -- --ignored
```

```powershell
cargo clippy --workspace --all-targets -- -D warnings
```

```powershell
cargo deny check
```

```powershell
cargo build --release -p dch-lab
```

```powershell
node tests/consola.mjs
```

El segundo usa la red real. El último necesita el ejecutable del anterior.

## Diagnosticar la conexión entre dos equipos

Para usar el programa, ver la [aplicación](10-aplicacion.md). Esta consola solo mide la red y no comparte la
pantalla.

Copia `target\release\dch-lab.exe` a ambos; no necesita instalar nada más. En el equipo asistido:

```powershell
.\dch-lab.exe host
```

En el otro, con el ID que muestre el primero (o su IP):

```powershell
.\dch-lab.exe connect "123 456 789"
```

Windows puede preguntar por el cortafuegos: hay que permitirlo en ambos. Si un equipo tiene Smart App
Control activo, puede bloquear el ejecutable porque aún no está firmado; no lo desactives solo para esta
prueba, usa otro equipo. `dch-lab.exe list` muestra los equipos que se anuncian.

## Qué se ha comprobado

Al cerrar esta base había 42 pruebas automáticas, varias sobre conexiones QUIC reales en un solo equipo:

| Ataque o fallo | Resultado |
|---|---|
| Intermediario que reenvía la autenticación | No puede entrar |
| Probar contraseñas | Bloqueo creciente tras 3 intentos, por clave y por IP |
| Pedir la respuesta y marcharse sin confirmar | Cuenta como intento |
| Saltarse pasos o enviar basura | Se cierra; el usuario no ve ninguna ventana |
| Cambiar la contraseña con un intento en curso | El intento se anula |
| Conexiones mudas para agotar el equipo | Caducan; el equipo sigue disponible |
| Rechazo, falta de respuesta, equipo ocupado, inactividad | Cada uno cierra con su motivo |
| Finalizar desde cualquier lado | Menos de 1 segundo |

Para tres de estas defensas (intermediario, conteo e intento en curso) se retiró la protección a propósito
y se confirmó que su prueba falla.

La prueba con datos aleatorios encontró un fallo propio: un mensaje mal formado provocaba un pánico a
distancia antes de autenticarse. Está corregido y tiene su prueba.

## Límites conocidos

- Entre dos computadores por Wi-Fi se han comprobado la búsqueda por ID, la conexión por IP y el canal cifrado.
  **Falta completar una sesión** con contraseña y consentimiento.
- Con una VPN como Hamachi, la conexión puede elegir su dirección en vez de la LAN. Se vio al conectar un
  equipo consigo mismo; hay que comprobarlo entre dos.
- Un equipo atacante en la LAN puede bloquear temporalmente nuevos intentos desde su IP y consumir el tope
  global de 20 por minuto. No entra, pero puede estorbar.
- Sin reconexión automática: si se pierde la red, hay que conectar de nuevo.
- Los sucesos se emiten, pero todavía no se guardan en un registro.

## Dependencias con avisos de seguridad

`cargo deny` pasa con dos excepciones razonadas en [deny.toml](../deny.toml). Ambas vienen de `opaque-ke`:

- `RUSTSEC-2026-0620`: afecta a código que solo se compila con Rust *nightly*. **No compilar el producto con
  nightly.**
- `RUSTSEC-2026-0387`: afecta a aritmética que esta configuración no utiliza.

Hay que retirarlas cuando `opaque-ke` actualice sus dependencias.
