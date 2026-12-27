# 03. Seguridad y privacidad

## 1. Qué se protege y de quién

| Atacante | Puede | No debe poder |
|---|---|---|
| Alguien en la misma red | Ver que hay conexión; anunciar un ID falso | Leer, alterar o suplantar la sesión |
| Quien conoce el ID | Solicitar conexión | Entrar sin contraseña ni consentimiento |
| Servidor o relay comprometido | Negar el servicio, ver metadatos, mentir sobre qué clave corresponde a un ID | Leer sesiones, averiguar contraseñas sin conexión, autorizarse a sí mismo |
| Controlador autorizado malicioso | Usar los permisos concedidos | Ampliarlos, ocultar el indicador o seguir tras la revocación |
| Programa local sin privilegios | Lo que ya puede hacer ese usuario | Usar el servicio SYSTEM para elevarse |

Fuera de alcance: un equipo ya comprometido con permisos de administrador. Ningún programa puede
protegerse de su propio administrador.

## 2. Autenticación

**Contraseña temporal.** Ocho caracteres aleatorios de un alfabeto sin símbolos confundibles (39
bits). Cambia tras cada sesión, cada 24 horas o a petición. Se comprueba mediante OPAQUE, vinculado a las
claves de ambos equipos y a esa conexión TLS. Un servidor que entregue una clave falsa no puede retransmitir
la autenticación ni probar contraseñas por su cuenta: cada intento exige interactuar con el equipo.

> `opaque-ke` fue auditado por NCC Group en 2021, en una versión anterior a la 4.x que implementa el RFC
> final. No encontramos una auditoría de la versión actual. Conviene una revisión externa antes de
> comercializar.

**Fuerza bruta.** Límite por clave de dispositivo, por IP y global en el equipo, con espera creciente.
El límite global importa porque un atacante puede generar claves nuevas sin costo. Valores: 3 intentos
libres, después 30 segundos que se duplican hasta 15 minutos, y 20 intentos por minuto en total. Tras 10
fallos seguidos la contraseña se sustituye y se avisa al usuario. El intento cuenta desde que el equipo
responde, no al confirmarse: esa respuesta ya permite comprobar una contraseña.

**Consentimiento.** Acertar la contraseña no basta: en toda sesión atendida el usuario debe aceptar en
su pantalla, viendo quién se conecta y qué permisos pide. Sin respuesta en 60 segundos, se rechaza.

**Invitaciones.** Token aleatorio de 128 bits, de un solo uso y con caducidad de 15 minutos por defecto.
Contiene la clave pública del equipo, por lo que no hay que confiar en el servidor para identificarlo.

**Acceso desatendido.** Apagado por defecto. Para activarlo, el propietario debe tener permisos de
administrador en ese equipo. Exige a la vez:

1. que la clave del controlador esté autorizada previamente en ese equipo;
2. una contraseña propia, distinta de la temporal, guardada solo como verificador OPAQUE;
3. un código TOTP.

El indicador visible también aparece en sesiones desatendidas.

## 3. Cifrado

- Extremo a extremo: TLS 1.3 sobre QUIC entre los dos equipos, también cuando se usa relay.
- Con los servidores: TLS normal (HTTPS/WSS).
- Clave privada en Windows: DPAPI y ACL restringida. En móvil: Keystore y Keychain.
- No se inventa criptografía propia.

## 4. Permisos por sesión

Se comprueban en el equipo asistido en cada operación. La interfaz del controlador solo los refleja.

| Permiso | Valor inicial propuesto |
|---|---|
| Ver pantalla | Sí |
| Controlar mouse y teclado | Sí, visible y desmarcable al aceptar |
| Portapapeles | No |
| Recibir / enviar archivos | No |
| Ver información del equipo | No |
| Pantallas de administrador y cambio de usuario | No; hay que marcarlo cada vez y exige el servicio |
| Reiniciar o apagar | No; confirmación en cada uso |

El usuario local puede retirar cualquier permiso durante la sesión.

## 5. Control del usuario local

- Barra siempre visible con el nombre del controlador, el tiempo y el botón **Finalizar**.
- Atajo global para finalizar de inmediato y otro para bloquear la entrada remota.
- Si el indicador deja de funcionar, la sesión se cierra. No existe una opción para ocultarlo.

Hoy existen la barra (con el ID, el nombre y el tiempo), pausar y finalizar. Sin indicador no se aceptan conexiones, y
cerrarlo finaliza la sesión. Si se bloquea, la sesión se corta en unos 8 segundos. **Pendientes:** los atajos globales.

Las sesiones inactivas caducan (15 minutos por defecto) y hay una duración máxima configurable. No es un
límite comercial: el propietario puede ampliarla o desactivarla. Una reconexión breve usa un token en
memoria ligado a la clave del dispositivo.

## 6. Dispositivos de confianza y revocación

La lista reside en el equipo asistido y **esa lista decide**, no el servidor. Revocar un dispositivo
borra su autorización y corta sus sesiones activas. La revocación desde la consola llega cuando el equipo
esté en línea, y la consola debe mostrar si quedó pendiente.

"De confianza" evita escribir la contraseña. No evita el consentimiento, salvo que además se haya
configurado el acceso desatendido.

## 7. Registros

Conexiones, intentos fallidos, permisos, transferencias (nombre, tamaño, hash, resultado) y acciones
administrativas. En modo instalado solo el servicio puede escribirlos y cada entrada incluye el hash de la
anterior, para detectar alteraciones. Un administrador del equipo todavía podría borrar el registro
completo.

Nunca se registran teclas, contenido del portapapeles, imágenes de pantalla ni contraseñas.

## 8. Límites del producto

No habrá instalación silenciosa oculta, modo invisible, registro de teclas, captura de credenciales,
desactivación de UAC o del antivirus ni aprobación automática de elevaciones.

## 9. Verificación

- Pruebas de cada transición y permiso, incluidas las que deben fallar.
- Fuzzing de los mensajes recibidos por red y por named pipes.
- Pruebas de intermediario, repetición, fuerza bruta y servidor que entrega claves falsas.
- `cargo audit` y `cargo deny` en cada compilación.
- Auditoría externa recomendada antes de distribuir a terceros.

## 10. Actualizaciones

Paquetes firmados con una clave de actualización separada del certificado de Windows, guardada fuera del
servidor. El cliente rechaza firmas inválidas y versiones anteriores. Comprometer la VPS no debe permitir
distribuir una versión falsa. El usuario decide cuándo instalar.

## Fuentes

- [opaque-ke y su auditoría](https://docs.rs/crate/opaque-ke/latest)
- [Relays de iroh](https://docs.iroh.computer/concepts/relays)
