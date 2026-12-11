# Windows build: the Qt app and the Rust controller in one executable.
#
# Windows ships the WireGuard providers (Cloudflare WARP and Proton VPN) on
# GotaTun with Wintun, WARP MASQUE and Riseup's obfs4 bridge in the Go
# transport, built as mustela-transport.dll next to the executables, and
# Riseup on OpenVPN 3 Core with Wintun.
#
# OpenVPN 3 needs Asio, JsonCpp and OpenSSL. The supported setup is vcpkg
# with the static, dynamic-CRT triplet:
#   vcpkg install asio jsoncpp openssl tap-windows6 --triplet x64-windows-static-md
#   cmake -S . -B build -DCMAKE_TOOLCHAIN_FILE=<vcpkg>/scripts/buildsystems/vcpkg.cmake
#         -DVCPKG_TARGET_TRIPLET=x64-windows-static-md
if(NOT CMAKE_SIZEOF_VOID_P EQUAL 8)
    message(FATAL_ERROR "Mustela VPN for Windows requires a 64-bit build.")
endif()
find_package(Qt6 6.4 REQUIRED COMPONENTS Widgets)
include(packaging/cmake/RustCore.cmake)
include(packaging/cmake/GoTransport.cmake)

# OpenVPN 3 Core, the same release as on Linux. The Linux ovpn kernel patch
# and OpenSSL 4 overlay do not apply: Windows uses Wintun and OpenSSL 3.
find_package(OpenSSL 3 REQUIRED)
find_package(jsoncpp CONFIG REQUIRED)
find_path(ASIO_INCLUDE_DIR NAMES asio.hpp REQUIRED)
# OpenVPN 3's Windows adapter code includes the TAP driver's interface header.
find_path(TAP_WINDOWS_INCLUDE_DIR NAMES tap-windows.h REQUIRED)
if(POLICY CMP0135)
    cmake_policy(SET CMP0135 NEW)
endif()
include(FetchContent)
set(MUSTELA_OPENVPN3_REV "4f3bdef73245d4ee9e8216c5d65baccc9568f6ef" CACHE STRING "OpenVPN 3 Core source revision")
FetchContent_Declare(openvpn3
    URL "https://github.com/OpenVPN/openvpn3/archive/${MUSTELA_OPENVPN3_REV}.tar.gz"
    SOURCE_SUBDIR mustela-source-only)
FetchContent_MakeAvailable(openvpn3)
add_library(mustela_openvpn3 STATIC ui/openvpn3_windows.cpp "${openvpn3_SOURCE_DIR}/openvpn/crypto/data_epoch.cpp")
set_target_properties(mustela_openvpn3 PROPERTIES CXX_STANDARD 20 CXX_EXTENSIONS OFF)
target_include_directories(mustela_openvpn3 SYSTEM PRIVATE "${ASIO_INCLUDE_DIR}" "${TAP_WINDOWS_INCLUDE_DIR}" "${openvpn3_SOURCE_DIR}")
# Definitions from OpenVPN 3's own Windows build (cmake/findcoredeps.cmake).
# Riseup uses compressionMode=no, so the optional LZ4 backend is left out.
target_compile_definitions(mustela_openvpn3 PRIVATE ASIO_STANDALONE USE_ASIO USE_OPENSSL HAVE_JSONCPP
    _WIN32_WINNT=0x0600 TAP_WIN_COMPONENT_ID=tap0901 _CRT_SECURE_NO_WARNINGS ASIO_DISABLE_LOCAL_SOCKETS NOMINMAX)
target_compile_options(mustela_openvpn3 PRIVATE /bigobj /utf-8 /W3 /wd4200 /wd4146)
target_link_libraries(mustela_openvpn3 PRIVATE OpenSSL::SSL OpenSSL::Crypto JsonCpp::JsonCpp
    fwpuclnt iphlpapi wininet setupapi cfgmgr32 rpcrt4 wtsapi32 ws2_32 crypt32 user32 advapi32 ole32 shlwapi)
