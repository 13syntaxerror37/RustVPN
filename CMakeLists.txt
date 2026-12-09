cmake_minimum_required(VERSION 3.20)
project(RustVPN VERSION 0.9.3 LANGUAGES CXX)
set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
if(NOT CMAKE_SYSTEM_NAME STREQUAL "Linux")
    message(FATAL_ERROR "This prototype currently targets Linux.")
endif()
find_package(Qt6 6.4 REQUIRED COMPONENTS Widgets)
find_package(PkgConfig REQUIRED)
find_package(OpenSSL 3 REQUIRED)
pkg_check_modules(CURL REQUIRED IMPORTED_TARGET libcurl>=7.88)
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
set(RUSTVPN_OPENVPN3_REV "4f3bdef73245d4ee9e8216c5d65baccc9568f6ef" CACHE STRING "OpenVPN 3 Core source revision")
# RustVPN defines its own target and only needs the upstream source tree.
FetchContent_Declare(openvpn3
    URL "https://github.com/OpenVPN/openvpn3/archive/${RUSTVPN_OPENVPN3_REV}.tar.gz"
    SOURCE_SUBDIR rustvpn-source-only)
FetchContent_MakeAvailable(openvpn3)
include(packaging/openvpn3-compat.cmake)
add_library(rustvpn_openvpn3 STATIC ui/openvpn3.cpp "${openvpn3_SOURCE_DIR}/openvpn/crypto/data_epoch.cpp")
set_target_properties(rustvpn_openvpn3 PROPERTIES CXX_STANDARD 20 CXX_EXTENSIONS OFF)
target_include_directories(rustvpn_openvpn3 SYSTEM PRIVATE
    "${OPENVPN3_COMPAT_DIR}" "${ASIO_INCLUDE_DIR}" "${openvpn3_SOURCE_DIR}")
pkg_check_modules(JSONCPP REQUIRED IMPORTED_TARGET jsoncpp)
pkg_check_modules(OVPN_LIBNL REQUIRED IMPORTED_TARGET libnl-genl-3.0)
# Riseup uses compressionMode=no, so omit the optional LZ4 backend.
target_compile_definitions(rustvpn_openvpn3 PRIVATE
    ASIO_STANDALONE USE_ASIO USE_OPENSSL HAVE_JSONCPP ENABLE_OVPNDCO)
target_link_libraries(rustvpn_openvpn3 PRIVATE
    OpenSSL::SSL OpenSSL::Crypto PkgConfig::JSONCPP PkgConfig::OVPN_LIBNL)
file(STRINGS "${openvpn3_SOURCE_DIR}/openvpn/common/version.hpp" OPENVPN3_VERSION_LINE REGEX "^#define OPENVPN_VERSION ")
string(REGEX MATCH "[0-9]+\\.[0-9]+(\\.[0-9]+)?" OPENVPN3_VERSION "${OPENVPN3_VERSION_LINE}")
find_program(CARGO_EXECUTABLE cargo REQUIRED)
set(RUSTVPN_GOTATUN_TAG "v0.11.0" CACHE STRING "GotaTun release tag")
if(NOT RUSTVPN_GOTATUN_TAG MATCHES "^v[0-9]+\\.[0-9]+\\.[0-9]+$")
    message(FATAL_ERROR "Invalid GotaTun release tag")
