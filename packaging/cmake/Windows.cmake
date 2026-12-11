# Windows build: the Qt app and the Rust controller in one executable.
#
# Windows ships the WireGuard providers (Cloudflare WARP and Proton VPN) on
# GotaTun with Wintun, and WARP MASQUE and Riseup's obfs4 bridge in the Go
# transport, built as rustvpn-transport.dll next to the executables.
if(NOT CMAKE_SIZEOF_VOID_P EQUAL 8)
    message(FATAL_ERROR "RustVPN for Windows requires a 64-bit build.")
endif()
find_package(Qt6 6.4 REQUIRED COMPONENTS Widgets)
include(packaging/cmake/RustCore.cmake)
include(packaging/cmake/GoTransport.cmake)
file(STRINGS "${CMAKE_SOURCE_DIR}/transport/go.mod" USQUE_RELEASE REGEX "^// usque release ")
string(REPLACE "// usque release " "" USQUE_VERSION "${USQUE_RELEASE}")
set(RUSTVPN_USQUE_TAG "${USQUE_VERSION}" CACHE STRING "usque release tag")

add_executable(rustvpn WIN32 ui/main.cpp ui/diagnostics.cpp ui/resources.qrc)
set_target_properties(rustvpn PROPERTIES AUTORCC ON)
target_compile_definitions(rustvpn PRIVATE UNICODE _UNICODE NOMINMAX
    RUSTVPN_OPENVPN3_VERSION="" RUSTVPN_OPENVPN3_REV="" RUSTVPN_USQUE_VERSION="${RUSTVPN_USQUE_TAG}"
    RUSTVPN_GOTATUN_VERSION="${GOTATUN_VERSION}")
if(MSVC)
    target_compile_options(rustvpn PRIVATE /W3 /utf-8 /permissive- /Zc:__cplusplus)
else()
    target_compile_options(rustvpn PRIVATE -Wall -Wextra -Wpedantic)
endif()
# System libraries used by the Rust standard library, windows-sys and AWS-LC.
target_link_libraries(rustvpn PRIVATE rustvpn_core Qt6::Widgets
    ws2_32 userenv bcrypt ntdll advapi32 iphlpapi fwpuclnt ole32 oleaut32 shell32 crypt32 secur32 ncrypt rpcrt4 synchronization)

# Installed layout: the desktop app and a copy that runs as the service.
# The kill switch admits service connections by the service executable's
# path, so the service must not share the desktop app's file name.
add_dependencies(rustvpn masque_archive)
install(TARGETS rustvpn RUNTIME DESTINATION .)
install(FILES "${MASQUE_LIBRARY}" DESTINATION .)
install(PROGRAMS "$<TARGET_FILE:rustvpn>" DESTINATION . RENAME rustvpn-service.exe)
set(RUSTVPN_WINTUN_DLL "" CACHE FILEPATH "Signed wintun.dll (amd64) from https://www.wintun.net")
if(RUSTVPN_WINTUN_DLL)
    install(FILES "${RUSTVPN_WINTUN_DLL}" DESTINATION .)
endif()
