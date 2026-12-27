#!/bin/bash
# Prueba deploy/oracle/instalar.sh en un Ubuntu 24.04 con systemd y el cortafuegos de las imágenes de Oracle.
# La red no tiene salida a Internet: no se pide ningún certificado. Uso, desde la raíz y con target/oracle ya creado:
#   bash tests/oracle.sh
export MSYS_NO_PATHCONV=1
bad=0; check() { if [ "$1" = 0 ]; then echo "OK $2"; else echo "FALLO $2"; bad=1; fi; }
clean() { docker rm -f dcho-vps dcho-otro >/dev/null 2>&1; docker network rm dcho >/dev/null 2>&1; }
clean; trap clean EXIT
docker build -q -t dcho-ubuntu - >/dev/null <<'D' || exit 1
FROM ubuntu:24.04
RUN apt-get update -qq && echo iptables-persistent iptables-persistent/autosave_v4 boolean true | debconf-set-selections \
 && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq systemd systemd-sysv iptables-persistent netcat-openbsd curl iproute2
# Hace de servicio que dice la IP pública: aquí no hay Internet.
RUN printf '#!/bin/sh\necho ip=$(hostname -I | cut -d" " -f1)\n' > /usr/local/bin/curl && chmod +x /usr/local/bin/curl
RUN printf '*filter\n:INPUT ACCEPT [0:0]\n:FORWARD ACCEPT [0:0]\n:OUTPUT ACCEPT [0:0]\n-A INPUT -m state --state RELATED,ESTABLISHED -j ACCEPT\n-A INPUT -i lo -j ACCEPT\n-A INPUT -p tcp --dport 22 -j ACCEPT\n-A INPUT -j REJECT --reject-with icmp-host-prohibited\nCOMMIT\n' > /etc/iptables/rules.v4
CMD ["/sbin/init"]
D
docker network create --internal dcho >/dev/null
D=relay.prueba.example
vps() { docker run -d --name dcho-vps --privileged --cgroupns=private --tmpfs /run --network dcho --network-alias "$D" dcho-ubuntu >/dev/null; for _ in $(seq 20); do docker exec dcho-vps systemctl is-system-running 2>/dev/null | grep -qE 'running|degraded' && break; sleep 1; done; docker cp -q target/oracle dcho-vps:/root/dch; }
sh() { docker exec dcho-vps bash -c "$1"; }
install() { sh "bash /root/dch/instalar.sh $D a@ejemplo.com" 2>&1; }
code() { grep -oE 'https://\S+#\S+' | tail -1; }
port() { docker exec dcho-otro nc -z -w 2 "$D" "$1"; }
vps; docker run -d --name dcho-otro --network dcho dcho-ubuntu sleep 600 >/dev/null
sh 'systemctl is-active -q netfilter-persistent'; check $? 'el cortafuegos de partida está activo'
! port 80; check $? 'antes de instalar, el puerto 80 está cerrado'
out=$(sh "bash /root/dch/instalar.sh otro.example a@ejemplo.com" 2>&1); [[ $out == *"apunta a 'nada'"* ]]; check $? 'avisa si el dominio no apunta al servidor'
out=$(install); c1=$(code <<<"$out"); [ -n "$c1" ]; check $? 'se instala y muestra el código'; [ -n "$c1" ] || echo "$out"
port 80 && port 443; check $? 'los puertos 80 y 443 responden desde otro equipo'
sh "ss -lun | grep -q ':7842 ' && ss -lun | grep -q ':47111 '"; check $? 'escucha en 7842 y 47111 UDP'
[ "$(sh 'ps -o user= -C dch-server')" != root ]; check $? 'no se ejecuta como root'
c2=$(install | code); [ "$c1" = "$c2" ]; check $? 'repetir la instalación conserva el código'
[ "$(sh 'iptables -S INPUT | grep -c dch-server')" = 4 ] && [ "$(sh "grep -c '# dch-server' /etc/hosts")" = 1 ]; check $? 'repetir no duplica reglas'
sh 'tar czf /root/respaldo.tgz -C /var/lib/dch .'; docker cp -q dcho-vps:/root/respaldo.tgz target/respaldo-prueba.tgz
docker restart dcho-vps >/dev/null; sleep 6; port 443; check $? 'tras reiniciar la máquina vuelve a funcionar'
docker rm -f dcho-vps >/dev/null; vps; docker cp -q target/respaldo-prueba.tgz dcho-vps:/root/dch/respaldo.tgz
out=$(install); c3=$(code <<<"$out"); [ "$c1" = "$c3" ]; check $? 'una máquina nueva recupera el código desde la copia'; [ "$c1" = "$c3" ] || echo "$out"
out=$(install); [[ $out == *"quita respaldo.tgz"* ]]; check $? 'no sustituye un servidor ya instalado'
rm -f target/respaldo-prueba.tgz
docker run --rm --platform linux/arm64 -v "$(pwd -W 2>/dev/null || pwd)/target/oracle:/o:ro" ubuntu:24.04 bash -c 'uname -m; timeout 8 /o/dch-server-aarch64 --datos /tmp/d --http 127.0.0.1:8080' 2>&1 | grep -qE 'http://\S+#'; check $? 'el programa para Ampere (ARM) arranca'
exit $bad
