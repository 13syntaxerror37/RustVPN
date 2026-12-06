// RFC 9250 DNS over dedicated QUIC connections, using the system OpenSSL.
#include <openssl/ssl.h>
#include <cstddef>

#if OPENSSL_VERSION_NUMBER >= 0x30200000L && !defined(OPENSSL_NO_QUIC)
#include <arpa/inet.h>
#include <poll.h>
#include <sys/socket.h>
#include <unistd.h>
#include <algorithm>
#include <array>
#include <chrono>
#include <cstdint>
#include <cstring>
#include <memory>
#include <vector>

extern bool rustvpnDualStackDns() noexcept;
extern thread_local const char *rustvpnDnsInterface;
extern thread_local uint64_t rustvpnDnsGeneration;
namespace {
using Clock = std::chrono::steady_clock;
using Deadline = Clock::time_point;
using Ssl = std::unique_ptr<SSL, decltype(&SSL_free)>;

struct Connection {
    std::unique_ptr<SSL_CTX, decltype(&SSL_CTX_free)> context{nullptr, SSL_CTX_free};
    Ssl ssl{nullptr, SSL_free};
    int socket = -1;
    ~Connection() { reset(); }
    void reset() {
        ssl.reset();
        if (socket >= 0) close(socket);
        socket = -1;
    }
    bool retry(SSL *target, int result, Deadline deadline) const {
        const int error = SSL_get_error(target, result);
        if (error != SSL_ERROR_WANT_READ && error != SSL_ERROR_WANT_WRITE) return false;
        if (Clock::now() >= deadline) return false;
        pollfd fd{socket, POLLIN, 0};
        if (poll(&fd, 1, 15) < 0) return false;
        return SSL_handle_events(ssl.get()) == 1 && Clock::now() < deadline;
    }
    bool connect(const char *host, const char *ip, Deadline deadline, unsigned short port=853) {
        if (!context) {
            context.reset(SSL_CTX_new(OSSL_QUIC_client_method()));
            if (!context || SSL_CTX_set_default_verify_paths(context.get()) != 1) {
                context.reset();
                return false;
            }
            SSL_CTX_set_verify(context.get(), SSL_VERIFY_PEER, nullptr);
        }
        ssl.reset(SSL_new(context.get()));
        if (!ssl) return false;
        const int family = std::strchr(ip, ':') ? AF_INET6 : AF_INET;
        socket = ::socket(family, SOCK_DGRAM | SOCK_NONBLOCK | SOCK_CLOEXEC, 0);
        if (socket < 0) return false;
        if (const char *device=rustvpnDnsInterface) {
            if (setsockopt(socket,SOL_SOCKET,SO_BINDTODEVICE,device,std::strlen(device)+1)!=0) return false;
        }
        BIO *bio = BIO_new_dgram(socket, BIO_NOCLOSE);
        if (!bio) return false;
        SSL_set_bio(ssl.get(), bio, bio);
        std::unique_ptr<BIO_ADDR, decltype(&BIO_ADDR_free)> peer(BIO_ADDR_new(), BIO_ADDR_free);
        std::array<unsigned char,16> address{};
        constexpr unsigned char alpn[] = {3,'d','o','q'};
        if (!peer || inet_pton(family, ip, address.data()) != 1 ||
            BIO_ADDR_rawmake(peer.get(), family, address.data(), family==AF_INET6 ? 16 : 4, htons(port)) != 1 ||
            SSL_set1_initial_peer_addr(ssl.get(), peer.get()) != 1 ||
            SSL_set_tlsext_host_name(ssl.get(), host) != 1 ||
            X509_VERIFY_PARAM_set1_host(SSL_get0_param(ssl.get()), host, 0) != 1 ||
            SSL_set_alpn_protos(ssl.get(), alpn, sizeof(alpn)) != 0 ||
            SSL_set_default_stream_mode(ssl.get(), SSL_DEFAULT_STREAM_MODE_NONE) != 1 ||
            SSL_set_incoming_stream_policy(ssl.get(), SSL_INCOMING_STREAM_POLICY_REJECT, 0) != 1 ||
            SSL_set_blocking_mode(ssl.get(), 0) != 1) return false;
        int result;
        while ((result = SSL_connect(ssl.get())) != 1) {
            if (!retry(ssl.get(), result, deadline)) return false;
        }
        const unsigned char *selected = nullptr;
        unsigned length = 0;
        SSL_get0_alpn_selected(ssl.get(), &selected, &length);
        return length == 3 && std::equal(selected, selected + length, alpn + 1);
    }
    bool read(SSL *stream, unsigned char *buffer, size_t length, Deadline deadline) const {
        while (length && Clock::now() < deadline) {
            size_t count = 0;
            const int result = SSL_read_ex(stream, buffer, length, &count);
            if (result == 1 && count) {
                buffer += count;
                length -= count;
            } else if (!retry(stream, result, deadline)) { return false; }
        }
        return length == 0;
    }
    bool query(const unsigned char *query, size_t size, unsigned char *answer, size_t *capacity, Deadline deadline) const {
        Ssl stream(SSL_new_stream(ssl.get(), SSL_STREAM_FLAG_NO_BLOCK), SSL_free);
        if (!stream) return false;
        std::vector<unsigned char> frame(size + 2);
        frame[0] = static_cast<unsigned char>(size >> 8);
        frame[1] = static_cast<unsigned char>(size);
        std::copy(query + 2, query + size, frame.begin() + 4); // Leave the DNS ID zero.
        size_t written = 0;
        int result;
        while ((result = SSL_write_ex(stream.get(), frame.data(), frame.size(), &written)) != 1) {
            if (!retry(stream.get(), result, deadline)) return false;
        }
        if (written != frame.size() || SSL_stream_conclude(stream.get(), 0) != 1) return false;
        std::array<unsigned char,2> header{};
        if (!read(stream.get(), header.data(), header.size(), deadline)) return false;
        const size_t answerSize = (static_cast<size_t>(header[0]) << 8) | header[1];
        if (answerSize < 12 || answerSize > *capacity || !read(stream.get(), answer, answerSize, deadline) ||
            answer[0] || answer[1] || !(answer[2] & 0x80)) return false;
        unsigned char extra = 0;
        for (;;) {
            size_t count = 0;
            result = SSL_read_ex(stream.get(), &extra, 1, &count);
            if (result == 1) return false;
            if (SSL_get_error(stream.get(), result) == SSL_ERROR_ZERO_RETURN) break;
            if (!retry(stream.get(), result, deadline)) return false;
        }
        answer[0] = query[0];
        answer[1] = query[1];
        *capacity = answerSize;
        return true;
    }
};
}
extern "C" int rustvpn_doq_query(const unsigned char *query, size_t size, int provider,
                                  unsigned char *answer, size_t *capacity) noexcept {
    try {
        if (!query || size < 12 || size > 4096 || !answer || !capacity || provider < 0 || provider > 1) return 1;
        const char *host = provider ? "dns.adguard-dns.com" : "dns.quad9.net";
        const std::array<const char *, 4> ips = provider ?
            std::array<const char *, 4>{"2a10:50c0::ad1:ff","94.140.14.14","2a10:50c0::ad2:ff","94.140.15.15"} :
            std::array<const char *, 4>{"2620:fe::fe","9.9.9.9","2620:fe::9","149.112.112.112"};
        thread_local Connection connections[2];
        thread_local uint64_t generation=0;
        if (generation!=rustvpnDnsGeneration) {
            for (auto &connection : connections) connection.reset();
            generation=rustvpnDnsGeneration;
        }
        auto &connection = connections[provider];
        if (connection.ssl) {
            if (connection.query(query, size, answer, capacity, Clock::now() + std::chrono::milliseconds(650))) return 0;
            connection.reset();
        }
        for (const auto *ip : ips) {
            if (std::strchr(ip, ':') && !rustvpnDualStackDns()) continue;
            const auto deadline = Clock::now() + std::chrono::milliseconds(750);
            if (connection.connect(host, ip, deadline) && connection.query(query, size, answer, capacity, deadline)) return 0;
            connection.reset();
        }
    } catch (...) {}
    return 1;
}
extern "C" int rustvpn_doq_available() noexcept { return 1; }
#else
extern "C" int rustvpn_doq_query(const unsigned char *, size_t, int, unsigned char *, size_t *) noexcept { return 1; }
extern "C" int rustvpn_doq_available() noexcept { return 0; }
#endif
