# 06. Costos

Precios consultados el 2026-12-27, sin impuestos. Hay que confirmarlos al contratar.

**Decisión del usuario (2026-12-27): no pagar nada.** Lo que sigue sobre VPS y dominio queda como referencia.

| Opción gratuita para Internet | Condición |
|---|---|
| Oracle Always Free ([guía](12-servidor.md)) | Elegida. 10 TB de salida al mes; pide tarjeta para verificar; puede retirar equipos inactivos |
| Tailscale Funnel en el propio PC | Descartada: el plan gratuito no admite uso comercial y se cobra por el soporte |
| Túnel rápido de Cloudflare | Descartada: la dirección cambia y es solo para pruebas |
| Relays públicos de iroh | Descartada: límites sin publicar y desaconsejados para producción |
| Abrir puertos en el router | Dudosa: en esta red hay dos routers en cadena |

## 1. Qué cuesta y qué no

| Uso | Costo de tráfico propio |
|---|---|
| LAN | Ninguno; no usa servidores |
| P2P por Internet | Casi ninguno; solo señalización |
| Relay | Todo el vídeo pasa por la VPS |

No hay costo por sesión, minuto o usuario. El límite real es el tráfico y el ancho de banda del relay.

## 2. Cálculo del relay

Supuesto: 2 Mbps de media por sesión de soporte. La Fase 3 lo sustituirá por mediciones.

```text
2 Mbps ÷ 8 × 3600 s = 900 MB = 0,9 GB por hora de sesión
```

El relay recibe y reenvía ese volumen. Donde solo se cobra la salida cuentan 0,9 GB por hora; donde se
cobran ambos sentidos, 1,8 GB.

| Horas de sesión al mes | 10 % por relay | 30 % por relay | 100 % por relay |
|---|---|---|---|
| 100 | 9 GB | 27 GB | 90 GB |
| 1.000 | 90 GB | 270 GB | 900 GB |
| 10.000 | 900 GB | 2,7 TB | 9 TB |

Transferir archivos por relay se suma a esto: 10 GB enviados son 10 GB de salida.

El porcentaje de relay depende de las redes. Los defensores de iroh citan cerca de un 90 % de conexiones
directas, pero no pudimos verificarlo; conviene presupuestar un 30 %.

## 3. VPS de referencia

En Hetzner (UE) varias fuentes sitúan CX23 en unos 5,49 €/mes y CAX11 en 5,99 €/mes, más unos 0,50 € por
IPv4, con 20 TB de tráfico incluido. Hubo dos subidas de precio en 2026 y **se ha informado de falta de
disponibilidad** en estos planes, así que no conviene depender de un solo proveedor.

| Escenario | Infraestructura | Estimación mensual |
|---|---|---|
| Solo LAN | Ninguna | 0 € |
| Uso propio o empresa pequeña | 1 VPS con todo | 6–15 € |
| Uso regular | 1 VPS central + 1 relay + copias | 15–40 € |
| Varias regiones | 1 central + 2 o 3 relays | 40–100 € |

Los rangos son estimaciones de planificación, no cotizaciones. **La ubicación importa:** si los usuarios
están en América Latina y el relay en Europa, la latencia será notable. Para ese caso conviene un relay en
la región o en el este de EE. UU., donde el tráfico incluido suele ser menor.

Evita proveedores que cobren la salida por GB: a 0,09 USD/GB, 2,7 TB costarían unos 243 USD al mes.

## 4. Otros costos

| Concepto | Referencia | ¿Obligatorio? |
|---|---|---|
| Dominio | 10–20 USD/año | Para conexiones por Internet |
| Certificados TLS | 0 (Let's Encrypt) | Sí |
| Firma de Windows | Cotizar; depende del país | Recomendado para distribuir |
| Google Play | 25 USD, pago único | Solo para publicar allí |
| Apple Developer | 99 USD/año | Para distribuir en iPhone |
| Mac o compilación macOS | Variable | Para iOS |
| Auditoría externa | Cotizar | Recomendada si se comercializa |

Salvo la VPS, las cifras de esta tabla son valores conocidos sin comprobar en esta revisión.

## 5. Control del gasto

- Acceso al relay solo para dispositivos registrados.
- Límite de bitrate en sesiones por relay, configurable por el administrador.
- Alertas al 50 %, 80 % y 95 % del tráfico incluido.
- Consola con porcentaje LAN / P2P / relay y consumo mensual.

Son controles del propietario de la infraestructura, no límites comerciales para el usuario.

## Fuentes

- [Tailscale Personal](https://tailscale.com/pricing?plan=personal) y [Funnel](https://tailscale.com/kb/1223/funnel)
- [Oracle Always Free](https://docs.oracle.com/en-us/iaas/Content/FreeTier/resourceref.htm)
- [Planes vigentes de Hetzner](https://www.hetzner.com/cloud/cost-optimized) (consultar aquí el precio oficial)
- [Comparación de precios](https://northflank.com/blog/hetzner-cloud-server-price-increases)
- [Disponibilidad y tráfico](https://www.bitdoze.com/hetzner-cloud-cost-optimized-plans/)
