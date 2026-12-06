#pragma once
#include <string>
namespace diagnostics {
// User-owned bounded logs; no system integration or Qt dependency.
std::string initialize();
void append(const char *level, const std::string &message);
}