endif()
string(SUBSTRING "${RUSTVPN_GOTATUN_TAG}" 1 -1 GOTATUN_VERSION)
set(RUST_MANIFEST_ROOT "${CMAKE_SOURCE_DIR}")
if(NOT RUSTVPN_GOTATUN_TAG STREQUAL "v0.11.0")
    set(RUST_MANIFEST_ROOT "${CMAKE_BINARY_DIR}/rust-workspace")
    file(MAKE_DIRECTORY "${RUST_MANIFEST_ROOT}/core")
    configure_file(Cargo.toml "${RUST_MANIFEST_ROOT}/Cargo.toml" COPYONLY)
    if(NOT EXISTS "${RUST_MANIFEST_ROOT}/Cargo.lock")
        configure_file(Cargo.lock "${RUST_MANIFEST_ROOT}/Cargo.lock" COPYONLY)
    endif()
    file(READ "${CMAKE_SOURCE_DIR}/core/Cargo.toml" RUST_CORE_MANIFEST)
    string(REPLACE "version = \"=0.11.0\"" "version = \"=${GOTATUN_VERSION}\"" RUST_CORE_MANIFEST "${RUST_CORE_MANIFEST}")
    file(CONFIGURE OUTPUT "${RUST_MANIFEST_ROOT}/core/Cargo.toml" CONTENT "${RUST_CORE_MANIFEST}" @ONLY)
    if(NOT EXISTS "${RUST_MANIFEST_ROOT}/core/src")
        file(CREATE_LINK "${CMAKE_SOURCE_DIR}/core/src" "${RUST_MANIFEST_ROOT}/core/src" SYMBOLIC)
    endif()
endif()
file(CONFIGURE OUTPUT "${CMAKE_BINARY_DIR}/gotatun.revision" CONTENT "${RUSTVPN_GOTATUN_TAG}\n" @ONLY)
set(RUST_TARGET_DIR "${CMAKE_BINARY_DIR}/cargo")
set(RUST_LIBRARY "${RUST_TARGET_DIR}/release/librustvpn_core.a")
file(GLOB_RECURSE RUST_SOURCES CONFIGURE_DEPENDS "${CMAKE_SOURCE_DIR}/core/src/*.rs")
add_custom_command(
    OUTPUT "${RUST_LIBRARY}"
    COMMAND "${CARGO_EXECUTABLE}" build --lib --release
            --manifest-path "${RUST_MANIFEST_ROOT}/Cargo.toml"
            --target-dir "${RUST_TARGET_DIR}"
    DEPENDS ${RUST_SOURCES} "${CMAKE_SOURCE_DIR}/Cargo.toml" "${CMAKE_BINARY_DIR}/gotatun.revision"
            "${RUST_MANIFEST_ROOT}/core/Cargo.toml" "${RUST_MANIFEST_ROOT}/Cargo.lock"
    WORKING_DIRECTORY "${CMAKE_SOURCE_DIR}"
    VERBATIM
)
add_custom_target(rust_core DEPENDS "${RUST_LIBRARY}")
add_library(rustvpn_core STATIC IMPORTED GLOBAL)
set_target_properties(rustvpn_core PROPERTIES IMPORTED_LOCATION "${RUST_LIBRARY}")
add_dependencies(rustvpn_core rust_core)
add_library(doh_native STATIC ui/doh.cpp ui/doq.cpp)
target_compile_options(doh_native PRIVATE -Wall -Wextra -Wpedantic)
target_link_libraries(doh_native PUBLIC PkgConfig::CURL OpenSSL::SSL OpenSSL::Crypto)
find_program(GO_EXECUTABLE go REQUIRED)
set(MASQUE_DIR "${CMAKE_BINARY_DIR}/masque")
file(MAKE_DIRECTORY "${MASQUE_DIR}")
configure_file(transport/go.mod "${MASQUE_DIR}/source.go.mod" COPYONLY)
configure_file(transport/go.sum "${MASQUE_DIR}/source.go.sum" COPYONLY)
configure_file(transport/bridge.go "${MASQUE_DIR}/bridge.go" COPYONLY)
configure_file(transport/masque.go "${MASQUE_DIR}/masque.go" COPYONLY)
configure_file(transport/warp_http.go "${MASQUE_DIR}/warp_http.go" COPYONLY)
file(STRINGS "${CMAKE_SOURCE_DIR}/transport/go.mod" USQUE_REV REGEX "^// usque revision ")
string(REPLACE "// usque revision " "" USQUE_REV "${USQUE_REV}")
set(RUSTVPN_USQUE_REV "${USQUE_REV}" CACHE STRING "usque source revision")
if(NOT RUSTVPN_USQUE_REV MATCHES "^[0-9a-f]+$")
    message(FATAL_ERROR "Invalid usque revision")
