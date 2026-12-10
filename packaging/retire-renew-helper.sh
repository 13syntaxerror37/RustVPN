#!/bin/sh
# Retire the old standalone updater without deleting customized scripts or units.
set -eu
helper="$HOME/.local/bin/renew-riseup-cert"
units="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
service="$units/renew-riseup-cert.service"
timer="$units/renew-riseup-cert.timer"

known_file() {
    path=$1
    shift
    [ -f "$path" ] && [ ! -L "$path" ] || return 1
    digest=$(sha256sum < "$path")
    digest=${digest%% *}
    for known do
        [ "$digest" != "$known" ] || return 0
    done
    return 1
}

absent_or_known() {
    { [ ! -e "$1" ] && [ ! -L "$1" ]; } || known_file "$@"
}

if [ ! -e "$helper" ] && [ ! -L "$helper" ]; then exit 0; fi
if ! known_file "$helper" \
    b02db52f552934f369d203ff8eb0f518ffa69ad74f8d20d82074ee5c4bc3164d \
    6b4668307f79b2957fcb1c6fa0ad2d75aeedf69ebec57e4ca8480eb073f8b2fb ||
   ! absent_or_known "$service" \
    d5b66e74337252a9d555f1dfb214cebc737c542e07a22318688300692814e031 \
    275fd181182ca6c1cc65cc2d8bf6864b82340cf025f56f56258528d683794820 ||
   ! absent_or_known "$timer" \
    319f9f7c0057cf6c80ff74af8aa33c57639fe0b6627923fbe60a0c50bd75d3 \
    7b5b9138234aa47baa8bab63a91f9951600297ca22033ca270d32d49f687c881; then
    printf 'Kept the unrecognized standalone updater at %s. RustVPN renews its own certificates.\n' "$helper" >&2
    exit 0
fi
if { [ -f "$timer" ] && ! systemctl --user disable --now renew-riseup-cert.timer; } ||
   { [ -f "$service" ] && ! systemctl --user stop renew-riseup-cert.service; }; then
    printf '%s\n' 'Could not stop the old standalone Riseup updater. Its files were kept.' >&2
    exit 0
fi
rm -f -- "$helper" "$service" "$timer"
systemctl --user daemon-reload || :
printf '%s\n' 'Removed the old standalone Riseup certificate updater.'
