# RustVPN 0.8.7

A compact Linux VPN and encrypted-DNS app: Qt Widgets, a Rust controller and the
system OpenVPN and WireGuard backends. Run as your regular user; there is no self-installer
or root GUI mode.

## Interface

The window is fixed at **560 × 482 logical pixels**, with normal high-DPI scaling.
It follows the desktop palette and general font, with keyboard-accessible controls and small
procedurally drawn vector icons. No image pack, SVG runtime, web view or
continuous decorative animation is required. The UI is native Qt Widgets (C++),
with a Rust backend and a shared Qt stylesheet at `ui/style.qss`. It is not Qt Quick/QML or HTML.
The main containers and tab pages are transparent to their parent, avoiding a
second solid canvas inside the Plasma window. Menus and combo boxes use the
platform style rather than hardcoded control backgrounds.

- **Connection:** one power control and confirmed VPN status. The subtitle
  shows the selected VPN and DNS provider. Hover over it for the active resolver.
  Connected requires tunnel activation and confirmation that the DNS settings were applied.
- **VPN:** Riseup, Cloudflare and Proton VPN cards with connection settings.
  Riseup defaults to OpenVPN UDP and also offers TCP for networks that block UDP.
  Cloudflare and Proton use the endpoint and credentials from their respective WireGuard profiles.
- **DNS:** VPN Default, Quad9, or AdGuard DNS. The two encrypted
  providers expose DoH3 and DoQ with an optional encrypted HTTP/2 fallback.
  RustVPN applies the selected encrypted provider automatically when its VPN is
  connected. VPN Default hides the encrypted DNS controls.
- **Logs:** open logs from the error banner or tray menu.

Refresh, IP/latency checks, setup descriptions, extra DNS start/stop/test buttons
and their unused controller actions have been removed. Status refreshes
in the background and immediately after a change.

## Build and run

Required: Rust/Cargo 1.70+, CMake 3.20+, C++17 compiler, pkg-config, Qt 6.4+
Widgets development files, libcurl 7.88+ development files.
libnm 1.40+, GLib/GIO and GObject development files are also required.
OpenSSL 3 development files are required. DoQ needs OpenSSL 3.2 or newer with
QUIC enabled. An HTTP/3-enabled libcurl is required for DoH3. There are no
external Rust crates.

On Arch/CachyOS the build packages are `base-devel rust cmake qt6-base curl
pkgconf libnm glib2-devel openssl`. Riseup also requires `networkmanager networkmanager-openvpn openvpn
iputils nftables`. Riseup's IPv6 protection does not require enabling `nftables.service`.
RustVPN's encrypted DNS selection requires a running `systemd-resolved`, resolvectl
and an OS resolver configured to use resolved. Proton requires a downloaded
WireGuard .conf file. Installing missing system dependencies
may need administrator access; the app does not install them.

Extract the source, enter `rustvpn` if not already there, and run:

```fish
sh build.sh
and ./build/rustvpn 2>&1 | tee rustvpn-run.log
```

Quit the old GUI before rebuilding. The system service uses its installed copy
of the executable. `--tray` launches hidden when a system
tray is available. Closing hides the window; Quit leaves active backends running.

The normal build produces one dynamically linked Linux executable.

Run `./install.sh` as your desktop user to build and install the application and menu entry. The GUI requests authorization for the system service when needed.

## Connection settings

**Start at login** adds a desktop autostart entry and launches RustVPN in the
tray. **Auto-connect** connects to the selected, configured VPN when RustVPN
starts. Enable both to connect at desktop login. Moving the executable requires
recreating the autostart entry with the toggle.

**Kill switch** requires nftables and a one-time administrator authorization
to let your account control the firewall through the RustVPN service. RustVPN
prepares provider credentials and endpoints, then installs the firewall rules
before NetworkManager activates the tunnel. The firewall permits loopback,
the selected tunnel, VPN endpoint traffic and basic network configuration
traffic. Other IPv4 and IPv6 output and forwarding are blocked. Hostname-based WireGuard endpoints are resolved before activation. RustVPN pins the same address in the temporary profile and firewall and caches it for protected retries.

If a tunnel drops or activation fails after the firewall has been armed, traffic
stays blocked. Disconnect through RustVPN or switch off the kill switch from
the Connection tab to release it. A fresh Riseup connection may need access
to fetch provider data after a drop. The rules are runtime-only and the
auto-connect option operates at desktop login.

