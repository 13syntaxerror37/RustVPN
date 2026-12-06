#include "../compatibility.h"
#include "../ui/diagnostics.h"
#include <sys/stat.h>
#include <fcntl.h>
#include <unistd.h>
#include <cstdlib>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <iterator>
#include <string>
int main() {
    char temporary[] = "/tmp/rustvpn-logs-XXXXXX";
    if (!mkdtemp(temporary)) return 1;
    struct Remove { std::string path; ~Remove() {std::filesystem::remove_all(path);} } cleanup{temporary};
    setenv("XDG_STATE_HOME", temporary, 1);
    const auto previous=std::filesystem::path(temporary)/legacy::DataDirectory;
    std::filesystem::create_directories(previous);
    {std::ofstream file(previous/"app.log");file<<"previous log entry\n";}
    const auto path = diagnostics::initialize();
    if(std::filesystem::exists(previous)) return 7;
    if (path != std::string(temporary)+"/rustvpn/app.log") return 2;
    struct stat meta {};
    if (stat(path.c_str(), &meta) || (meta.st_mode & 0777) != 0600) return 3;
    const int null = open("/dev/null", O_WRONLY);
    if (null < 0 || dup2(null, STDERR_FILENO) < 0) return 4;
    close(null);
    diagnostics::append("WARN", "connect failed: test failure");
    diagnostics::append("WARN", "-----BEGIN PRIVATE KEY----- test secret");
    {
        std::ifstream file(path);
        const std::string contents{std::istreambuf_iterator<char>(file), {}};
        if (contents.find("previous log entry")==std::string::npos || contents.find("connect failed: test failure") == std::string::npos ||
            contents.find("test secret") != std::string::npos ||
            contents.find("credential material omitted") == std::string::npos) return 5;
    }
    for (int i = 0; i < 320; ++i) diagnostics::append("INFO", std::string(4096, 'x'));
    if (std::filesystem::file_size(path) > 1024*1024 ||
        std::filesystem::file_size(path+".1") > 1024*1024) return 6;
    std::cout << "Diagnostics smoke passed: persistent errors, private permissions, redaction and bounded rotation.\n";
}
