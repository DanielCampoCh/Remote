# 13. Firma y privacidad

## Code signing policy

**Estado: pendiente.** Los instaladores aún no están firmados. Cuando SignPath Foundation acepte el proyecto se aplicará:

> Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by
> [SignPath Foundation](https://signpath.org)

- Solo se firman instaladores compilados por [la compilación automática](../.github/workflows/compilar.yml) desde el código
  publicado en este repositorio.
- Cada versión se aprueba a mano.
- Autor, revisor y aprobador (*committer, reviewer, approver*): la persona propietaria del repositorio. Las aportaciones
  de otras personas se revisan antes de aceptarlas.
- Las cuentas del repositorio y de SignPath usan verificación en dos pasos.

## Privacy policy

DCH Remote no tiene telemetría, publicidad ni cuentas, y no envía datos a sus autores. Transmite esto:

| Cuándo | Qué y a quién |
|---|---|
| Con la visibilidad en la red activada | Anuncia el ID, la clave pública y la dirección a los equipos de la red local |
| Si alguien pregunta por la IP del equipo | Responde con su ID, su clave pública y su puerto |
| Durante una sesión aceptada | Pantalla, teclado, mouse, portapapeles y archivos permitidos, cifrados de extremo a extremo entre los dos equipos |
| Solo si se configura un servidor | El servidor elegido ve IP, ID, clave pública, horarios y volumen; no el contenido |
| Al instalar, si falta WebView2 | El instalador lo descarga de Microsoft. WebView2 se rige por la política de privacidad de Microsoft |

El historial y los ajustes se guardan solo en el equipo ([detalle](10-aplicacion.md)).

## Cambios en el sistema y desinstalación

El instalador pide permiso de administrador y añade un servicio de Windows, reglas de cortafuegos y accesos directos. Se
quita desde *Configuración → Aplicaciones*; hay una casilla para borrar también los datos
([detalle](11-servicio-e-instalador.md)). No hay acceso oculto: quien recibe la ayuda acepta cada sesión y ve un indicador.

## Pasos pendientes de la persona propietaria

1. Publicar el repositorio y comprobar que *Compilar* termina bien.
2. Publicar una primera versión descargable: SignPath exige que el proyecto ya esté publicado.
3. Activar la verificación en dos pasos y pedir la firma en <https://signpath.org>.
4. Si la aceptan, añadir a la compilación el paso de firma con los datos que asignen. Hasta entonces no existe ese paso.