## Toggle responsiveness and correctness

The UI never equates a successful activation request with a connected VPN.
It reads actual NetworkManager state and the current system IPv4 route. **Connecting** persists until the
backend reports connected; deactivation is tracked separately. Status is checked
about every 250 ms while transitioning, 5 seconds while visible and idle, and
30 seconds while hidden and idle. Read-only polling does not disable controls.
Requests and status reads run off the GUI thread, with independent backend
status reads in parallel. Mutations are serialized and old responses are discarded.
If WARP times out on its initial egress check, RustVPN removes the temporary
profile and makes one fresh activation in the same Connect request. WARP still
requires a successful egress check before showing Connected.

Riseup metadata is cached in memory for five minutes. The ICMP ordering is reused
for two minutes, scoped to region, metadata and a route/interface/ARP fingerprint.
Certificate validation is reused for at most five minutes while the credential
file inode, size, modification time and mode stay unchanged. The server CA is
refetched when missing, invalid, near expiry or more than a day old. Client
credentials are renewed with fewer than seven days left. Restarting the app clears
these in-memory caches. This avoids repeated HTTPS downloads, ICMP probes and
OpenSSL subprocesses on quick reconnects. Cold gateway preparation and credential checks run concurrently.
Cold starts, changed networks, TLS
handshakes and authorization still take real time; no speedup figure is claimed.

DNS settings are editable while disconnected. With VPN Default, NetworkManager
applies DNS as part of tunnel activation. For Quad9 and AdGuard, the profile
includes the selected DNS mode before activation. The system service can verify
and apply it as soon as the tunnel route is ready, while app-side VPN checks
run independently. Connect waits for both the tunnel and the requested DNS.
On disconnect, the system service restores the previous resolver configuration
and RustVPN removes its temporary WireGuard profile.


## VPN behavior

Riseup creates a fresh in-memory NetworkManager profile named `RustVPN Riseup`,
restricted to the current account, with its own UUID and `tunriseup` interface.
It does not reuse an existing user VPN profile or depend on a specific username,
network name or DNS/filter configuration. The temporary profile is not saved
across NetworkManager restarts/reboots and requires an active login session.
Known existing NetworkManager VPN/WireGuard and WARP conflicts are checked before
activation. Unrelated tunnel managers and simultaneous external changes are not
comprehensively detected.

Gateway candidates come from the verified HTTPS provider API. Auto selection
uses two-sample ICMP latency ordering, with explicit regions available. ICMP is
only an approximate ranking, not a throughput benchmark; candidate servers see
your current public IP during probes. OpenVPN supports UDP and TCP, modern AEAD ciphers,
no compression and verified provider server certificates. DCO is automatic when
the installed plugin/OpenVPN/kernel support it and have the required capabilities.
The live offload badge is based on the tunnel interface, not just build support.
Using NetworkManager does not require a slower packet engine. The app does not
modify service capability policies.

Riseup's client and server CAs differ. Client credentials are checked for expiry,
key validity and key matching, not incorrectly checked against the server CA.
They are downloaded through verified HTTPS. OpenVPN still authenticates remote
servers using the provider CA and `remote-cert-tls=server`. TLS 1.2 is the minimum.

A private IPv6 tunnel address or route does not establish IPv6 internet access.
IPv6 egress depends on the provider and the routes in the profile. RustVPN
does not disable IPv6 on physical interfaces. Disabling IPv6 on just the VPN
profile could leave a physical IPv6 route available. Host-wide blocking
requires authorization for the system network or firewall changes.

