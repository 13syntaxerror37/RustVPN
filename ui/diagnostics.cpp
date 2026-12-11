#include "../compatibility.h"
#include "diagnostics.h"
#ifdef _WIN32
// Windows: the log lives in %LOCALAPPDATA%\RustVPN, which only the signed-in
// user can open, so no extra permission handling is needed.
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <ctime>
#include <filesystem>
#include <iostream>
#include <mutex>
#include <string>
namespace diagnostics {
namespace {
constexpr std::uintmax_t limit = 1024*1024;
struct Logger {
    std::mutex mutex;
    std::filesystem::path path;
    std::FILE *file = nullptr;
    ~Logger() { if (file) std::fclose(file); }
    bool open() { file = _wfopen(path.c_str(), L"ab"); return file != nullptr; }
};
Logger &logger() { static Logger instance; return instance; }
}
std::string initialize() {
    auto &log = logger();
    std::lock_guard<std::mutex> lock(log.mutex);
    if (log.file) return log.path.string();
    const wchar_t *local = _wgetenv(L"LOCALAPPDATA");
    if (!local || !*local) return {};
    const auto dir = std::filesystem::path(local)/L"RustVPN";
    std::error_code error;
    std::filesystem::create_directories(dir, error);
    if (error) return {};
    log.path = dir/L"app.log";
    return log.open() ? log.path.string() : std::string();
}
void append(const char *level, const std::string &message) {
    auto &log = logger();
    std::lock_guard<std::mutex> lock(log.mutex);
    const auto now = std::time(nullptr);
    std::tm date {};
    localtime_s(&date, &now);
    char stamp[48] = {};
    std::strftime(stamp, sizeof(stamp), "%Y-%m-%dT%H:%M:%S%z", &date);
    // Never persist a credential PEM accidentally included in an error string.
    const auto safe = message.find("-----BEGIN ") == std::string::npos
        ? message.substr(0, 8192) : std::string("[credential material omitted]");
    const auto line = std::string(stamp)+" ["+level+"] "+safe+"\n";
    std::fputs(line.c_str(), stderr);
    if (!log.file) return;
    std::error_code error;
    const auto size = std::filesystem::file_size(log.path, error);
    if (!error && size+line.size() > limit) {
        std::fclose(log.file); log.file = nullptr;
        auto rotated = log.path; rotated += L".1";
        std::filesystem::rename(log.path, rotated, error);
        if (error || !log.open()) return;
    }
    std::fwrite(line.data(), 1, line.size(), log.file);
    std::fflush(log.file);
}
}
#else
#include <sys/stat.h>
#include <fcntl.h>
#include <unistd.h>
#include <cerrno>
#include <cstdint>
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
std::string initialize() {
    auto &log = logger();
    std::lock_guard<std::mutex> lock(log.mutex);
    if (log.fd >= 0) return log.path;
    const char *state = getenv("XDG_STATE_HOME"), *home = getenv("HOME");
    std::filesystem::path base;
    if (state && *state == '/') base = state;
    else if (home && *home == '/') base = std::filesystem::path(home)/".local/state";
    else return {};
    const auto dir = base/"rustvpn";
    std::error_code error;
    const auto old=base/legacy::DataDirectory;
    struct stat previous {};
    if (!std::filesystem::exists(dir) && !lstat(old.c_str(),&previous) &&
        S_ISDIR(previous.st_mode) && previous.st_uid==geteuid()) {
        std::filesystem::rename(old,dir,error);
        if(error) return {};
    }
    std::filesystem::create_directories(dir, error);
    struct stat meta {};
    if (error || lstat(dir.c_str(), &meta) || !S_ISDIR(meta.st_mode) ||
        meta.st_uid != geteuid() || chmod(dir.c_str(), 0700)) return {};
    log.path = (dir/"app.log").string();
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
#endif
