# DCH Remote (nombre provisional)

Plataforma propia de asistencia y control remoto para Windows, con aplicación móvil e infraestructura
autoalojada.

> **Estado: Fase 3, en desarrollo.** Permite ver y controlar otro equipo, elegir monitor, compartir el portapapeles y
> pasar archivos en la red local. La conexión por Internet necesita un servidor propio y aún no se ha probado entre dos
> redes. Consulta [ESTADO.md](ESTADO.md).

## Descargar e instalar

**[Instalador para Windows (64 bits)](descargas/DCH-Remote-0.1.1-x64-setup.exe)** · [SHA-256](descargas/SHA256.txt) ·
[todas las versiones](https://github.com/DanielCampoCh/Remote/releases)

1. Instálalo en los dos equipos, con la misma versión. Pide permiso de administrador.
2. En el equipo que recibe la ayuda, abre DCH Remote y comparte el ID y la contraseña.
3. En el otro, escríbelos y pulsa Conectar. Quien recibe la ayuda debe aceptar.

Los dos deben estar en la **misma red**. El instalador no está firmado: Windows puede mostrar un aviso o, con Control
inteligente de aplicaciones activo, bloquearlo.

## Documentación

| Documento | Contenido |
|---|---|
| [Arquitectura](docs/01-arquitectura.md) | Tecnologías, componentes, repositorio y riesgos |
| [Conexión y protocolo](docs/02-protocolo.md) | LAN, Internet, vídeo, monitores y archivos |
| [Seguridad](docs/03-seguridad.md) | Amenazas, autenticación, permisos y registros |
| [Windows](docs/04-windows.md) | Entrada, UAC, servicio e instalador |
| [Plan](docs/05-plan.md) | Fases, criterios de salida y herramientas |
| [Costos](docs/06-costos.md) | Relay, VPS y distribución |
| [Pruebas técnicas](docs/07-pruebas-tecnicas.md) | Mediciones, límites y cómo repetirlas |
| [Base de la Fase 2](docs/08-base.md) | Identidad, contraseña y conexión cifrada |
| [Pantalla y control](docs/09-pantalla-y-control.md) | Vídeo, entrada, visor y límites actuales |
| [Aplicación de escritorio](docs/10-aplicacion.md) | Ventanas, datos guardados, compilación y pruebas |
| [Servicio e instalador](docs/11-servicio-e-instalador.md) | Segundo plano, cambio de usuario e instalación |
| [Servidor](docs/12-servidor.md) | Conectar por Internet con infraestructura propia |
| [Firma y privacidad](docs/13-firma-y-privacidad.md) | Política de firma, datos que se transmiten y compilación automática |

## Compilar y ejecutar

Requiere Rust estable, Visual Studio Build Tools (C++) y Node 24. La interfaz va primero porque se incluye en el
ejecutable.

```powershell
npm --prefix apps/desktop ci
```

```powershell
npm --prefix apps/desktop run build
```

```powershell
cargo build --release -p dch-app
```

```powershell
cargo test --workspace
```

El programa portátil queda en `target\release\dch-app.exe`. Para crear el instalador:

```powershell
npm --prefix apps/desktop run instalador
```

Queda en `target\release\bundle\nsis`. El que se descarga está en `descargas`: al publicar otra versión hay que
sustituirlo y actualizar su SHA-256. Los dos equipos deben tener la misma versión. Más detalles en
[aplicación](docs/10-aplicacion.md) e [instalador](docs/11-servicio-e-instalador.md).

## Licencia

Copyright (C) 2026 DCH. Software libre con licencia [AGPL-3.0](LICENSE) (`AGPL-3.0-only`), sin garantía. Puedes usarlo,
modificarlo y cobrar por servicios; si lo distribuyes o lo ofreces por red con cambios, debes publicar su código. El
instalador incluye las licencias de los componentes de terceros.

## Code signing policy

Los instaladores **todavía no están firmados**; la solicitud a SignPath Foundation está pendiente. Condiciones, funciones
del equipo y privacidad: [política de firma y privacidad](docs/13-firma-y-privacidad.md).

## Principios

- LAN funciona sin servidores.
- Sin límites comerciales de tiempo o sesiones.
- Cifrado de extremo a extremo, también por relay.
- Consentimiento e indicador visible; sin acceso oculto.
- Una función no se marca como terminada hasta probarla en ejecución real.
