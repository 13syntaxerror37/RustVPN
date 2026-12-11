<p align="center">
  <img src="ui/assets/mustela.png" width="92" height="92" alt="Mustela VPN ferret">
</p>
<h1 align="center">Mustela VPN</h1>
<p align="center">An open-source Linux VPN client with encrypted DNS and a system-wide kill switch.</p>
<p align="center"><a href="../../releases">Download for Linux</a> · <a href="#choose-a-vpn">VPN providers</a> · <a href="#dns-and-traffic-protection">DNS and traffic protection</a></p>

## Choose a VPN

| Provider | Transport | Setup |
| --- | --- | --- |
| Riseup VPN | OpenVPN UDP or an obfs4 bridge | Connect with **Automatic**, or choose a region from Riseup’s live directory. Mustela VPN renews its own certificate when needed. |
| Cloudflare WARP | WireGuard or experimental MASQUE | Choose a transport and accept the enrollment prompt. Each transport uses its own credentials. |
| Proton VPN | WireGuard | Download a dual-stack Linux WireGuard profile from your Proton account and import it in **VPN Settings**. |

## Install on Linux

### AppImage

Download the prebuilt x86-64 AppImage from [GitHub Releases](../../releases), mark it executable, and open it. Approve the desktop authorization prompt to install the separately downloaded system service. The desktop launcher points to the AppImage where you saved it. Keep the download in that location.

```sh
chmod +x MustelaVPN-v0.9.12-x86_64.AppImage
./MustelaVPN-v0.9.12-x86_64.AppImage
```

The desktop setup uses Polkit and a running authentication agent. A terminal alternative is to run the AppImage with `--install`. First setup needs internet access to fetch the matching service package. The host needs systemd 252 or newer, systemd-resolved, nftables, iproute2, iputils, and curl. If FUSE is unavailable, set `APPIMAGE_EXTRACT_AND_RUN=1` when opening the download.

### Build from source

On CachyOS or Arch, run these commands from the source directory.

```sh
sudo pacman -S --needed base-devel rust go cmake pkgconf qt6-base curl openssl asio jsoncpp libnl nftables iproute2 iputils
./install.sh
```

Run the installer as your desktop user. It builds Mustela VPN, asks for administrator access to install `mustela.service`, and adds a launcher to your application menu. The desktop app runs as your user. The headless `mustela-service` executable lives in the root-owned `/usr/local/mustela` directory. The service authorizes privileged requests from the installing account.

For other distributions, use systemd 252 or newer with `systemd-resolved` running. The source build needs CMake 3.20+, a C++20 compiler, Qt Widgets 6.4+, Rust 1.95+, Go 1.26.3+ with cgo, standalone Asio, OpenSSL 3 or 4, JsonCpp, libnl-genl, and `patch`. Runtime networking uses nftables, iproute2, iputils, and curl for VPN egress checks.

### Update or uninstall

AppImages check for updates automatically by default and replace the original AppImage at the same path. Updates wait until the VPN is disconnected and the kill switch is off, then ask for administrator approval. Use **Check for updates** in **Settings** to check manually, or turn off **Auto update** to use manual checks only. An app release updates the bundled components together. Source developers can still use `./install.sh` and its `--update-engine`, `--update-crate`, and `--update-go-module` options.

Run the AppImage with `--uninstall`, or run `bash uninstall.sh` from the source tree. Uninstallation closes Mustela VPN, stops its service, removes the active tunnel, restores system DNS and firewall state, and deletes saved settings and credentials. Add `--audit` to list installation paths. Mustela removes its desktop launcher, service, and any old extracted desktop files. To also delete the original AppImage, run it with `--uninstall --remove-appimage`.

Settings, logs, and VPN profiles share `$XDG_DATA_HOME/mustela` (normally `~/.local/share/mustela`). The desktop menu and optional start-at-login use standard desktop entries. The desktop runs directly from the original AppImage. The service is published as a separate asset and installs without Qt or an AppImage runtime.

## DNS and traffic protection

- **Quad9** with DoH3 and encrypted fallbacks is the default for new installations. **VPN Default** uses the VPN’s resolver. **Quad9** and **AdGuard DNS** support DoH3 and DoQ, with optional encrypted fallbacks to the same provider. Mustela VPN implements both transports in Rust, binds their sockets to the VPN tunnel, and uses systemd-resolved for local caching.
- **Kill switch** blocks ordinary traffic when disconnected, during connection, and after tunnel failure. It also covers LAN and Tailscale traffic. Loopback, DHCP, and the required tunnel endpoints have scoped allowances. While the kill switch is blocking traffic offline, provider registration, Riseup directory and certificate requests, and app update checks use embedded Arti by default. With **Use Tor for setup** off, the service makes those requests directly over HTTPS, including the DNS bootstrap. Each mode opens a temporary firewall exception for its own marked sockets. A failed Tor request is reported without a direct retry. VPN handshake traffic still uses the provider endpoint or bridge.
- **IPv6** is available on the dual-stack transports. Riseup sessions temporarily block non-loopback IPv6. The guard is removed when the Riseup tunnel stops.

## Troubleshooting

- **Riseup regions** are refreshed from the provider’s directory as needed. Mustela VPN uses the last saved directory if a refresh fails. The available locations depend on the transport you select.
- **Kernel offload** is available for Riseup OpenVPN UDP with the Linux `ovpn` driver, included upstream since Linux 6.16. While connected, run `ip -d link show dev mustela0` and look for `ovpn mode p2p`. The obfs4 bridge uses a userspace tunnel.
- **Logs** are available from the tray. For the privileged service, run `journalctl -b -u mustela.service --no-pager`.
- **Cloudflare enrollment** uses an undocumented API, so it can break if Cloudflare changes the service.

## Development

```sh
./build.sh --test
./build/mustela
```

`core/` contains the Rust controller, certificate validation, DNS forwarding, and service orchestration. `ui/` contains the Qt application and the embedded OpenVPN adapter. `transport/` contains the Go MASQUE and obfs4 adapters and the Rust engine-version resolver. `packaging/` contains source-build and service-install files.

The desktop runs as your user. Privileged requests use a local socket with kernel-checked peer credentials. Linux CI covers the Rust controller, Qt, isolated network cleanup, and an OpenVPN client/server smoke test. The Arch job checks the native build against Arch’s toolchain and OpenSSL.

### License and upstream projects

Mustela VPN’s original code uses the [MIT License](LICENSE). This project builds and integrates [OpenVPN 3 Core](https://github.com/OpenVPN/openvpn3), [Mullvad GotaTun](https://github.com/mullvad/gotatun), [usque](https://github.com/Diniboy1123/usque), and [Lyrebird](https://gitlab.torproject.org/tpo/anti-censorship/pluggable-transports/lyrebird). Those projects retain their own license terms. Mustela VPN uses OpenVPN 3 Core’s MPL-2.0 option and keeps its compatibility patches under `packaging/`.