For Cloudflare, select WARP and press Connect. With no saved profile, RustVPN
asks you to accept Cloudflare's terms and generates a WireGuard key locally.
Enrollment uses Cloudflare's undocumented API, as documented by
[wgcf](https://github.com/ViRb3/wgcf). RustVPN uses the system curl/OpenSSL TLS
stack, which produces a different ClientHello from wgcf's Android-specific
one. If Cloudflare rejects enrollment, an exported WARP profile can still be
imported from the power button's context menu while disconnected. Saved profiles
are reused and only the public key is sent during registration.

Cloudflare controls the endpoint. The session is confirmed by a Cloudflare HTTPS
trace through the WireGuard interface. MASQUE is unavailable in this build.
[usque](https://github.com/Diniboy1123/usque) and
[usque-rs](https://github.com/Diniboy1123/usque-rs) implement the transport.
A Cloudflare MASQUE backend needs separate device enrollment, a privileged TUN
interface, and route management that keeps the QUIC endpoint reachable outside
the tunnel. A system service such as NetworkManager could create an owned TUN
device and manage the routes after desktop authorization. The current
NetworkManager lifecycle covers OpenVPN and WireGuard.

WireGuard renews its session keys as part of the protocol. The stored WARP
profile does not need scheduled renewal like a Riseup OpenVPN certificate.
Replace the profile if the device enrollment, keys or endpoint change.

### Proton VPN

Download a Linux WireGuard configuration from your [Proton account](https://account.protonvpn.com/)
under Downloads → WireGuard configuration. Free and paid accounts can create
profiles. In RustVPN, select **Proton VPN** in the **VPN** tab and use
**Import profile…**. RustVPN stores the profile privately. Press Connect
when ready. To change servers, generate and download another profile, then use
**Replace profile…** while disconnected. See the
[Proton WireGuard configuration guide](https://protonvpn.com/support/wireguard-configurations).

RustVPN verifies HTTPS egress on the WireGuard interface before marking the
connection active. Proton server identity comes from the peer key in the
configuration downloaded from Proton. Proton account enrollment and server
discovery happen on the account website.

Riseup connections use direct OpenVPN over UDP or TCP. Bridge support requires
an additional transport and routing integration. The bridge control and external
client launcher have been removed.

## DNS and permissions

Quad9 and AdGuard use fixed IPv4 addresses and hostname-verified encryption.
DoH3 uses UDP 443 and DoQ uses UDP 853. Enable Fallbacks retries a failed
preferred transport over HTTP/2 on TCP 443 with the same provider. AdGuard's
default service filters ads
and trackers, while Quad9 filters known malicious domains.

VPN Default is selected by default. NetworkManager uses the VPN's pushed or
imported DNS settings. RustVPN does not probe or verify DNS in this mode.

Riseup uses IPv4 for the tunnel and its DNS configuration. Before activating
the tunnel, RustVPN asks its system service to temporarily block non-loopback
IPv6 traffic through nftables. The service removes its table on disconnect or
graceful shutdown. Cloudflare and Proton retain IPv6 support. Existing IPv6
addresses and routes can still appear while the block is active.

Riseup, Quad9 and AdGuard use the single RustVPN system service. One administrator
approval installs or updates it. No sudo authorization rule or separate DNS
worker unit is installed. Upgrade also removes the old RustVPN worker unit.

The service recognizes the DNS mode in the name of an active RustVPN VPN
profile, checks the tunnel route, and handles DNS forwarding in its own
process. Its local listener is `127.0.0.2:5053` and upstream sockets are bound
to the VPN interface. The service confirms upstream transport before it adds
its temporary resolver configuration. It restores the previous DNS setup on
disconnect or graceful shutdown. The service needs systemd 252 or newer and
logs to `journalctl -u rustvpn-dns.service`.

If you installed 0.8.0's DNS integration, its old sudo rule still needs to be
removed manually. See the earlier release notes for its exact path.

Competing per-link default DNS domains are reported before selection. Applications
with their own DNS and split-DNS domains may use other resolvers. This is not a
DNS firewall or kill switch. DNS traffic follows current system routes, including
the ordinary network when the VPN is disconnected.

## Files and logs

- Credentials/UUID/binding: `$XDG_DATA_HOME/rustvpn`, normally
  `~/.local/share/rustvpn`, with user-only files/directories.
- User DNS unit: `$XDG_CONFIG_HOME/systemd/user/rustvpn-dns-user.service`.
- Aggregate worker telemetry: `$XDG_RUNTIME_DIR/rustvpn-dns-user`.
- GUI preferences: `~/.config/RustVPN/RustVPN.conf`.
- App log: `$XDG_STATE_HOME/rustvpn/app.log`, normally
  `~/.local/state/rustvpn/app.log`; about 1 MiB plus one rotated log.

Requests, errors, Qt warnings and connection-state changes are logged automatically
and written to terminal stderr. Successful polling is omitted. Credential bodies,
private keys and VPN configuration command arguments are not logged; PEM text is
redacted. Errors may contain account paths and network addresses.

```fish
tail -n 100 ~/.local/state/rustvpn/app.log
journalctl --user -u rustvpn-dns-user.service -n 50 --no-pager
journalctl -b -u NetworkManager --no-pager | tail -n 80
```

An older root-managed VPN service is detected and gets a contextual
Stop previous VPN control. Older installed integration is not silently deleted.
Older DNS service units or persistent prototype overrides can still affect the
configuration restored after the new app stops; remove only the old integration
separately. Existing filters, WARP registration, VPN profiles and unrelated timers
are retained.

## Upgrade from earlier releases

The app is now named RustVPN, including its executable, desktop entry, internal
symbols and all newly created state/service names. Existing data is
imported into `~/.local/share/rustvpn` on first use when that directory is absent.
GUI preferences and existing diagnostic logs are imported too. The cached VPN
UUID is retained, and its app-owned connection label is renamed without stopping
the active connection. An existing destination is never overwritten or merged.

Quit the previous GUI before launching the renamed build. A compatibility lock
prevents the old and new GUIs from controlling the same connection concurrently.
On startup, RustVPN stops old user DNS workers. Their runtime overrides, if any,
clear on reboot. The new DNS
choice defaults to Quad9 if the prior preference was System DNS.

## Validation

`sh build.sh` runs Rust tests before building. They cover provider validation,
credential/key checks with temporary OpenSSL roots, private permission syntax,
connection conflicts, transitional states, cache invalidation, DNS framing and
user-service settings. Native smoke tests cover the DoH transport and private logging.
The DoQ transport was also exercised against a local QUIC server using OpenSSL 3.5.
Live Cloudflare enrollment and public DoQ egress were unavailable in the build environment.
The offscreen GUI smoke test visits every tab, with and without an error banner,
and checks child bounds within the fixed window. It does not connect to services.

```fish
QT_QPA_PLATFORM=offscreen ./build/rustvpn --smoke-test
cmake --build build --target doh-native-smoke diagnostics-smoke
ctest --test-dir build --output-on-failure
```

The native C++ transport and logger compile with strict warnings and their
offline tests pass in this workspace. Rust/Cargo, Qt development files and CMake
and libnm development files are unavailable here, so the full 0.8.3 build, rendered GUI/layout smoke test,
VPN, authorization and system DNS switching have not been run here. The previous
0.5.0 release was shown running with kernel offload and Quad9 in the reporting
user's screenshot; that does not validate this upgrade's rendering or migration. This is
an unaudited source prototype for local testing; live speed/latency is unmeasured.

Disconnect before uninstalling. Disable and stop `rustvpn-dns.service` with
systemctl, then remove the installed router unit and
`rustvpn-service` executable. Stopping the service clears its runtime DNS override.

The Proton VPN mark comes from the [official Proton VPN Linux app](https://github.com/ProtonVPN/proton-vpn-gtk-app/blob/stable/proton/vpn/app/gtk/assets/icons/proton-vpn-logo.svg).

Provider references: [RiseupVPN](https://riseup.net/en/vpn),
[WARP Linux protocols](https://developers.cloudflare.com/warp-client/get-started/linux/),
[WARP network](https://developers.cloudflare.com/warp-client/warp-modes/).
Technical references: [nmcli](https://networkmanager.dev/docs/api/latest/nmcli.html),
[resolved](https://www.freedesktop.org/software/systemd/man/latest/resolved.conf.html),
[Quad9](https://quad9.net/news/blog/quad9-enables-dns-over-http-3-and-dns-over-quic/),
[OpenVPN DCO](https://github.com/OpenVPN/openvpn/blob/master/README.dco.md).

MIT-licensed project code. System dependencies and providers retain their terms.


Brand icon sources include the [RiseupVPN package icon](https://github.com/ljmf00-aur/riseup-vpn/blob/master/riseup-vpn.png),
the [Cloudflare logo](https://github.com/cloudflare/cloudflare-docs/blob/production/public/logo.svg),
the [Quad9 favicon](https://github.com/Quad9DNS/documentation/blob/main/docs/images/favicon.svg),
and the [AdGuard brand shield](https://github.com/simple-icons/simple-icons/blob/develop/icons/adguard.svg).
The four images are bundled as 64 px indexed PNGs for 32 px on-screen use.
Brand marks belong to their respective owners.
