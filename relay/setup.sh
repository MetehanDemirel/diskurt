#!/usr/bin/env bash
# One-shot setup for an Ubuntu VM (Oracle Cloud Always Free, Ampere A1 or AMD micro).
# Run from the folder that contains relay/ and src/:   bash relay/setup.sh
set -euo pipefail
PORT="${DISKURT_PORT:-47800}"
cd "$(dirname "$0")"

echo "==> packages"
sudo apt-get update -y
sudo apt-get install -y build-essential curl iptables-persistent

echo "==> rust"
if ! command -v cargo >/dev/null; then
  curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
fi
source "$HOME/.cargo/env"

echo "==> build"
cargo build --release
sudo install -m 755 target/release/diskurt-relay /usr/local/bin/diskurt-relay

echo "==> config"
if [ ! -f /etc/diskurt.env ]; then
  ADMIN=$(head -c 18 /dev/urandom | base64 | tr -d '/+=')
  PASS=$(head -c 9 /dev/urandom | base64 | tr -d '/+=')
  sudo tee /etc/diskurt.env >/dev/null <<EOF
DISKURT_PORT=$PORT
DISKURT_PASSWORD=$PASS
DISKURT_ADMIN_KEY=$ADMIN
DISKURT_QUEUE=30
EOF
  sudo chmod 600 /etc/diskurt.env
fi

echo "==> firewall (Oracle Ubuntu images REJECT everything except ssh by default)"
for proto in tcp udp; do
  if ! sudo iptables -C INPUT -p $proto --dport "$PORT" -j ACCEPT 2>/dev/null; then
    sudo iptables -I INPUT 5 -p $proto --dport "$PORT" -j ACCEPT
  fi
done
sudo netfilter-persistent save

echo "==> service"
sudo tee /etc/systemd/system/diskurt-relay.service >/dev/null <<EOF
[Unit]
Description=diskurt relay
After=network-online.target
Wants=network-online.target

[Service]
EnvironmentFile=/etc/diskurt.env
ExecStart=/usr/local/bin/diskurt-relay
Restart=always
RestartSec=2
DynamicUser=yes
LimitNOFILE=65536

[Install]
WantedBy=multi-user.target
EOF
sudo systemctl daemon-reload
sudo systemctl enable --now diskurt-relay
sleep 1
sudo systemctl --no-pager status diskurt-relay | head -n 5

IP=$(curl -s -4 https://ifconfig.me || echo "<public-ip>")
echo
echo "============================================================"
echo " diskurt relay is running"
echo "   Join address : $IP:$PORT"
sudo bash -c 'source /etc/diskurt.env; echo "   Password     : $DISKURT_PASSWORD   (give this to friends)"; echo "   Admin key    : $DISKURT_ADMIN_KEY   (KEEP SECRET - use as password to join as owner)"'
echo " Logs: journalctl -u diskurt-relay -f"
echo "============================================================"
