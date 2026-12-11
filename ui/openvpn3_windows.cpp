// OpenVPN 3 Core for Riseup on Windows, run by the Mustela VPN service as a
// subprocess of its own executable (mustela-service.exe --openvpn3-client).
//
// The service creates the Wintun adapter "MustelaVPN" and passes the profile on
// standard input, ending with a marker line. The client attaches to the
// adapter, sets its addresses and routes through netsh, and reports the
// gateway as the resolver in core-ready, as the Linux client does. Closing
// standard input asks for a clean disconnect, which removes those routes.
#define OPENVPN_CORE_API_VISIBILITY_HIDDEN
#include <client/ovpncli.cpp>
#include <openvpn/common/stop.hpp>

#include <atomic>
#include <cstdio>
#include <cstdlib>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <string>
#include <string_view>
#include <thread>

namespace {
using namespace openvpn::ClientAPI;
constexpr std::string_view profileEnd = "</mustela-profile>";
std::atomic_bool stopping = false;

// %ProgramData%\MustelaVPN\run\mustela-openvpn, where the service maps /run/mustela-openvpn.
std::filesystem::path runtimeDirectory() {
    std::filesystem::path base = L"C:\\ProgramData";
    if (const wchar_t *value = _wgetenv(L"ProgramData")) {
        const std::filesystem::path candidate(value);
        if (candidate.is_absolute()) base = candidate;
    }
    return base / L"MustelaVPN" / L"run" / L"mustela-openvpn";
}

// Only the service, running as LocalSystem, may use this internal entry.
bool runningAsLocalSystem() {
    HANDLE token = nullptr;
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &token)) return false;
    alignas(TOKEN_USER) unsigned char buffer[256];
    DWORD size = 0;
    const bool read = GetTokenInformation(token, TokenUser, buffer, sizeof buffer, &size);
    CloseHandle(token);
    if (!read) return false;
    unsigned char system[SECURITY_MAX_SID_SIZE];
    DWORD systemSize = sizeof system;
    if (!CreateWellKnownSid(WinLocalSystemSid, nullptr, system, &systemSize)) return false;
    return EqualSid(reinterpret_cast<TOKEN_USER *>(buffer)->User.Sid, system);
}

class Client final : public OpenVPNClient {
    std::vector<std::string> dnsServers;
    openvpn::Stop &shutdown;
    const std::filesystem::path readyPath;
    const std::filesystem::path pendingPath;

public:
    Client(openvpn::Stop &signal, const std::filesystem::path &directory)
        : shutdown(signal), readyPath(directory / L"core-ready"), pendingPath(directory / L"core-ready.tmp") {}
    ~Client() override { std::error_code ignored; std::filesystem::remove(readyPath, ignored); }
    bool pause_on_connection_timeout() override { return false; }
    openvpn::Stop *get_async_stop() override { return &shutdown; }
    void acc_event(const AppCustomControlMessageEvent &) override {}
    void external_pki_cert_request(ExternalPKICertRequest &request) override { request.error = true; }
    void external_pki_sign_request(ExternalPKISignRequest &request) override { request.error = true; }

    void event(const openvpn::ClientAPI::Event &event) override {
        std::cerr << "OpenVPN 3 " << event.name << ": " << event.info << '\n';
        if (event.name == "CONNECTED") {
            const auto session = connection_info();
            std::ofstream ready(pendingPath, std::ios::trunc);
            ready << "remote " << session.serverIp << '\n';
            // The service ignores pushed DNS options and uses Riseup's
            // gateway, which is the resolver it advertises.
            if (!session.gw4.empty()) ready << session.gw4 << '\n';
            ready.close();
            std::error_code error;
            if (!ready) shutdown.stop();
            else std::filesystem::rename(pendingPath, readyPath, error);
            if (error) shutdown.stop();
        }
        if (event.name == "DISCONNECTED" || event.fatal) {
            std::error_code ignored;
            std::filesystem::remove(readyPath, ignored);
        }
    }

    void log(const LogInfo &info) override { std::cerr << "OpenVPN 3: " << info.text << '\n'; }
};
}

int mustelaOpenVpn3Client() {
    if (!runningAsLocalSystem()) return 1;
    try {
        Config config;
        bool ended = false;
        for (std::string line; std::getline(std::cin, line);) {
            if (!line.empty() && line.back() == '\r') line.pop_back();
            if (line == profileEnd) { ended = true; break; }
            config.content += line + '\n';
            if (config.content.size() > 65536) return 1;
        }
        if (!ended || config.content.empty()) return 1;
        config.guiVersion = "Mustela VPN";
        config.connTimeout = 30;
        config.wintun = true;
        config.dco = false;
        config.compressionMode = "no";
        config.googleDnsFallback = false;
        // Static: the stdin reader below may outlive this scope.
        static openvpn::Stop shutdown;
        Client client(shutdown, runtimeDirectory());
        const auto evaluation = client.eval_config(config);
        if (evaluation.error || !evaluation.autologin) {
            std::cerr << "OpenVPN 3 profile rejected: " << evaluation.message << '\n';
            return 1;
        }
        // Standard input reaches end of file when the service disconnects or exits.
        std::thread([] {
            for (std::string ignored; std::getline(std::cin, ignored);) {}
            stopping = true;
            shutdown.stop();
        }).detach();
        const auto result = client.connect();
        if (result.error && !stopping)
            std::cerr << "OpenVPN 3 connection failed: " << result.status << ' ' << result.message << '\n';
        std::error_code ignored;
        std::filesystem::remove(runtimeDirectory() / L"core-ready", ignored);
        std::cerr.flush();
        // Leave without waiting for the detached reader.
        std::_Exit(result.error && !stopping ? 1 : 0);
    } catch (const std::exception &error) {
        std::cerr << "OpenVPN 3: " << error.what() << '\n';
        return 1;
    }
}
