# Arguments: `enable <program>` or `disable`.
set -eu
[ -d /run/systemd/system ] || exit 3
units=${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user
if [ "$1" = disable ]; then
    systemctl --user disable --now shellgate-agent.socket 2>/dev/null || :
    rm -f "$units/shellgate-agent.socket" "$units/shellgate-agent@.service"
    systemctl --user daemon-reload
    exit
fi
program=$(wslpath -u "$2" | sed 's/["\\]/\\&/g; s/%/%%/g; s/\$/$$/g')
mkdir -p "$units"
cat > "$units/shellgate-agent.socket" <<END
[Unit]
Description=SSH agent of Windows, through Shellgate

[Socket]
ListenStream=%t/shellgate-agent.sock
SocketMode=0600
Accept=yes
RemoveOnStop=yes

[Install]
WantedBy=sockets.target
END
cat > "$units/shellgate-agent@.service" <<END
[Unit]
Description=SSH agent of Windows, through Shellgate
CollectMode=inactive-or-failed

[Service]
ExecStart="$program" agent-relay
StandardInput=socket
StandardOutput=socket
StandardError=journal
END
systemctl --user daemon-reload
systemctl --user enable shellgate-agent.socket 2>/dev/null
systemctl --user restart shellgate-agent.socket
echo
echo "shellgate-socket=${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/shellgate-agent.sock"
