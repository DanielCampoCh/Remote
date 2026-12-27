# 10. Aplicación de escritorio

Fecha: 2026-12-27. Un solo programa, `dch-app.exe`, para recibir y dar ayuda. Funciona sin instalar y sin
privilegios de administrador. Con el [servicio instalado](11-servicio-e-instalador.md), recibir lo hace el servicio y
esta aplicación pregunta y muestra.

## Ventanas

| Ventana | Qué hace |
|---|---|
| Principal | ID, contraseña temporal, conectar, equipos en la red, historial y ajustes |
| Consentimiento | Aparece siempre encima cuando alguien acierta la contraseña |
| Indicador | Barra roja mientras ven este equipo: quién, qué puede hacer, pausar y finalizar |
| Visor | Una por cada equipo al que se ayuda: monitores, teclas, archivos, tamaño real y pantalla completa |

## Cómo se comporta

- **Aceptar es deliberado.** El botón Permitir se activa tras un segundo y no recibe el foco. Cerrar la
  ventana o dejar pasar 60 segundos es rechazar. El control puede desmarcarse y dejar solo la vista.
- **El nombre no se da por cierto.** El otro equipo elige cómo se llama; lo comprobado es el ID, y así se
  indica en la pregunta y en el historial.
- **Sin indicador no hay sesión.** La red se abre cuando el indicador está cargado. La aplicación le pregunta
  cada segundo si sigue vivo; tras 8 segundos sin respuesta corta la sesión y abre otro.
- **Cerrar la ventana** deja el programa junto al reloj, disponible. Se puede apagar en Ajustes. Para salir del todo
  se usa el menú del icono; si hay sesiones abiertas, pregunta antes.
- **Portapapeles.** Solo texto y solo con permiso. Lo marcado como confidencial por gestores de contraseñas no se envía.
- **Archivos.** Llegan a `Descargas\DCH Remote`, comprobados con SHA-256 y sin sobrescribir. Los cortes se reanudan.
  La página nunca elige rutas de este equipo: salen del selector de Windows o de lo que se arrastra.
- **Teclado completo.** Con el visor delante, todo el teclado va al otro equipo, también Alt+Tab y la tecla Windows,
  aunque se acabe de usar un botón. Ctrl+Alt+Inicio lo trae a este equipo; pulsar la imagen o Esc lo devuelve.
  Windows no deja redirigir Ctrl+Alt+Supr ni Windows+L.
- **Cada ventana solo puede pedir lo suyo.** El visor, por ejemplo, no puede responder al consentimiento.

## Varias conexiones y cortes

- Se puede ayudar a varios equipos a la vez, cada uno en su ventana; el teclado va a la que está delante. No hay un
  número máximo fijado: lo limitan la red y la GPU. Probado con dos a 60 FPS cada uno (`node tests/varios.mjs`).
- A la inversa, cada equipo admite **una sola** persona conectada a la vez.
- Un corte de red de hasta unos 30 segundos no cierra la sesión (15 s: sigue; 45 s: se pierde). Si es más largo hay que
  volver a conectar y a aceptar: la reconexión automática está pendiente.
- La sesión también se cierra a los 15 minutos sin usar mouse ni teclado, y a las 12 horas. Se cambia en Ajustes del
  equipo que **recibe** la ayuda: «Nunca» y «Sin límite».

## Datos guardados

En `%LOCALAPPDATA%\DCH Remote`: la identidad (protegida con DPAPI), el historial y los ajustes (`datos.db`,
SQLite) y los datos de WebView2. Las contraseñas temporales no se guardan. Una segunda copia abierta muestra
la primera; `--data CARPETA` usa otros datos y permite tener varias a la vez para probar.

El historial anota sesiones e intentos, también los rechazados, y agrupa los repetidos en 10 minutos. Se
guardan 90 días por defecto y 5000 entradas como máximo. No está cifrado: lo puede leer el usuario de Windows
al que pertenece.

## Compilar

Requiere Node 24, además de Rust y Build Tools. La interfaz se incluye en el ejecutable, así que se compila
primero, también antes de `cargo test --workspace`:

```powershell
npm --prefix apps/desktop ci
```

```powershell
npm --prefix apps/desktop run build
```

```powershell
cargo build --release -p dch-app
```

El resultado es `target\release\dch-app.exe`. El equipo de destino necesita WebView2, que Windows 11 ya
incluye y el [instalador](11-servicio-e-instalador.md) añade en Windows 10. No está firmado: SmartScreen o Smart App Control pueden avisar o bloquearlo en otro equipo.

## Probar

```powershell
node tests/app.mjs
```

Dura cerca de un minuto. Abre dos copias reales y las maneja por sus propias páginas. **Mueve el mouse y pulsa
solo sobre una ventana propia**; conviene no usar el equipo mientras tanto. Guarda capturas de las ventanas,
nunca del visor, en `target/capturas`.

Comprueba: ajustes, contraseña incorrecta, rechazo, cancelación, aceptación, imagen, clic, tecla, pausa,
pantalla completa, finalizar, solo ver, aviso al cerrar, indicador bloqueado, historial de ambos lados y salida.
También el registro en el servidor, archivos en los dos sentidos, segundo plano y teclado completo.

## Límites actuales

- Las funciones de la Fase 3 solo se han probado con dos copias en el mismo equipo.
- Los dos equipos deben tener esta versión: no se entiende con la anterior.
- No hay atajo global para pausar o finalizar; se usa el indicador.
- El historial es de este equipo; no se sincroniza ni tiene protección contra modificaciones.