file(STRINGS "${openvpn3_SOURCE_DIR}/openvpn/common/version.hpp" OPENVPN3_VERSION_LINE REGEX "^#define OPENVPN_VERSION ")
string(REGEX MATCH "[0-9]+\\.[0-9]+(\\.[0-9]+)?" OPENVPN3_VERSION "${OPENVPN3_VERSION_LINE}")

file(STRINGS "${CMAKE_SOURCE_DIR}/transport/go.mod" USQUE_RELEASE REGEX "^// usque release ")
string(REPLACE "// usque release " "" USQUE_VERSION "${USQUE_RELEASE}")
set(MUSTELA_USQUE_TAG "${USQUE_VERSION}" CACHE STRING "usque release tag")

# Arti and Lyrebird versions for the settings page, read from Cargo.lock and transport/go.mod.
set(COMPONENT_VERSIONS "${CMAKE_CURRENT_BINARY_DIR}/component_versions.h")
add_custom_command(
    OUTPUT "${COMPONENT_VERSIONS}"
    COMMAND "${CMAKE_COMMAND}" "-Dcargo_lock=${RUST_MANIFEST_ROOT}/Cargo.lock"
            "-Dgo_mod=${CMAKE_SOURCE_DIR}/transport/go.mod" "-Doutput=${COMPONENT_VERSIONS}"
            -P "${CMAKE_SOURCE_DIR}/packaging/cmake/ComponentVersions.cmake"
    DEPENDS "${RUST_LIBRARY}" "${CMAKE_SOURCE_DIR}/transport/go.mod" "${CMAKE_SOURCE_DIR}/packaging/cmake/ComponentVersions.cmake"
    VERBATIM
)

add_executable(mustela WIN32 ui/main.cpp ui/diagnostics.cpp ui/resources.qrc "${COMPONENT_VERSIONS}")
target_include_directories(mustela PRIVATE "${CMAKE_CURRENT_BINARY_DIR}")
set_target_properties(mustela PROPERTIES AUTORCC ON)
target_compile_definitions(mustela PRIVATE UNICODE _UNICODE NOMINMAX
    MUSTELA_VERSION="${PROJECT_VERSION}" MUSTELA_RELEASE_REPOSITORY="${MUSTELA_RELEASE_REPOSITORY}"
    MUSTELA_OPENVPN3_VERSION="${OPENVPN3_VERSION}" MUSTELA_OPENVPN3_REV="${MUSTELA_OPENVPN3_REV}" MUSTELA_USQUE_VERSION="${MUSTELA_USQUE_TAG}"
    MUSTELA_GOTATUN_VERSION="${GOTATUN_VERSION}")
if(MSVC)
    target_compile_options(mustela PRIVATE /W3 /utf-8 /permissive- /Zc:__cplusplus)
else()
    target_compile_options(mustela PRIVATE -Wall -Wextra -Wpedantic)
endif()
# System libraries used by the Rust standard library, windows-sys and AWS-LC.
# The Rust core checks Riseup credentials with the same OpenSSL libcrypto.
target_link_libraries(mustela PRIVATE mustela_core mustela_openvpn3 OpenSSL::Crypto Qt6::Widgets
    ws2_32 userenv bcrypt ntdll advapi32 iphlpapi fwpuclnt ole32 oleaut32 shell32 crypt32 secur32 ncrypt rpcrt4 synchronization)

# Installed layout: the desktop app and a copy that runs as the service.
# The kill switch admits service connections by the service executable's
# path, so the service must not share the desktop app's file name.
add_dependencies(mustela masque_archive)
install(TARGETS mustela RUNTIME DESTINATION .)
install(FILES "${MASQUE_LIBRARY}" DESTINATION .)
install(PROGRAMS "$<TARGET_FILE:mustela>" DESTINATION . RENAME mustela-service.exe)
# A clean Windows has no Visual C++ runtime, so install it next to the app.
set(CMAKE_INSTALL_SYSTEM_RUNTIME_DESTINATION .)
include(InstallRequiredSystemLibraries)
set(MUSTELA_WINTUN_DLL "" CACHE FILEPATH "Signed wintun.dll (amd64) from https://www.wintun.net")
if(MUSTELA_WINTUN_DLL)
    install(FILES "${MUSTELA_WINTUN_DLL}" DESTINATION .)
endif()
