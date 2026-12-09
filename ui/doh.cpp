#include <curl/curl.h>
#include <sys/socket.h>
#include <cstdint>
#include <algorithm>
#include <cstdio>
#include <cstring>
#include <exception>
#include <mutex>
#include <memory>
#include <stdexcept>
#include <vector>

thread_local const char *rustvpnDnsInterface=nullptr;
thread_local uint64_t rustvpnDnsGeneration=0;
thread_local bool rustvpnDnsIPv6=false;
extern "C" void rustvpn_dns_scope(const char *device, uint64_t generation, int ipv6) noexcept {
    rustvpnDnsIPv6=ipv6!=0;
    rustvpnDnsInterface=device;
    rustvpnDnsGeneration=generation;
}

bool rustvpnDualStackDns() noexcept {
    return rustvpnDnsIPv6;
}
namespace {
std::once_flag curlOnce;
void initialize() {
    std::call_once(curlOnce, [] {
        if (curl_global_init(CURL_GLOBAL_DEFAULT) != CURLE_OK)
            throw std::runtime_error("Could not initialize libcurl");
    });
}
struct Connection {
    int mode;
    uint64_t generation;
    const char *url;
    CURL *easy = nullptr;
    curl_slist *headers = nullptr, *addresses = nullptr, *alternate = nullptr;
    bool alternateFirst = false;
    explicit Connection(int selection) : mode(selection), generation(rustvpnDnsGeneration),
        url(selection >= 4 ? "https://dns.adguard-dns.com/dns-query" : "https://dns.quad9.net/dns-query") {
        initialize();
        easy = curl_easy_init();
        headers = curl_slist_append(headers, "Content-Type: application/dns-message");
        headers = curl_slist_append(headers, "Accept: application/dns-message");
        addresses = curl_slist_append(nullptr, rustvpnDualStackDns() ?
            (selection >= 4 ? "dns.adguard-dns.com:443:[2a10:50c0::ad1:ff],[2a10:50c0::ad2:ff],94.140.14.14,94.140.15.15" :
             "dns.quad9.net:443:[2620:fe::fe],[2620:fe::9],9.9.9.9,149.112.112.112") : selection >= 4 ? "dns.adguard-dns.com:443:94.140.14.14,94.140.15.15" : "dns.quad9.net:443:9.9.9.9,149.112.112.112");
        alternate = curl_slist_append(nullptr, selection >= 4 ?
            "dns.adguard-dns.com:443:94.140.15.15" : "dns.quad9.net:443:149.112.112.112");
        if (!easy || !headers || !addresses || !alternate) throw std::runtime_error("Could not allocate DoH connection");
    }
    ~Connection() {
        if (easy) curl_easy_cleanup(easy);
        curl_slist_free_all(headers);
        curl_slist_free_all(addresses);
        curl_slist_free_all(alternate);
    }
};
int bind_tunnel(void *data, curl_socket_t socket, curlsocktype) {
    auto *device = static_cast<const char *>(data);
    return setsockopt(socket,SOL_SOCKET,SO_BINDTODEVICE,device,std::strlen(device)+1)==0 ?
        CURL_SOCKOPT_OK : CURL_SOCKOPT_ERROR;
}
size_t receive(char *data, size_t size, size_t count, void *context) noexcept {
    auto *output = static_cast<std::vector<unsigned char> *>(context);
    if (size && count > 65535 / size) return 0;
    const size_t bytes = size * count;
    if (bytes > 65535 - output->size()) return 0;
    try { output->insert(output->end(), data, data + bytes); }
    catch (...) { return 0; }
    return bytes;
}
void report(char *error, size_t capacity, const char *message) noexcept {
    if (error && capacity) std::snprintf(error, capacity, "%s", message);
}
constexpr bool retryableDns(unsigned char flags) noexcept {
    const auto rcode = flags & 15;
    return rcode == 2 || rcode == 5; // SERVFAIL or REFUSED
}
static_assert(retryableDns(0x85) && retryableDns(0x82) && !retryableDns(0x83));
}
extern "C" int rustvpn_doh_available() noexcept {
    try {
        initialize();
        const auto *v = curl_version_info(CURLVERSION_NOW);
        return v && (v->features & CURL_VERSION_HTTP3) ? 1 : 0;
    } catch (...) { return 0; }
}
extern "C" int rustvpn_doh_query(const unsigned char *query, size_t length, int selection,
                                unsigned char *answer, size_t *capacity, int *version,
                                char *error, size_t errorCapacity) noexcept {
    try {
        if (!query || length < 12 || length > 4096 || !answer || !capacity || !version)
            throw std::runtime_error("Invalid DNS request buffer");
        if (selection < 0 || selection > 6 || selection % 4 == 3 || selection % 4 == 1) throw std::runtime_error("Invalid DNS mode");
        const int protocol=selection % 4;
        if (protocol != 2 && !rustvpn_doh_available())
            throw std::runtime_error("The system libcurl lacks HTTP/3 support. An HTTP/3-enabled libcurl is required.");
        // One handle per bounded worker thread, retaining TLS/QUIC connections.
        thread_local std::unique_ptr<Connection> connection;
        if (!connection || connection->mode != selection || connection->generation != rustvpnDnsGeneration)
            connection = std::make_unique<Connection>(selection);
        auto *curl = connection->easy;
        curl_easy_reset(curl); // Keeps the handle's connection cache.
        std::vector<unsigned char> request(query, query + length);
        request[0] = request[1] = 0; // RFC 8484 recommends a zero DNS ID for DoH.
        std::vector<unsigned char> body;
        char curlError[CURL_ERROR_SIZE] = {};
        auto set = [curl](CURLoption option, auto value) {
            const auto code = curl_easy_setopt(curl, option, value);
            if (code != CURLE_OK) throw std::runtime_error(curl_easy_strerror(code));
        };
        if (const char *device=rustvpnDnsInterface) {
            set(CURLOPT_SOCKOPTFUNCTION, bind_tunnel);
            set(CURLOPT_SOCKOPTDATA, device);
        }
        set(CURLOPT_URL, connection->url);
        set(CURLOPT_RESOLVE, connection->alternateFirst ? connection->alternate : connection->addresses);
        set(CURLOPT_IPRESOLVE, static_cast<long>(rustvpnDualStackDns() ? CURL_IPRESOLVE_WHATEVER : CURL_IPRESOLVE_V4));
        set(CURLOPT_HTTP_VERSION, static_cast<long>(protocol == 2 ? CURL_HTTP_VERSION_2TLS : CURL_HTTP_VERSION_3ONLY));
        set(CURLOPT_PROXY, "");
        set(CURLOPT_FOLLOWLOCATION, 0L);
        set(CURLOPT_SSL_VERIFYPEER, 1L);
        set(CURLOPT_SSL_VERIFYHOST, 2L);
        set(CURLOPT_SSLVERSION, static_cast<long>(CURL_SSLVERSION_TLSv1_2));
        set(CURLOPT_NOSIGNAL, 1L);
        set(CURLOPT_CONNECTTIMEOUT_MS, 1800L);
        set(CURLOPT_TIMEOUT_MS, 2400L);
        set(CURLOPT_HTTPHEADER, connection->headers);
        set(CURLOPT_POST, 1L);
        set(CURLOPT_POSTFIELDS, reinterpret_cast<const char *>(request.data()));
        set(CURLOPT_POSTFIELDSIZE, static_cast<long>(length));
        set(CURLOPT_WRITEFUNCTION, receive);
        set(CURLOPT_WRITEDATA, &body);
        set(CURLOPT_ERRORBUFFER, curlError);
        const auto responseError = [&]() -> const char * {
            long status = 0, httpVersion = 0;
            char *contentType = nullptr;
            curl_easy_getinfo(curl, CURLINFO_RESPONSE_CODE, &status);
            curl_easy_getinfo(curl, CURLINFO_HTTP_VERSION, &httpVersion);
            curl_easy_getinfo(curl, CURLINFO_CONTENT_TYPE, &contentType);
            if (status != 200 || !contentType || std::strncmp(contentType, "application/dns-message", 23))
                return "Resolver did not return a successful DNS message";
            if (httpVersion != (protocol == 2 ? CURL_HTTP_VERSION_2_0 : CURL_HTTP_VERSION_3))
                return "The upstream did not negotiate an allowed HTTP version";
            if (body.size() < 12 || body.size() > *capacity || body[0] || body[1] || !(body[2] & 0x80))
                return "Resolver returned an invalid DNS response";
            return nullptr;
        };
        auto code = curl_easy_perform(curl);
        auto failure = code == CURLE_OK ? responseError() : nullptr;
        const bool refused = code == CURLE_OK && !failure && retryableDns(body[3]);
        if (refused || code == CURLE_OPERATION_TIMEDOUT || code == CURLE_COULDNT_CONNECT ||
            code == CURLE_QUIC_CONNECT_ERROR || code == CURLE_HTTP3 || code == CURLE_HTTP2_STREAM) {
            auto original = refused ? std::move(body) : std::vector<unsigned char>{};
            connection->alternateFirst = !connection->alternateFirst;
            set(CURLOPT_RESOLVE, connection->alternateFirst ? connection->alternate : connection->addresses);
            set(CURLOPT_FRESH_CONNECT, 1L);
            body.clear();
            curlError[0] = 0;
            code = curl_easy_perform(curl);
            failure = code == CURLE_OK ? responseError() : nullptr;
            if (!original.empty() && (code != CURLE_OK || failure)) {
                connection->alternateFirst = !connection->alternateFirst;
                body = std::move(original);
                code = CURLE_OK;
                failure = nullptr;
            }
        }
        if (code != CURLE_OK) throw std::runtime_error(curlError[0] ? curlError : curl_easy_strerror(code));
        if (failure) throw std::runtime_error(failure);
        body[0] = query[0];
        body[1] = query[1];
        std::copy(body.begin(), body.end(), answer);
        *capacity = body.size();
        *version = protocol == 2 ? 2 : 3;
        return 0;
    } catch (const std::exception &e) { report(error, errorCapacity, e.what()); }
    catch (...) { report(error, errorCapacity, "Unexpected DoH transport error"); }
    return 1;
}
