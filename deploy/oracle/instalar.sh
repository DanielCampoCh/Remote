#!/bin/bash
# Instala o actualiza dch-server en una VPS con Ubuntu 24.04. Se puede repetir sin perder el código.
# Uso: sudo bash instalar.sh DOMINIO CORREO
# Si junto a este archivo hay un respaldo.tgz, recupera de él la identidad y el código.
set -euo pipefail
fail() { echo "ERROR: $*" >&2; exit 1; }
cd "$(dirname "$0")"
[ $# -eq 2 ] || fail "uso: sudo bash instalar.sh DOMINIO CORREO"
[ "$(id -u)" -eq 0 ] || fail "ejecútalo con sudo"
domain=$1 email=$2
[[ $domain =~ ^[a-z0-9.-]+\.[a-z]+$ ]] || fail "el dominio no es válido (en minúsculas, sin https://)"
[[ $email =~ ^[A-Za-z0-9._+-]+@[A-Za-z0-9.-]+$ ]] || fail "el correo no es válido"
bin=dch-server-$(uname -m)
[ -f "$bin" ] || fail "falta el archivo $bin"
chmod +x "$bin"
{ "./$bin" 2>&1 || true; } | grep -q 'dch-server --datos' || fail "el programa no funciona en este sistema; usa Ubuntu 24.04"

# Sin esto, Let's Encrypt rechazaría el certificado y limitaría los reintentos.
sed -i '/# dch-server$/d' /etc/hosts 2>/dev/null || { grep -v '# dch-server$' /etc/hosts > /tmp/hosts.dch; cat /tmp/hosts.dch > /etc/hosts; rm /tmp/hosts.dch; }
mine=$(curl -4fsS --max-time 10 https://1.1.1.1/cdn-cgi/trace | sed -n 's/^ip=//p') || fail "este servidor no tiene salida a Internet"
points=$(getent ahostsv4 "$domain" | awk 'NR==1{print $1}') || true
[ "$points" = "$mine" ] || fail "$domain apunta a '${points:-nada}' y este servidor es $mine. Corrígelo y repite."

# Las imágenes de Oracle rechazan todo salvo SSH: las reglas van antes de ese rechazo.
if command -v iptables >/dev/null; then
  for p in tcp:80 tcp:443 udp:7842 udp:47111; do
    rule=(INPUT -p "${p%:*}" --dport "${p#*:}" -m comment --comment dch-server -j ACCEPT)
    iptables -C "${rule[@]}" 2>/dev/null || iptables -I "${rule[@]}"
  done
  if command -v netfilter-persistent >/dev/null; then netfilter-persistent save >/dev/null 2>&1
  else echo "AVISO: no se pudieron guardar las reglas del cortafuegos; se perderán al reiniciar."; fi
fi
# El servidor se conecta a su propio relay sin pasar por la dirección pública.
echo "127.0.0.1 $domain # dch-server" >> /etc/hosts

install -m 755 "$bin" /usr/local/bin/dch-server.new
mv /usr/local/bin/dch-server.new /usr/local/bin/dch-server
cat > /etc/systemd/system/dch-server.service <<U
[Unit]
Description=Servidor de DCH Remote
After=network-online.target
Wants=network-online.target
[Service]
ExecStart=/usr/local/bin/dch-server --datos /var/lib/dch --dominio $domain --correo $email
Restart=always
RestartSec=5
DynamicUser=yes
StateDirectory=dch
StateDirectoryMode=0700
AmbientCapabilities=CAP_NET_BIND_SERVICE
CapabilityBoundingSet=CAP_NET_BIND_SERVICE
NoNewPrivileges=yes
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes
[Install]
WantedBy=multi-user.target
U
systemctl daemon-reload
if [ -f respaldo.tgz ]; then
  [ ! -e /var/lib/dch/acceso.key ] || fail "ya hay un servidor instalado: quita respaldo.tgz para no sustituirlo"
  mkdir -p -m 700 /var/lib/private/dch
  tar xzf respaldo.tgz -C /var/lib/private/dch
  echo "Datos recuperados de respaldo.tgz"
fi
systemctl enable -q dch-server
since=$(date '+%Y-%m-%d %H:%M:%S')
systemctl restart dch-server
for _ in $(seq 20); do
  code=$(journalctl -u dch-server --since "$since" -o cat 2>/dev/null | grep -oE 'https://\S+#\S+' | tail -1) || true
  [ -n "${code:-}" ] && break
  sleep 1
done
[ -n "${code:-}" ] || { journalctl -u dch-server -n 20 --no-pager >&2; fail "el servidor no arrancó"; }
echo
echo "Servidor instalado. Pega este código en Ajustes > Servidor para Internet de cada equipo:"
echo
echo "$code"
echo
echo "Guárdalo como una contraseña."
