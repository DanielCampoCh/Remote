# 09. Pantalla y control remoto

Fecha: 2026-12-27. Vídeo, mouse y teclado sobre la conexión cifrada. Las
ventanas están en la [aplicación](10-aplicacion.md).

## Componentes

| Parte | Qué hace |
|---|---|
| `dch-media` | Captura, conversión de color y H.264 por GPU. Sin funciones de vídeo en la tarjeta lo hace el procesador, hasta 1080p y 30 FPS |
| `dch-input` | Mouse y teclado con `SendInput`; recuerda lo pulsado y siempre lo suelta |
| `dch-host` | Aplica los permisos: sin permiso de ver no hay captura; sin permiso de control no hay entrada |
| `dch-client` | Recibe la imagen, envía la entrada y traduce las teclas |
| `dch-app` | Visor, indicador y consentimiento |
| `dch-lab` | Diagnóstico por consola: mide la conexión; su `host` nunca comparte la pantalla |

## Cómo se comporta

- **Sin retraso acumulado.** El visor confirma cada fotograma al dibujarlo. Sin confirmación no se codifica
  otro: con mala red bajan los FPS, pero no se ve el pasado.
- **Indicador.** Barra roja siempre encima en el equipo controlado, con **Pausar control** y **Finalizar**.
  Si no puede abrirse, el equipo no acepta conexiones. Cerrarla finaliza la sesión.
- **Pausa.** Suelta las teclas y botones pulsados y descarta la entrada; la imagen continúa.
- **Sin imagen no se controla.** Si Windows muestra un aviso de administrador o el bloqueo, el visor lo
  explica y no se aplica entrada a ciegas.
- **Teclas físicas.** Se envía la posición de la tecla: manda la distribución de teclado del equipo remoto.

## Usarlo entre dos equipos

Copia **la misma versión** de `dch-app.exe` a ambos y ábrela. Quien recibe ayuda dicta su ID y su contraseña; quien
ayuda los escribe en Inicio y pulsa Conectar. Si el ID no aparece, sirve la IP que muestra el otro equipo.

## Pruebas

```powershell
cargo test --workspace
```

```powershell
cargo test -p dch-media -- --ignored
```

```powershell
node tests/app.mjs
```

La segunda captura la pantalla real y no guarda nada. La última recorre la aplicación completa y **mueve el
mouse unos segundos**; antes hay que [compilarla](10-aplicacion.md).

### Resultados (un solo equipo, Radeon RX 9060 XT, 2560×1440)

| Comprobación | Resultado |
|---|---|
| Color de la ventana de prueba en el visor | Exacto (96, 224, 224) |
| Clic a través del visor | A 1 píxel o menos del punto pedido |
| Captura → dibujado → confirmación recibida | p50 8,5–9,5 ms; p99 12,1–17,1 ms, a 57–60 FPS |
| Imagen completa a petición | 10 a 16 ms |
| Pausar desde el indicador | El clic siguiente no llega |
| Finalizar desde el equipo controlado | 41 a 68 ms |

La latencia incluye el regreso de la confirmación, pero no el tiempo del monitor. **No incluye una red
real**: los dos procesos estaban en el mismo equipo.

Se retiraron a propósito cuatro protecciones (permiso de clics y teclas, permiso del puntero, permiso de ver y
soltar al pausar) y las pruebas detectaron las cuatro.

## Límites actuales

- Falta la sesión de 2 horas que exige el [plan](05-plan.md).
- Un monitor a la vez, elegido en el visor, y sin rotación.
- `Ctrl+Alt+Supr` está pendiente. Los avisos de administrador y las ventanas elevadas necesitan el
  [servicio](11-servicio-e-instalador.md) y su permiso.
- La tecla Pausa no se envía.
- La calidad es fija (8 Mbps a 1080p, según resolución). Con poca red bajan los FPS, no el bitrate.
- 15 minutos sin mover el mouse ni teclear cierran la sesión, aunque se esté mirando; se cambia en Ajustes.
- Con tarjeta gráfica, solo se ha probado AMD. La vía sin tarjeta se comprobó con el controlador básico de
  Windows (imagen de prueba en 12 tamaños) y con la pantalla real, no en una máquina virtual.
