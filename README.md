# RustVPN

A Linux desktop VPN for **Riseup**, **Cloudflare WARP**, and **Proton VPN**. RustVPN provides a Qt window and tray controls, with encrypted DNS, a system-wide kill switch, and one system service to manage tunnels.

## Pick a provider

| Provider | Transport | Setup |
| --- | --- | --- |
| Riseup VPN | OpenVPN UDP or an obfs4 bridge | Connect with **Automatic**, or choose a region from Riseup’s live directory. RustVPN renews its own certificate when needed. |
| Cloudflare WARP | WireGuard or experimental MASQUE | Choose a transport and accept the enrollment prompt. Each transport uses its own credentials. |
| Proton VPN | WireGuard | Download a dual-stack Linux WireGuard profile from your Proton account and import it in **VPN Settings**. |

## Install on Linux

On CachyOS or Arch, run these commands from the source directory.

```sh
sudo pacman -S --needed base-devel rust go cmake pkgconf qt6-base curl openssl asio jsoncpp libnl nftables iproute2 iputils
./install.sh
```

Run the installer as your desktop user. It builds RustVPN, asks for administrator access to install `rustvpn.service`, and adds a launcher to your application menu. The desktop launcher and service share one executable in the root-owned `/usr/local/rustvpn` directory. The service authorizes privileged requests from the installing account.

For other distributions, use systemd 252 or newer with `systemd-resolved` running. The source build needs CMake 3.20+, a C++20 compiler, Qt Widgets 6.4+, Rust 1.95+, Go 1.26.3+ with cgo, standalone Asio, OpenSSL 3 or 4, JsonCpp, libnl-genl, and `patch`. Runtime networking uses nftables, iproute2, iputils, and curl for VPN egress checks.

### AppImage

Download the x86-64 AppImage from [GitHub Releases](https://github.com/UnLovedCookie/RustVPN/releases), make it executable, and install the service once.

```sh
chmod +x RustVPN-v*-x86_64.AppImage
./RustVPN-v0.9.4-x86_64.AppImage --install
```

Launch RustVPN from the application menu after setup. The installer copies the image to the root-owned service path and registers it with systemd. The same download supports `--uninstall` and `--uninstall --audit`. The host still needs systemd-resolved and the networking tools listed above.

### Update or uninstall

Disconnect and release the kill switch before running `./install.sh` again. The first build downloads the engines and their dependencies. Later installs reuse build artifacts. Use `./install.sh --pinned` to reuse saved or bundled engine revisions, or `./install.sh --update-engine openvpn3`, `gotatun`, or `usque` to update one engine. **Settings** shows the bundled engine versions. **Check for updates** checks RustVPN and its VPN engines. **Libraries** provides source rebuild commands for individual direct Rust and Go dependencies. Rust updates stay within the manifest’s allowed versions. Host libraries are managed by the distribution.

Quit RustVPN before uninstalling. Run `bash uninstall.sh --audit` to list current installation paths, or `bash uninstall.sh` to remove the app, its service, and its saved settings and credentials. The uninstaller covers the layout created by this installer. Earlier layouts can be removed with their matching uninstaller.

## DNS and traffic protection

- **VPN Default** uses the VPN’s resolver. **Quad9** and **AdGuard DNS** support DoH3 and DoQ, with optional encrypted fallbacks to the same provider. RustVPN implements both transports in Rust, binds their sockets to the VPN tunnel, and uses systemd-resolved for local caching.
- **Kill switch** blocks ordinary traffic when disconnected, during connection, and after tunnel failure. It also covers LAN and Tailscale traffic. Loopback, DHCP, and the required tunnel endpoints have scoped allowances. While the kill switch is blocking traffic offline, provider registration, Riseup directory and certificate requests, and engine-update checks use embedded Arti by default. With **Use Tor for setup** off, the service makes those requests directly over HTTPS, including the DNS bootstrap. Each mode opens a temporary firewall exception for its own marked sockets. A failed Tor request is reported without a direct retry. VPN handshake traffic still uses the provider endpoint or bridge.
- **IPv6** is available on the dual-stack transports. Riseup sessions temporarily block non-loopback IPv6. The guard is removed when the Riseup tunnel stops.

## Troubleshooting

- **Riseup regions** are refreshed from the provider’s directory as needed. RustVPN uses the last saved directory if a refresh fails. The available locations depend on the transport you select.
- **Kernel offload** is available for Riseup OpenVPN UDP with the Linux `ovpn` driver, included upstream since Linux 6.16. While connected, run `ip -d link show dev rustvpn0` and look for `ovpn mode p2p`. The obfs4 bridge uses a userspace tunnel.
- **Logs** are available from the tray. For the privileged service, run `journalctl -b -u rustvpn.service --no-pager`.
- **Cloudflare enrollment** uses an undocumented API, so it can break if Cloudflare changes the service.

## Develop

```sh
./build.sh --test
./build/rustvpn
```

`core/` contains the Rust controller, certificate validation, DNS forwarding, and service orchestration. `ui/` contains the Qt application and the OpenVPN and encrypted-DNS adapters. `transport/` contains the Go MASQUE and obfs4 adapters and the Rust engine-version resolver. `packaging/` contains source-build and service-install files.

The desktop runs as your user. Privileged requests use a local socket with kernel-checked peer credentials. Linux CI covers the Rust controller, Qt, native DNS, isolated network cleanup, and an OpenVPN client/server smoke test. The Arch job checks the native build against Arch’s toolchain and OpenSSL.

### License and upstream projects

RustVPN’s original code uses the [MIT License](LICENSE). This project builds and integrates [OpenVPN 3 Core](https://github.com/OpenVPN/openvpn3), [Mullvad GotaTun](https://github.com/mullvad/gotatun), [usque](https://github.com/Diniboy1123/usque), and [Lyrebird](https://gitlab.torproject.org/tpo/anti-censorship/pluggable-transports/lyrebird). Those projects retain their own license terms. RustVPN uses OpenVPN 3 Core’s MPL-2.0 option and keeps its compatibility patches under `packaging/`.
