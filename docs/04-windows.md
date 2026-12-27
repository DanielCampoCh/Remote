# 04. Windows: control y privilegios

> Este documento es el diseño. Lo construido y lo que falta está en [servicio e instalador](11-servicio-e-instalador.md).
> No existen todavía: elevación en modo portátil, `Ctrl+Alt+Supr`, reinicio, acceso desatendido, comprobación de la ruta
> y la firma del proceso conectado, ni la suspensión del portapapeles en el escritorio seguro.

## 1. Entrada remota

- `SendInput` para mouse y teclado, con reconocimiento de escala por monitor.
- **Modo tecla física** (por defecto entre computadores): envía códigos de tecla, adecuado para atajos.
  **Modo texto** (por defecto desde el celular): envía caracteres Unicode, independiente del idioma.
- En pantalla completa, un *hook* de teclado del controlador captura `Alt+Tab` o la tecla Windows, solo
  mientras la ventana de sesión tiene el foco. Se libera al perderlo.
- `Ctrl+Alt+Supr` no puede inyectarse como una tecla normal. Requiere `SendSAS`, desde el servicio, y
  que la directiva de Windows permita a los servicios simularlo. Si no está permitido, el botón aparecerá
  deshabilitado con la explicación. El instalador no cambiará esa directiva sin preguntar.

## 2. Por qué un ejecutable normal no basta

Windows impide que un proceso sin elevar envíe entrada a ventanas elevadas (UIPI). Además, los avisos de
UAC aparecen por defecto en un **escritorio seguro** que solo un proceso LocalSystem puede capturar.

`uiAccess` no es la solución: exige firma y ubicación protegida, y Microsoft lo reserva a herramientas de
accesibilidad.

| Situación | Portátil sin elevar | Portátil con elevación aprobada | Instalada |
|---|---|---|---|
| Ver y controlar ventanas normales | Sí | Sí | Sí |
| Controlar ventanas elevadas | No | Sí, con permiso | Sí, con permiso |
| Ver y controlar el aviso de UAC | No | Sí, con permiso | Sí, con permiso |
| Pantalla de inicio de sesión | No | No | Solo desatendido |
| Reconectar tras reiniciar | No | No | Solo desatendido |

## 3. Flujo de elevación

```mermaid
sequenceDiagram
  participant T as Técnico
  participant H as Host
  participant U as Usuario local
  participant S as Servicio SYSTEM
  T->>H: Solicitar permiso administrativo
  H->>U: "X solicita realizar tareas administrativas"
  U->>H: Permitir durante esta sesión
  alt Modo portátil
    H->>U: UAC oficial de Windows para el asistente temporal
    U->>S: Aprueba en su propio teclado
  end
  H->>S: Habilitar escritorio seguro para la sesión N
  Note over T,S: Los siguientes avisos de UAC son visibles y controlables
  H->>S: Al terminar o revocar: deshabilitar
```

- **Instalada:** instalar el servicio ya requirió un administrador, pero cada sesión necesita igualmente
  el permiso administrativo del usuario local.
- **Portátil:** el usuario aprueba el primer UAC localmente. Se crea un servicio temporal que se elimina
  al terminar; en el siguiente arranque se limpia si hubo un corte.
- Las herramientas las eleva Windows con su propio aviso. Nuestra aplicación no ofrece "ejecutar como
  SYSTEM" ni aprueba avisos sola.
- El permiso se concede por sesión y nunca se conserva.

### Contraseñas administrativas

La opción recomendada es que las escriba el usuario local. Si las escribe el técnico, viajan como
pulsaciones cifradas de extremo a extremo hasta el cuadro oficial de Windows. La aplicación no las
interpreta, almacena ni registra, y no ofrece un campo propio para introducirlas. El portapapeles se
suspende mientras el escritorio seguro está activo.

### Administrator Protection

Windows 11 incorpora un modo, desactivado por defecto, en el que cada elevación se autoriza y se ejecuta
con una cuenta oculta y un perfil distinto. Consecuencias:

