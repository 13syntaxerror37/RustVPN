# RustVPN

A Linux and Windows desktop VPN for **Riseup**, **Cloudflare WARP**, and **Proton VPN**. RustVPN provides a Qt window and tray controls, with encrypted DNS, a system-wide kill switch, and one system service to manage tunnels.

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

## Install on Windows

Windows 10 version 2004 or later and Windows 11, x64. The Windows build supports **Riseup** (OpenVPN UDP or the obfs4 bridge), **Cloudflare WARP** over WireGuard or MASQUE, and **Proton VPN**, with encrypted DNS and the kill switch. Riseup on Windows runs OpenVPN 3 Core over Wintun without the Linux kernel offload.

Run the installer from the `windows` build job as the account that will use RustVPN. It installs RustVPN in `C:\Program Files\RustVPN`, registers the `RustVPN` Windows service, and authorizes the account that ran Setup. To authorize a different account, run `"C:\Program Files\RustVPN\rustvpn-service.exe" --install-service DOMAIN\user` from an administrator prompt. The CI installer is unsigned. Sign `rustvpn.exe` and `rustvpn-service.exe` with your certificate before building the installer for others.

How the Windows build maps the Linux design:

| Linux | Windows |
| --- | --- |
| TUN device `rustvpn0` | Wintun adapter `RustVPN` (signed `wintun.dll` next to the executable) |
| fwmark policy routing | Half-default routes on the adapter, plus a host route that keeps the VPN endpoint on the physical network |
| nftables kill switch | Windows Filtering Platform filters in a RustVPN sublayer, replaced in one transaction |
| nftables Riseup IPv6 guard | Filters in a dynamic firewall session that block non-loopback IPv6 until Riseup stops |
| Go MASQUE and obfs4 archive linked into the executable | `rustvpn-transport.dll`, built with cgo and MinGW-w64, loaded by the service from its own folder |
| OpenVPN 3 with the Linux `ovpn` driver | OpenVPN 3 Core on a Wintun adapter that the service creates; the client sets its routes with `netsh` |
| systemd-resolved `~.` domain | DNS servers on the tunnel adapter, and a filter that blocks port 53 outside the tunnel while connected |
| systemd unit as root | Windows service running as LocalSystem |
| Unix socket with `SO_PEERCRED` | Named pipe; the service checks the caller's user SID and the desktop checks that the server runs as LocalSystem |
| `/run`, `/var/lib/rustvpn`, `/etc` | `%ProgramData%\RustVPN`, writable only by SYSTEM and administrators |
| `~/.local/share/rustvpn` | `%LOCALAPPDATA%\RustVPN` |

Service logs go to `%ProgramData%\RustVPN\service.log`. The desktop log is `%LOCALAPPDATA%\RustVPN\app.log`. Kill switch filters are not persistent across reboots: the service re-applies the saved kill switch when it starts at boot.

To build from source, install Visual Studio 2022 with C++, Rust 1.95+, Go, MinGW-w64 gcc (for cgo), CMake 3.20+, Qt 6.4+ for MSVC and vcpkg. Install OpenVPN 3's dependencies with `vcpkg install asio jsoncpp openssl tap-windows6 --triplet x64-windows-static-md`, then run `cmake -S . -B build -DCMAKE_TOOLCHAIN_FILE=<vcpkg>/scripts/buildsystems/vcpkg.cmake -DVCPKG_TARGET_TRIPLET=x64-windows-static-md` and `cmake --build build --config Release`. See the `windows` job in `.github/workflows/build.yml` for staging `wintun.dll`, `windeployqt` and the Inno Setup installer in `packaging/windows`.

### Update or uninstall

Disconnect and release the kill switch before running `./install.sh` again. The first build downloads the engines and their dependencies. Later installs reuse build artifacts. Use `./install.sh --pinned` to reuse saved or bundled engine revisions, or `./install.sh --update-engine openvpn3`, `gotatun`, or `usque` to update one engine. **Settings** shows the bundled versions and has the kill switch, Tor setup, auto-connect, and login controls.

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
