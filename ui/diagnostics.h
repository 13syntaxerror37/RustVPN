#pragma once
#include <string>
namespace diagnostics {
// User-owned bounded logs; no system integration or Qt dependency.
std::string dataDirectory();
bool prepareDataDirectory(const std::string &dir);
std::string initialize();
void append(const char *level, const std::string &message);
}