- el proceso elevado no comparte archivos de configuración, unidades de red ni credenciales del usuario;
- la comunicación entre procesos no puede suponer que ambos pertenecen a la misma cuenta;
- la documentación consultada no aclara si estos avisos usan el escritorio seguro ni cómo responden a
  herramientas remotas. **Se probará en una máquina virtual antes de anunciar compatibilidad.**

## 4. Qué se puede registrar

Se registran solicitud, concesión y retirada del permiso; aparición y cierre del escritorio seguro;
reinicios y apagados; y operaciones hechas con funciones propias. **No** se conocerá todo lo que el
técnico haga dentro de una consola elevada: eso requiere la auditoría de Windows.

## 5. Protección del servicio

- Sin red. Solo acepta una lista cerrada de operaciones.
- El named pipe comprueba cuenta, sesión y ruta del proceso conectado, y su firma cuando exista.
- Binarios en `Program Files`, no modificables por usuarios normales.
- No carga bibliotecas ni configuración desde carpetas del usuario.

## 6. Reinicio, apagado e información

Reiniciar y apagar usan la API de Windows, tras confirmación local y con cuenta atrás cancelable. En modo
desatendido deben haberse autorizado antes. La información del equipo se limita a nombre, versión de
Windows, procesador, RAM, GPU, discos y monitores; no incluye números de serie ni programas instalados.

## 7. Instalador

| Aspecto | Decisión |
|---|---|
| Formato | NSIS `.exe` generado por Tauri; MSI después para empresas |
| Instalada | `Program Files`, servicio, accesos directos; requiere administrador |
| Portátil | Un `.exe` sin servicio y con las limitaciones de §2 |
| WebView2 | Bootstrapper incluido (~1,8 MB) y edición sin conexión (~127 MB más) |
| Cortafuegos | Regla de entrada UDP solo para este programa. Se pregunta si incluir redes públicas |
| Desinstalación | Quita servicio, regla, accesos y claves; pregunta si se conservan los registros |

En modo portátil, Windows puede preguntar por el acceso a la red; si se rechaza, la conexión LAN entrante
puede fallar.

Windows marca muchas redes Wi-Fi domésticas como públicas (ocurre en el equipo de desarrollo). Una regla solo
para redes privadas impediría allí la conexión LAN sin una causa visible, así que el instalador debe detectarlo
y explicarlo.

### Firma

**Smart App Control** de Windows 11, cuando está activo, no se limita a advertir: bloquea ejecutables sin firma
ni reputación. Se observó en el equipo de desarrollo, donde bloqueó programas auxiliares de compilación. Para
esos usuarios la firma es un requisito, no una mejora.

Sin firma, SmartScreen mostrará advertencias y los antivirus serán más propensos a bloquear el programa.
Artifact Signing de Microsoft admite organizaciones de EE. UU., Canadá, UE, Reino Unido, Australia, Nueva
Zelanda, Japón, Corea del Sur, Singapur, Suiza, Noruega e Israel, y **a particulares solo de EE. UU. y
Canadá**. Fuera de esos lugares se necesita un certificado de una autoridad certificadora. La firma
tampoco elimina las advertencias desde el primer día.

## Fuentes

- [Desktop Duplication y escritorio seguro](https://learn.microsoft.com/en-us/windows/win32/api/dxgi1_2/nf-dxgi1_2-idxgioutput1-duplicateoutput)
- [Cómo funciona UAC](https://learn.microsoft.com/en-us/windows/security/application-security/application-control/user-account-control/how-it-works)
- [Seguridad de uiAccess](https://learn.microsoft.com/en-us/windows/win32/winauto/uiauto-securityoverview)
- [SendSAS](https://learn.microsoft.com/en-us/windows/win32/api/sas/nf-sas-sendsas)
- [Administrator Protection](https://learn.microsoft.com/en-us/windows/security/application-security/application-control/administrator-protection)
- [Instalador de Tauri](https://v2.tauri.app/distribute/windows-installer/)
- [Requisitos de Artifact Signing](https://learn.microsoft.com/en-us/azure/artifact-signing/quickstart)
