# Plancia: stato del server. Solo letture, nessun file scritto. Finisce quando si chiude la scheda.
base() {
  export LC_ALL=C; PATH=$PATH:/usr/sbin:/sbin; T=; command -v timeout >/dev/null 2>&1 && T='timeout 5'
  case $(uname -s) in Linux) ;; MINGW*|MSYS*|CYGWIN*) echo @@win; return;; *) echo @@no; return;; esac
  [ -r /proc/stat ] || { echo @@no; return; }
  echo @@info; echo "host=$(uname -n)"; echo "kernel=$(uname -r) $(uname -m)"
  echo "os=$(sed -n 's/^PRETTY_NAME=//p' /etc/os-release 2>/dev/null | tr -d '"')"
  echo "cpu=$(sed -n 's/^\(model name\|Model\|Hardware\)[^:]*: *//p' /proc/cpuinfo 2>/dev/null | head -n 1)"
  echo "virt=$(systemd-detect-virt 2>/dev/null)"
  n=0
  while :; do
    echo @@tick; echo "@up $(cat /proc/uptime)"; echo "@load $(cat /proc/loadavg)"; echo @cpu; grep '^cpu' /proc/stat; echo @mem; cat /proc/meminfo
    while read -r i d _; do [ "$d" = 00000000 ] && { echo "@gw $i"; break; }; done 2>/dev/null < /proc/net/route
    echo @net; cat /proc/net/dev 2>/dev/null; echo @io; grep -E ' (sd[a-z]+|vd[a-z]+|xvd[a-z]+|nvme[0-9]+n[0-9]+|mmcblk[0-9]+) ' /proc/diskstats 2>/dev/null
    echo @temp; t=
    for h in /sys/class/hwmon/hwmon*; do
      [ -r "$h/name" ] || continue; read -r k < "$h/name"; m=; [ -r "$h/device/model" ] && read -r m < "$h/device/model"
      for f in "$h"/temp*_input; do [ -r "$f" ] || continue; v=; { read -r v < "$f"; } 2>/dev/null; [ -n "$v" ] || continue; l=; [ -r "${f%_input}_label" ] && read -r l < "${f%_input}_label"; t=1; echo "$k|$l|$v|$m"; done
    done
    [ -n "$t" ] || for z in /sys/class/thermal/thermal_zone*; do [ -r "$z/temp" ] || continue; v=; { read -r v < "$z/temp"; } 2>/dev/null; [ -n "$v" ] || continue; read -r k < "$z/type"; echo "$k||$v|"; done
    if [ $((n % 10)) = 0 ]; then echo @df; D=$($T df -klPT 2>/dev/null); [ -n "$D" ] || D=$($T df -kPT 2>/dev/null); echo "$D"; fi
    if [ $((n % 3)) = 0 ] && command -v nvidia-smi >/dev/null 2>&1; then echo @gpu; $T nvidia-smi --query-gpu=name,utilization.gpu,memory.used,memory.total,temperature.gpu --format=csv,noheader,nounits 2>/dev/null; fi
    echo @@end; n=$((n + 1)); sleep 3 || return
  done
}
detail() {
  export LC_ALL=C; PATH=$PATH:/usr/sbin:/sbin; [ "$(uname -s)" = Linux ] || return
  echo @@info; echo "page=$(getconf PAGESIZE 2>/dev/null)"; echo "hz=$(getconf CLK_TCK 2>/dev/null)"; echo "cores=$(grep -c '^cpu[0-9]' /proc/stat)"; n=0
  while :; do
    echo @@tick; echo "@up $(cat /proc/uptime)"; echo @proc
    cat /proc/[0-9]*/stat 2>/dev/null | awk '{ e = 0; s = $0; while ((k = index(s, ")")) > 0) { e += k; s = substr(s, k + 1) } b = index($0, "("); split(substr($0, e + 2), f, " "); if (f[22] > 0) print $1, f[12] + f[13], f[22], substr($0, b + 1, e - b - 1) }'
    if [ $((n % 8)) = 0 ]; then echo @fail; systemctl --failed --no-legend --plain 2>/dev/null | cut -d ' ' -f 1 | head -n 20; echo "@users $(who 2>/dev/null | wc -l)"; [ -f /var/run/reboot-required ] && echo @reboot; fi
    echo @@end; n=$((n + 1)); sleep 4 || return
  done
}
