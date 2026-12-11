#include <cstdio>
#include <cstring>

extern "C" int mustela_headless();
int mustelaOpenVpn3Client();

extern "C" void mustela_log_backend(const char *level, const char *message) noexcept {
    if (level && message) std::fprintf(stderr,"[%s] %s\n",level,message);
}

int main(int argc,char **argv) {
    if (argc==2 && std::strcmp(argv[1],"--version")==0) {
        std::puts(MUSTELA_VERSION);
        return 0;
    }
    if (argc==2 && std::strcmp(argv[1],"--openvpn3-client")==0) return mustelaOpenVpn3Client();
    return mustela_headless();
}
