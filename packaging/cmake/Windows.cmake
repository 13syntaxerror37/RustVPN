# Windows build: the Qt app and the Rust controller in one executable.
#
# Windows ships the WireGuard providers (Cloudflare WARP and Proton VPN) on
# GotaTun with Wintun. Riseup (OpenVPN 3 and obfs4) and WARP MASQUE need the
# Linux-only OpenVPN 3 patch and Go netlink adapters, so they are not built.
if(NOT CMAKE_SIZEOF_VOID_P EQUAL 8)
    message(FATAL_ERROR "Mustela VPN for Windows requires a 64-bit build.")
endif()
find_package(Qt6 6.4 REQUIRED COMPONENTS Widgets)
include(packaging/cmake/RustCore.cmake)

# Arti and Lyrebird versions for the settings page. Lyrebird is read from
# transport/go.mod although Windows does not build the Go transport.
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
    MUSTELA_OPENVPN3_VERSION="" MUSTELA_OPENVPN3_REV="" MUSTELA_USQUE_VERSION=""
    MUSTELA_GOTATUN_VERSION="${GOTATUN_VERSION}")
if(MSVC)
    target_compile_options(mustela PRIVATE /W3 /utf-8 /permissive- /Zc:__cplusplus)
else()
    target_compile_options(mustela PRIVATE -Wall -Wextra -Wpedantic)
endif()
# System libraries used by the Rust standard library, windows-sys and AWS-LC.
target_link_libraries(mustela PRIVATE mustela_core Qt6::Widgets
    ws2_32 userenv bcrypt ntdll advapi32 iphlpapi fwpuclnt ole32 oleaut32 shell32 crypt32 secur32 ncrypt rpcrt4 synchronization)

# Installed layout: the desktop app and a copy that runs as the service.
# The kill switch admits service connections by the service executable's
# path, so the service must not share the desktop app's file name.
install(TARGETS mustela RUNTIME DESTINATION .)
install(PROGRAMS "$<TARGET_FILE:mustela>" DESTINATION . RENAME mustela-service.exe)
set(MUSTELA_WINTUN_DLL "" CACHE FILEPATH "Signed wintun.dll (amd64) from https://www.wintun.net")
if(MUSTELA_WINTUN_DLL)
    install(FILES "${MUSTELA_WINTUN_DLL}" DESTINATION .)
endif()
