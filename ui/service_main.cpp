#include <cstdio>
#include <cstring>
#include <string>
#ifdef _WIN32
#include <windows.h>
#endif

extern "C" int mustela_headless();
int mustelaOpenVpn3Client();

extern "C" void mustela_log_backend(const char *level, const char *message) noexcept {
    if (!level || !message) return;
#ifdef _WIN32
    // The Windows service points the standard error handle at service.log
    // after the C runtime has started, so write to the handle itself.
    try {
        const std::string line=std::string("[")+level+"] "+message+"\n";
        DWORD written=0;
        WriteFile(GetStdHandle(STD_ERROR_HANDLE),line.data(),static_cast<DWORD>(line.size()),&written,nullptr);
    } catch (...) {}
#else
    std::fprintf(stderr,"[%s] %s\n",level,message);
#endif
}

int main(int argc,char **argv) {
    if (argc==2 && std::strcmp(argv[1],"--version")==0) {
        std::puts(MUSTELA_VERSION);
        return 0;
    }
    if (argc==2 && std::strcmp(argv[1],"--openvpn3-client")==0) return mustelaOpenVpn3Client();
    return mustela_headless();
}
