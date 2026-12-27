# 12. Servidor para conectar por Internet

Fecha: 2026-12-27. Sin servidor, DCH Remote funciona solo dentro de la misma red. `dch-server` permite encontrar un
equipo por su ID desde cualquier lugar y reenvía el tráfico cuando la conexión directa no es posible.

## VPS gratuita de Oracle, paso a paso

Vía elegida: el proyecto no debe tener costos y se cobra por el soporte, lo que descarta el plan gratuito de Tailscale.

**Antes de empezar:**

- Oracle pide una tarjeta para verificar la cuenta. Puede hacer una retención temporal; no cobra si no pasas la cuenta
  a la modalidad de pago (*Upgrade*). No la amplíes.
- La región principal (*home region*) se elige al registrarse y los recursos gratuitos solo se crean en ella. Elige la
  más cercana a tus equipos.
- Oracle **puede retirar** máquinas poco usadas (menos del 20 % de CPU y de red durante 7 días), y este servidor casi
  no consume. Por eso conviene guardar la copia del paso 6.
- Ni Oracle ni DuckDNS indican en las páginas consultadas si su servicio gratuito admite uso comercial. Revisa sus
  condiciones al registrarte.

**1. Prepara los archivos** en este PC, con Docker abierto. Quedan en `target/oracle`:

```powershell
docker build -f deploy/oracle/Dockerfile -o target/oracle .
```

**2. Crea la máquina** en la consola de Oracle (*Compute → Instances → Create instance*):

- Imagen: **Ubuntu 24.04** (*Canonical Ubuntu*).
- Tipo (*shape*): uno con la etiqueta **Always Free-eligible**. `VM.Standard.E2.1.Micro` basta (50 Mbps); si dice
  *Out of capacity*, prueba `VM.Standard.A1.Flex` con 1 OCPU y 6 GB, u otro momento.
- Red: con **dirección IPv4 pública**.
- Clave SSH: descarga la clave privada y no la compartas.

Visto el 2026-12-27 en Bogotá: solo se ofrece `VM.Standard.A1.Flex`, no la E2.1.Micro, y dos intentos dieron
*Out of capacity*. No hay otro dominio de disponibilidad en esa región: toca reintentar. Al crear la red en el mismo
formulario no deja activar la IP pública; se asigna después. La estimación muestra 2 $/mes por el disco sin descontar
la parte gratuita (200 GB).

**3. Abre los puertos** en la red de la máquina (*Subnet → Security List → Add Ingress Rules*), con origen
`0.0.0.0/0`: **TCP 80, TCP 443, UDP 7842 y UDP 47111**.

**4. Crea el subdominio** en <https://www.duckdns.org>: elige un nombre y escribe la IP pública de la máquina.

**5. Copia e instala.** Cambia la ruta de la clave, la IP, el nombre y el correo:

```powershell
scp -i CLAVE.key -r target/oracle ubuntu@IP:dch
```

```powershell
ssh -i CLAVE.key ubuntu@IP "sudo bash dch/instalar.sh NOMBRE.duckdns.org TU@CORREO && rm -rf dch"
```

Si da un error, corrígelo y repite solo el segundo comando. Al terminar muestra el código. Pégalo en *Ajustes → Servidor para Internet* de cada equipo. Para actualizar el
servidor se repite el paso 1 y este; el código no cambia.

**6. Guarda una copia** en tu PC. Contiene las claves del servidor: guárdala como una contraseña.

```powershell
ssh -i CLAVE.key ubuntu@IP "sudo tar czf - -C /var/lib/dch . | base64 -w0" > respaldo.txt
```

```powershell
[IO.File]::WriteAllBytes("$PWD\respaldo.tgz", [Convert]::FromBase64String((Get-Content respaldo.txt -Raw).Trim()))
```

Si Oracle retira la máquina: crea otra, cambia la IP en DuckDNS, copia `respaldo.tgz` dentro de `target/oracle` y
repite el paso 5. Los equipos siguen con el mismo código. Después saca la copia de esa carpeta.

## Otra VPS: qué hace falta

- Un equipo siempre encendido con IP pública: una VPS pequeña con Linux, o un PC propio con puertos redirigidos.
- Un dominio o subdominio que apunte a él.
- Puertos abiertos: **80 y 443 TCP; 7842 y 47111 UDP**.

En los equipos no hay que abrir nada.

## Con Docker

En el servidor, con el proyecto copiado, crea `deploy/.env` a partir de `deploy/.env.example` y ejecuta:

```bash
docker compose -f deploy/compose.yaml up -d --build
```

```bash
docker compose -f deploy/compose.yaml logs dch-server
```

El registro muestra el **código del servidor**, como `https://relay.ejemplo.com/#…`. Pégalo en *Ajustes → Servidor
para Internet* de los dos equipos. El dominio debe apuntar ya al servidor antes de arrancarlo: el certificado se pide en ese momento. Cuando el menú lateral diga «Disponible por Internet con tu ID», está listo.

## Sin Docker

```bash
dch-server --datos /var/lib/dch --dominio relay.ejemplo.com --correo tu@correo.com
```

Para probar en la red local, sin certificado:

```powershell
target\release\dch-server.exe --datos target\servidor --http 0.0.0.0:8080 --url http://IP-DE-ESTE-PC:8080
```

## Qué ve y qué no

Ve direcciones IP, claves públicas, IDs, horarios y volumen. No puede leer la sesión ni la contraseña: el cifrado es
entre los dos equipos. Si diera una clave falsa, la autenticación fallaría.

El código incluye la clave de acceso al servidor. Quien lo tenga puede usarlo y buscar IDs, pero no entrar en un
equipo. Guárdalo como una contraseña. Cada equipo puede hacer 30 búsquedas por minuto.

## Datos

En la carpeta de datos quedan la identidad, el código, el certificado y `equipos.db`. Cópiala para conservar el
código: si se pierde, hay que cambiarlo en todos los equipos.

## Comprobado y pendiente

| | |
|---|---|
| Dos equipos sin ruta directa se conectan por el relay y pasan archivos | Prueba automática, en un equipo |
| Se recupera al reiniciar el servidor; rechaza un código falso | Prueba automática |
| Dominio público, Let's Encrypt y dos redes distintas | **Sin probar** |
| Imagen de Docker: sin root, solo lectura, conserva el código al reiniciar; tres equipos registrados y dos sesiones a la vez | Comprobado el 2026-12-27 en un equipo, sin TLS |
| Cuentas, consola, revocación de equipos y copias de seguridad | Pendiente (Fase 4) |
| Instalador de Oracle en Ubuntu 24.04 con su cortafuegos: puertos, reinicio, actualización y copia | `bash tests/oracle.sh`, sin Internet |
| Programa para Ampere (ARM) | Arranca emulado; sin probar en una máquina real |
