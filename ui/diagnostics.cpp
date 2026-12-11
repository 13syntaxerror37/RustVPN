#include "diagnostics.h"
#include <sys/stat.h>
#include <fcntl.h>
#include <unistd.h>
#include <cerrno>
#include <cstdio>
#include <cstdlib>
#include <ctime>
#include <filesystem>
#include <mutex>
#include <string>
namespace diagnostics {
namespace {
constexpr off_t limit = 1024*1024;
struct Logger {
    std::mutex mutex;
    std::string path;
    int fd = -1;
    ~Logger() { if (fd >= 0) close(fd); }
    bool open() {
        fd = ::open(path.c_str(), O_WRONLY|O_CREAT|O_APPEND|O_CLOEXEC|O_NOFOLLOW, 0600);
        struct stat meta {};
        if (fd >= 0 && (!fstat(fd, &meta) && S_ISREG(meta.st_mode) && meta.st_uid == geteuid() &&
                        meta.st_nlink == 1 && !fchmod(fd, 0600))) return true;
        if (fd >= 0) close(fd);
        fd = -1;
        return false;
    }
};
Logger &logger() { static Logger instance; return instance; }
void writeAll(int fd, const std::string &line) {
    size_t at = 0;
    while (at < line.size()) {
        const auto n = write(fd, line.data()+at, line.size()-at);
        if (n < 0 && errno == EINTR) continue;
        if (n <= 0) return;
        at += static_cast<size_t>(n);
    }
}
}
std::string dataDirectory() {
    const char *data = getenv("XDG_DATA_HOME"), *home = getenv("HOME");
    if (data && *data == '/') return (std::filesystem::path(data)/"mustela").string();
    if (home && *home == '/') return (std::filesystem::path(home)/".local/share/mustela").string();
    return {};
}

bool prepareDataDirectory(const std::string &dir) {
    if (dir.empty()) return false;
    std::error_code error;
    std::filesystem::create_directories(dir, error);
    struct stat meta {};
    return !error && !lstat(dir.c_str(), &meta) && S_ISDIR(meta.st_mode) &&
        meta.st_uid == geteuid() && !chmod(dir.c_str(), 0700);
}

std::string initialize() {
    auto &log = logger();
    std::lock_guard<std::mutex> lock(log.mutex);
    if (log.fd >= 0) return log.path;
    const auto dir = dataDirectory();
    if (!prepareDataDirectory(dir)) return {};
    log.path = (std::filesystem::path(dir)/"app.log").string();
    return log.open() ? log.path : std::string();
}
void append(const char *level, const std::string &message) {
    auto &log = logger();
    std::lock_guard<std::mutex> lock(log.mutex);
    const auto now = std::time(nullptr);
    std::tm date {};
    localtime_r(&now, &date);
    char stamp[48] = {};
    std::strftime(stamp, sizeof(stamp), "%Y-%m-%dT%H:%M:%S%z", &date);
    // Never persist a credential PEM accidentally included in an error string.
    const auto safe = message.find("-----BEGIN ") == std::string::npos
        ? message.substr(0, 8192) : std::string("[credential material omitted]");
    const auto line = std::string(stamp)+" ["+level+"] "+safe+"\n";
    writeAll(STDERR_FILENO, line);
    if (log.fd < 0) return;
    struct stat meta {};
    if (!fstat(log.fd, &meta) && meta.st_size+static_cast<off_t>(line.size()) > limit) {
        close(log.fd); log.fd = -1;
        if (rename(log.path.c_str(), (log.path+".1").c_str()) || !log.open()) return;
    }
    writeAll(log.fd, line);
}
}
