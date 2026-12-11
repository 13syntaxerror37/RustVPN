find_path(ASIO_INCLUDE_DIR NAMES asio.hpp)
if(NOT ASIO_INCLUDE_DIR)
    message(FATAL_ERROR
        "OpenVPN 3 Core requires the standalone Asio headers (asio.hpp).\n"
        "  CachyOS or Arch Linux: sudo pacman -S --needed asio\n"
        "  Debian or Ubuntu: sudo apt install libasio-dev\n"
        "Install the package, then rerun the build.")
endif()
# Use the upstream release snapshot by default. Overrides are supplied
# by the unprivileged installer before the service executable is installed.
if(POLICY CMP0135)
    cmake_policy(SET CMP0135 NEW)
endif()
include(FetchContent)
set(MUSTELA_OPENVPN3_REV "4f3bdef73245d4ee9e8216c5d65baccc9568f6ef" CACHE STRING "OpenVPN 3 Core source revision")
# Mustela VPN defines its own target and only needs the upstream source tree.
FetchContent_Declare(openvpn3
    URL "https://github.com/OpenVPN/openvpn3/archive/${MUSTELA_OPENVPN3_REV}.tar.gz"
    SOURCE_SUBDIR mustela-source-only)
FetchContent_MakeAvailable(openvpn3)
include("${CMAKE_CURRENT_LIST_DIR}/../openvpn3-compat.cmake")
add_library(mustela_openvpn3 STATIC ui/openvpn3.cpp "${openvpn3_SOURCE_DIR}/openvpn/crypto/data_epoch.cpp")
set_target_properties(mustela_openvpn3 PROPERTIES CXX_STANDARD 20 CXX_EXTENSIONS OFF)
target_include_directories(mustela_openvpn3 SYSTEM PRIVATE
    "${OPENVPN3_COMPAT_DIR}" "${ASIO_INCLUDE_DIR}" "${openvpn3_SOURCE_DIR}")
pkg_check_modules(JSONCPP REQUIRED IMPORTED_TARGET jsoncpp)
pkg_check_modules(OVPN_LIBNL REQUIRED IMPORTED_TARGET libnl-genl-3.0)
# Riseup uses compressionMode=no, so omit the optional LZ4 backend.
target_compile_definitions(mustela_openvpn3 PRIVATE
    ASIO_STANDALONE USE_ASIO USE_OPENSSL HAVE_JSONCPP ENABLE_OVPNDCO)
target_link_libraries(mustela_openvpn3 PRIVATE
    OpenSSL::SSL OpenSSL::Crypto PkgConfig::JSONCPP PkgConfig::OVPN_LIBNL)
file(STRINGS "${openvpn3_SOURCE_DIR}/openvpn/common/version.hpp" OPENVPN3_VERSION_LINE REGEX "^#define OPENVPN_VERSION ")
string(REGEX MATCH "[0-9]+\\.[0-9]+(\\.[0-9]+)?" OPENVPN3_VERSION "${OPENVPN3_VERSION_LINE}")
