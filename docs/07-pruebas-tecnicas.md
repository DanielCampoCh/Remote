# 07. Resultados de las pruebas técnicas

Fecha: 2026-12-27. Código en [`spikes/`](../spikes). Es desechable: no forma parte del producto.

**Conclusión: se mantiene la arquitectura.** No hace falta ninguna de las alternativas previstas.

Equipo: Ryzen 5 9600X, Radeon RX 9060 XT, Windows 11 Pro, Rust 1.101, WebView2 159.

## S1. Captura y H.264

| Caso | Codificador | Captura → H.264, p50 / p99 | Retenidos |
|---|---|---|---|
| Sintético 1080p, 60 FPS | GPU AMD | 6,6 / 8,6 ms | 0 |
| Sintético 1080p, 30 FPS | Software de Windows | 5,1 / 7,3 ms | 0 |
| Pantalla real 1440p, 60 FPS | GPU AMD | 6,0 / 6,8 ms | 0 |

Cada fotograma sale antes de que entre el siguiente. La pantalla real se codificó y descartó en memoria;
no se guardó. Esa medición es anterior a la corrección de color, que no se ha vuelto a medir a 1440p.

## S2. WebCodecs en WebView2

| Flujo | Decodificación, p50 / p99 | De Rust al lienzo, p50 / p99 | Entregados |
|---|---|---|---|
| 1080p60, por GPU | 0,4 / 0,7 ms | 2,1 / 3,4 ms | 359 de 359 |
| 1080p60, por CPU | 0,9 / 3,8 ms | 2,9 / 6,0 ms | 359 de 359 |

"Por GPU" es lo solicitado a WebView2 (`prefer-hardware`); no se comprobó por separado qué unidad lo hizo.

**Fallo encontrado y corregido:** el conversor de vídeo escribía color de rango completo y el receptor lo
leía como limitado (224 se veía 242). Ahora se fija BT.709 limitado y el color comprobado llega exacto. El
producto debe conservar esta configuración y su prueba.

## S3. iroh en LAN

| Comprobación | Resultado |
|---|---|
| Conexión por IP y puerto | Sí, 2,8 ms |
| Conexión solo con la clave pública, por mDNS | Sí, 361 ms |
| Identidad falsa en la dirección correcta | Rechazada |
| Distinguir ruta directa de relay | Sí |
| Cancelar un flujo sin perder la conexión | Sí |
| Clave de canal común, necesaria para OPAQUE | Idéntica en ambos extremos |
| Vídeo a 60 FPS hasta el acuse, p99 | 0,6 ms |
| Lo mismo durante una copia de 347 MB/s, p99 | 5,9 ms |
| Contacto con servidores ajenos | Ninguno observado |

Lo último se comprobó con la traza completa de iroh, los sockets del proceso y la caché DNS, no con una
captura de paquetes. Se compila sin `portmapper` para que no envíe peticiones UPnP al router.

## Lo que aún no está demostrado

- **S3 usó dos procesos del mismo equipo.** No mide una red real, Wi-Fi, pérdida ni el cortafuegos de Windows.
- No se desconectó Internet.
- S1 y S2 se midieron por separado. Sumados con S3 dan unos 9 ms, sin contar la espera de la pantalla ni la
  red. **No es una medición de extremo a extremo.**
- Solo se probó una GPU AMD. Faltan Intel, NVIDIA y un equipo modesto.
- El patrón sintético es fácil de comprimir. La nitidez del texto real sigue sin evaluarse.
- Las pruebas duran segundos; falta la sesión de 2 horas.

## Repetirlas

Desde `spikes/`, cada comando por separado:

```powershell
cargo build --release
```

```powershell
.\target\release\s3-iroh.exe
```

```powershell
.\target\release\s1-capture.exe synthetic hw 60 6 target\s1_60.bin
```

```powershell
.\target\release\s2-webcodecs.exe target\s1_60.bin 60
```

Hay que abrir una terminal nueva tras instalar Rust para que reconozca `cargo`.
