# RustVPN

A Linux desktop VPN with a native Qt window and tray controls. Pick a provider, choose DNS, then connect. One system service manages the firewall, encrypted resolver, and built-in transports. Each protocol uses the same `rustvpn0` interface name, with its backend shown in the link alias. Press the power button again to cancel a connection attempt.

| Provider | Connection | Getting started |
| --- | --- | --- |
| Riseup VPN | OpenVPN over UDP or a TCP obfs4 censorship bridge | Pick a region. Automatic has the broadest choice of gateways. Bridge availability depends on the provider directory. |
| Cloudflare WARP | WireGuard or experimental MASQUE over HTTP/3 | Choose the protocol in VPN Settings. Each protocol enrolls its own credentials with Cloudflare after consent. |
| Proton VPN | WireGuard | Generate a dual-stack Linux WireGuard configuration in your Proton account and import it in VPN Settings. |

### Install

On CachyOS or Arch, install the build and runtime packages from your distribution:

```sh
sudo pacman -S --needed base-devel rust go cmake pkgconf qt6-base curl openssl asio jsoncpp libnl nftables iproute2 iputils
./install.sh
```

Run the installer as your desktop user. It builds RustVPN, asks for administrator access to install its system service, and adds RustVPN to your application menu. The service authorizes firewall and transport requests from the installing account. Run the same installer to update after disconnecting and releasing the firewall.

Other Linux distributions need Qt Widgets 6.4+, Rust/Cargo 1.95+, Go 1.26.3+ with cgo, CMake, libcurl, OpenSSL 3 or 4, standalone Asio, JsonCpp, libnl-genl, and systemd 252+. The first build downloads Rust crates and Go modules. Later installs reuse the build output. Run `./build.sh --test` to run Rust tests alongside a local build. Enable systemd-resolved and use its local stub for system-wide encrypted DNS. DoH3 needs an HTTP/3-enabled curl library. DoQ needs OpenSSL with QUIC support.

### DNS and IPv6

**VPN Default** uses the VPN’s DNS settings. Select **Quad9** or **AdGuard DNS** for DoH3 or DoQ. Encrypted fallbacks use the same provider. The service binds encrypted upstream connections to the tunnel, offers IPv6 and IPv4 endpoints on WARP and Proton, and uses systemd-resolved to cache replies. Riseup temporarily blocks non-loopback IPv6 and releases that block on disconnect.

### Blocking internet access

**Kill switch** blocks internet access while disconnected, during activation, and after a tunnel failure. The service restores this policy at boot. Turn the switch off to restore ordinary internet access. Loopback and DHCP remain available. During connection, the selected provider endpoint is allowed through the firewall. The switch applies to the entire machine, including LAN and Tailscale traffic.

You can toggle the kill switch on a connected tunnel. When you enable it offline, RustVPN prepares the selected provider before applying the block. The switch takes effect after preparation succeeds. While blocking is active and the tunnel is disconnected, the service can briefly allow its own marked HTTPS traffic for WARP registration, Riseup gateway discovery and certificate renewal, and GitHub engine-version checks. This includes the service's HTTPS DNS bootstrap. Ordinary application traffic stays blocked.

Riseup regions come from the provider's gateway directory and are filtered by the selected protocol. RustVPN refreshes the directory as needed, at most once every five minutes, and can use the last saved directory if a refresh fails.

### Troubleshooting

On Linux 6.16 and newer, Riseup over OpenVPN UDP can use the kernel's `ovpn` data channel. With Riseup connected, run `ip -d link show dev rustvpn0`. The line `ovpn mode p2p` confirms offload. The obfs4 bridge uses a userspace tunnel. Source builds of the current OpenVPN 3 release use `patch` to apply upstream's `ovpn` compatibility changes.

If CMake reports missing Asio headers or `ASIO_INCLUDE_DIR`, install standalone Asio with `sudo pacman -S --needed asio` on CachyOS or Arch, or `sudo apt install libasio-dev` on Debian or Ubuntu. Rerun `./install.sh` from the same checkout.

Open **Logs** in the tray menu for desktop diagnostics. For service errors use:

```sh
journalctl -b -u rustvpn.service --no-pager
```

WARP uses an unofficial enrollment API that Cloudflare can change. MASQUE uses the usque protocol library linked into the service executable. The RustVPN service starts and supervises its embedded [OpenVPN 3 Core](https://github.com/OpenVPN/openvpn3) backend for Riseup. OpenVPN 3 Core is built under its MPL 2.0 option. OpenVPN installs the IPv4 routes and the service handles IPv6 protection and DNS. The obfs4 client is linked into the service. Cloudflare and Proton WireGuard use Mullvad GotaTun inside the service. The About page shows the bundled GotaTun and usque versions and the embedded OpenVPN 3 Core version. **Check for engine updates** shows the latest upstream releases and copies a command to rebuild a selected engine. Running `./install.sh` checks all three upstreams. Use `./install.sh --update-engine openvpn3`, `gotatun`, or `usque` to update just one, or `./install.sh --pinned` to keep the saved versions.

### Uninstall or reset

Quit the desktop app. From the checkout, run:

```sh
bash uninstall.sh --audit
bash uninstall.sh
```

The uninstaller removes RustVPN’s system service, firewall tables, current account credentials, app profiles and known legacy files. It preserves source checkouts, independently downloaded provider profiles, unrelated VPN profiles, and shared system packages. Customized legacy resolver drop-ins are reported for review.

### Development

```sh
sh build.sh
./build/rustvpn 2>&1 | tee rustvpn-run.log
```

The desktop and service use the same executable in different modes. The desktop runs as your user. Privileged requests go through a local socket with kernel-checked peer credentials.
