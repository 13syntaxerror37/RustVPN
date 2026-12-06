cmake_minimum_required(VERSION 3.20)
project(RustVPN VERSION 0.9.0 LANGUAGES CXX)
set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
if(NOT CMAKE_SYSTEM_NAME STREQUAL "Linux")
    message(FATAL_ERROR "This prototype currently targets Linux.")
endif()
find_package(Qt6 6.4 REQUIRED COMPONENTS Widgets)
find_package(PkgConfig REQUIRED)
find_package(OpenSSL 3 REQUIRED)
pkg_check_modules(CURL REQUIRED IMPORTED_TARGET libcurl>=7.88)
pkg_check_modules(NM REQUIRED IMPORTED_TARGET libnm>=1.40 gio-2.0 gobject-2.0)
find_program(CARGO_EXECUTABLE cargo REQUIRED)
set(RUST_TARGET_DIR "${CMAKE_BINARY_DIR}/cargo")
set(RUST_LIBRARY "${RUST_TARGET_DIR}/release/librustvpn_core.a")
file(GLOB_RECURSE RUST_SOURCES CONFIGURE_DEPENDS "${CMAKE_SOURCE_DIR}/core/src/*.rs")
add_custom_command(
    OUTPUT "${RUST_LIBRARY}"
    COMMAND "${CARGO_EXECUTABLE}" build --lib --release --locked --offline
            --manifest-path "${CMAKE_SOURCE_DIR}/Cargo.toml"
            --target-dir "${RUST_TARGET_DIR}"
    DEPENDS ${RUST_SOURCES} "${CMAKE_SOURCE_DIR}/Cargo.toml"
            "${CMAKE_SOURCE_DIR}/core/Cargo.toml" "${CMAKE_SOURCE_DIR}/Cargo.lock"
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
configure_file(transport/go.mod "${MASQUE_DIR}/go.mod" COPYONLY)
configure_file(transport/go.sum "${MASQUE_DIR}/go.sum" COPYONLY)
configure_file(transport/bridge.go "${MASQUE_DIR}/bridge.go" COPYONLY)
configure_file(transport/masque.go "${MASQUE_DIR}/masque.go" COPYONLY)
add_custom_command(OUTPUT "${MASQUE_DIR}/libmasque.a"
    COMMAND ${CMAKE_COMMAND} -E env CGO_ENABLED=1 "${GO_EXECUTABLE}" build -mod=mod -trimpath -buildmode=c-archive -o libmasque.a .
    DEPENDS "${MASQUE_DIR}/masque.go" "${MASQUE_DIR}/bridge.go" "${MASQUE_DIR}/go.mod" "${MASQUE_DIR}/go.sum"
    WORKING_DIRECTORY "${MASQUE_DIR}" VERBATIM)
add_custom_target(masque_archive DEPENDS "${MASQUE_DIR}/libmasque.a")
add_executable(rustvpn ui/main.cpp ui/diagnostics.cpp ui/resources.qrc)
set_target_properties(rustvpn PROPERTIES AUTORCC ON)
target_compile_options(rustvpn PRIVATE -Wall -Wextra -Wpedantic)
add_dependencies(rustvpn masque_archive)
target_link_libraries(rustvpn PRIVATE rustvpn_core "${MASQUE_DIR}/libmasque.a" doh_native PkgConfig::NM Qt6::Widgets
    pthread dl m rt util)
include(GNUInstallDirs)
install(TARGETS rustvpn RUNTIME DESTINATION "${CMAKE_INSTALL_BINDIR}")
install(PROGRAMS "$<TARGET_FILE:rustvpn>" DESTINATION "${CMAKE_INSTALL_LIBEXECDIR}" RENAME rustvpn-service)
foreach(unit rustvpn-dns.service)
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