endif()
file(CONFIGURE OUTPUT "${MASQUE_DIR}/revision" CONTENT "${RUSTVPN_USQUE_REV}
" @ONLY)
add_custom_command(OUTPUT "${MASQUE_DIR}/libmasque.a"
    COMMAND ${CMAKE_COMMAND} -E copy source.go.mod go.mod
    COMMAND ${CMAKE_COMMAND} -E copy source.go.sum go.sum
    COMMAND "${GO_EXECUTABLE}" get "github.com/Diniboy1123/usque@${RUSTVPN_USQUE_REV}"
    COMMAND ${CMAKE_COMMAND} -E env CGO_ENABLED=1 "${GO_EXECUTABLE}" build -mod=mod -trimpath -ldflags=-w -buildmode=c-archive -o libmasque.a .
    DEPENDS "${MASQUE_DIR}/masque.go" "${MASQUE_DIR}/bridge.go" "${MASQUE_DIR}/warp_http.go"
            "${MASQUE_DIR}/source.go.mod" "${MASQUE_DIR}/source.go.sum" "${MASQUE_DIR}/revision"
    WORKING_DIRECTORY "${MASQUE_DIR}" VERBATIM)
add_custom_target(masque_archive DEPENDS "${MASQUE_DIR}/libmasque.a")
add_executable(rustvpn ui/main.cpp ui/diagnostics.cpp ui/resources.qrc)
set_target_properties(rustvpn PROPERTIES AUTORCC ON)
file(STRINGS "${CMAKE_SOURCE_DIR}/transport/go.mod" USQUE_RELEASE REGEX "^// usque release ")
string(REPLACE "// usque release " "" USQUE_VERSION "${USQUE_RELEASE}")
set(RUSTVPN_USQUE_TAG "${USQUE_VERSION}" CACHE STRING "usque release tag")
target_compile_definitions(rustvpn PRIVATE RUSTVPN_OPENVPN3_VERSION="${OPENVPN3_VERSION}" RUSTVPN_OPENVPN3_REV="${RUSTVPN_OPENVPN3_REV}" RUSTVPN_GOTATUN_VERSION="${GOTATUN_VERSION}" RUSTVPN_USQUE_VERSION="${RUSTVPN_USQUE_TAG}")
target_compile_options(rustvpn PRIVATE -Wall -Wextra -Wpedantic)
add_dependencies(rustvpn masque_archive)
target_link_libraries(rustvpn PRIVATE rustvpn_core "${MASQUE_DIR}/libmasque.a" doh_native rustvpn_openvpn3 Qt6::Widgets
    pthread dl m rt util)
include(GNUInstallDirs)
install(TARGETS rustvpn RUNTIME DESTINATION "${CMAKE_INSTALL_BINDIR}")
install(PROGRAMS "$<TARGET_FILE:rustvpn>" DESTINATION "${CMAKE_INSTALL_LIBEXECDIR}" RENAME rustvpn-service)
foreach(unit rustvpn.service)
    file(READ "${CMAKE_CURRENT_SOURCE_DIR}/packaging/${unit}" content)
    string(REPLACE "/usr/local/libexec/rustvpn-service" "${CMAKE_INSTALL_FULL_LIBEXECDIR}/rustvpn-service" content "${content}")
    file(WRITE "${CMAKE_CURRENT_BINARY_DIR}/${unit}" "${content}")
    install(FILES "${CMAKE_CURRENT_BINARY_DIR}/${unit}" DESTINATION "${CMAKE_INSTALL_PREFIX}/lib/systemd/system")
endforeach()
include(CTest)
if(BUILD_TESTING)
    add_executable(doh-native-smoke EXCLUDE_FROM_ALL tests/doh_native_smoke.cpp)
    target_link_libraries(doh-native-smoke PRIVATE doh_native)
    add_test(NAME native-doh COMMAND doh-native-smoke)
    add_executable(diagnostics-smoke EXCLUDE_FROM_ALL tests/diagnostics_smoke.cpp ui/diagnostics.cpp)
    target_compile_options(diagnostics-smoke PRIVATE -Wall -Wextra -Wpedantic)
    add_test(NAME diagnostic-logging COMMAND diagnostics-smoke)
endif()
