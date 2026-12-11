# RustVPN

A Linux desktop VPN for **Riseup**, **Cloudflare WARP**, and **Proton VPN**. RustVPN provides a Qt window and tray controls, with encrypted DNS, a system-wide kill switch, and one system service to manage tunnels.

## Pick a provider

| Provider | Transport | Setup |
| --- | --- | --- |
| Riseup VPN | OpenVPN UDP or an obfs4 bridge | Connect with **Automatic**, or choose a region from Riseup’s live directory. RustVPN renews its own certificate when needed. |
| Cloudflare WARP | WireGuard or experimental MASQUE | Choose a transport and accept the enrollment prompt. Each transport uses its own credentials. |
| Proton VPN | WireGuard | Download a dual-stack Linux WireGuard profile from your Proton account and import it in **VPN Settings**. |

## Install on Linux

### AppImage

Download `RustVPN-<version>-x86_64.AppImage` from the [latest release](https://github.com/13syntaxerror37/RustVPN/releases/latest), make it executable, and run it as your desktop user. On first start, RustVPN asks for administrator access to install `rustvpn.service`. It copies the service executable and the libraries the AppImage bundles to `/usr/local/rustvpn`. You can also run `./RustVPN-<version>-x86_64.AppImage --install-service` from a terminal, and remove everything with `--uninstall`. The AppImage needs systemd 252 or newer with `systemd-resolved` running, nftables, iproute2, and curl, and a distribution with glibc 2.39 or newer.

**Settings → Check for updates** offers new RustVPN releases. In the AppImage, it downloads the new AppImage, checks it against the SHA-256 digest GitHub publishes for the release asset, and replaces the file you run. After the restart, RustVPN asks for administrator access to update its service. The AppImage also embeds update information for AppImageUpdate-compatible tools.

### Build from source

On CachyOS or Arch, run these commands from the source directory.

```sh
sudo pacman -S --needed base-devel rust go cmake pkgconf qt6-base curl openssl asio jsoncpp libnl nftables iproute2 iputils
./install.sh
```

Run the installer as your desktop user. It builds RustVPN, asks for administrator access to install `rustvpn.service`, and adds a launcher to your application menu. The desktop launcher and service share one executable in the root-owned `/usr/local/rustvpn` directory. The service authorizes privileged requests from the installing account.

For other distributions, use systemd 252 or newer with `systemd-resolved` running. The source build needs CMake 3.20+, a C++20 compiler, Qt Widgets 6.4+, Rust 1.95+, Go 1.26.3+ with cgo, standalone Asio, OpenSSL 3 or 4, JsonCpp, libnl-genl, and `patch`. Runtime networking uses nftables, iproute2, iputils, and curl for VPN egress checks.

### Update or uninstall

Disconnect and release the kill switch before running `./install.sh` again. The first build downloads the engines and their dependencies. Later installs reuse build artifacts and check the three tunnel engines for new releases. Use `./install.sh --pinned` to reuse saved or bundled versions.

Each external engine and library can be updated on its own:

| Engine | Used for | Update with |
| --- | --- | --- |
| OpenVPN 3 Core | Riseup OpenVPN | `./install.sh --update-engine openvpn3` |
| GotaTun | WireGuard | `./install.sh --update-engine gotatun` |
| usque | WARP MASQUE | `./install.sh --update-engine usque` |
| Lyrebird | Riseup obfs4 bridge | `./install.sh --update-engine lyrebird` |
| Arti | Tor for setup requests | `./install.sh --update-engine arti` |
| Quinn | DoH3 and DoQ | `./install.sh --update-engine quinn` |
| rustls | TLS for encrypted DNS and setup | `./install.sh --update-engine rustls` |

You can name several engines at once. A new upstream release can change its API. If a build fails after an update, `./install.sh --reset-engine <engine>` returns that engine to the bundled version. **Settings** lists every engine and library with the version in use, including Qt and OpenSSL, and has the kill switch, Tor setup, auto-connect, and login controls. **Check for updates** lists newer releases of RustVPN and of each engine. In a source install, it copies the matching `install.sh` command.

Quit RustVPN before uninstalling. Run `bash uninstall.sh --audit` to list current installation paths, or `bash uninstall.sh` to remove the app, its service, and its saved settings and credentials. The uninstaller covers the layout created by this installer. Earlier layouts can be removed with their matching uninstaller.

## DNS and traffic protection

- **VPN Default** uses the VPN’s resolver through systemd-resolved, which caches answers according to your system `Cache=` setting. **Quad9** and **AdGuard DNS** support DoH3 and DoQ, with optional encrypted fallbacks to the same provider. RustVPN implements both transports in Rust, binds their sockets to the VPN tunnel, and serves them to systemd-resolved from a loopback forwarder. Its runtime resolved configuration sets `Cache=yes` and `CacheFromLocalhost=yes`, so systemd-resolved keeps caching those answers.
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

### Releases

Pushing a `v<version>` tag that matches the version in `CMakeLists.txt` and `core/Cargo.toml` runs the **Release AppImage** workflow. It builds the AppImage on Ubuntu 24.04, runs a smoke test, and creates a draft GitHub release with the AppImage, its `.zsync` file, and `SHA256SUMS`. Sign the assets, then publish the draft. Drafts are not offered by **Check for updates**. To ship engine updates, run the workflow manually with the engine names, or build locally with `packaging/appimage/build-appimage.sh build dist` after `./build.sh`.

### License and upstream projects

RustVPN’s original code uses the [MIT License](LICENSE). This project builds and integrates [OpenVPN 3 Core](https://github.com/OpenVPN/openvpn3), [Mullvad GotaTun](https://github.com/mullvad/gotatun), [usque](https://github.com/Diniboy1123/usque), [Lyrebird](https://gitlab.torproject.org/tpo/anti-censorship/pluggable-transports/lyrebird), [Arti](https://gitlab.torproject.org/tpo/core/arti), [Quinn](https://github.com/quinn-rs/quinn), and [rustls](https://github.com/rustls/rustls). The AppImage also bundles Qt and OpenSSL. Those projects retain their own license terms. RustVPN uses OpenVPN 3 Core’s MPL-2.0 option and keeps its compatibility patches under `packaging/`.
