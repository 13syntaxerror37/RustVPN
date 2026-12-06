#include <cstddef>
#include <cstring>
#include <iostream>
extern "C" int rustvpn_doh_available() noexcept;
extern "C" int rustvpn_doh_query(const unsigned char *, size_t, int, unsigned char *,
                                size_t *, int *, char *, size_t) noexcept;
int main() {
    const int available = rustvpn_doh_available();
    if (available != 0 && available != 1) return 1;
    unsigned char response[64] = {};
    size_t length = sizeof(response);
    int version = 0;
    char error[32] = {};
    // Invalid requests must fail without making a network request or overrunning error.
    if (rustvpn_doh_query(nullptr, 0, 0, response, &length, &version, error, sizeof(error)) == 0) return 1;
    if (!error[0] || error[sizeof(error)-1] != '\0') return 1;
    std::cout << "Native transport smoke passed; system libcurl HTTP/3 support: " << available << "\n";
}
