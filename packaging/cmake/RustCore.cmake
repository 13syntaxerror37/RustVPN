find_program(CARGO_EXECUTABLE cargo REQUIRED)
set(RUSTVPN_GOTATUN_TAG "v0.11.0" CACHE STRING "GotaTun release tag")
if(NOT RUSTVPN_GOTATUN_TAG MATCHES "^v[0-9]+\\.[0-9]+\\.[0-9]+$")
    message(FATAL_ERROR "Invalid GotaTun release tag")
endif()
string(SUBSTRING "${RUSTVPN_GOTATUN_TAG}" 1 -1 GOTATUN_VERSION)
# Independently selected crate releases. Empty keeps the requirement in core/Cargo.toml.
set(RUSTVPN_ARTI_VERSION "" CACHE STRING "Arti (arti-client and tor-rtcompat) crate version")
set(RUSTVPN_QUINN_VERSION "" CACHE STRING "Quinn crate version")
set(RUSTVPN_RUSTLS_VERSION "" CACHE STRING "rustls crate version")
set(RUST_CRATE_OVERRIDES)
foreach(entry "ARTI|arti-client" "ARTI|tor-rtcompat" "QUINN|quinn" "RUSTLS|rustls")
    string(REPLACE "|" ";" entry "${entry}")
    list(GET entry 0 variable)
    list(GET entry 1 crate)
    set(version "${RUSTVPN_${variable}_VERSION}")
    if(version STREQUAL "")
        continue()
    endif()
    if(NOT version MATCHES "^[0-9]+\\.[0-9]+\\.[0-9]+$")
        message(FATAL_ERROR "Invalid ${crate} crate version: ${version}")
    endif()
    list(APPEND RUST_CRATE_OVERRIDES "${crate}=${version}")
endforeach()
set(RUST_MANIFEST_ROOT "${CMAKE_SOURCE_DIR}")
if(NOT RUSTVPN_GOTATUN_TAG STREQUAL "v0.11.0" OR RUST_CRATE_OVERRIDES)
    set(RUST_MANIFEST_ROOT "${CMAKE_BINARY_DIR}/rust-workspace")
    file(MAKE_DIRECTORY "${RUST_MANIFEST_ROOT}/core")
    configure_file(Cargo.toml "${RUST_MANIFEST_ROOT}/Cargo.toml" COPYONLY)
    if(NOT EXISTS "${RUST_MANIFEST_ROOT}/Cargo.lock")
        configure_file(Cargo.lock "${RUST_MANIFEST_ROOT}/Cargo.lock" COPYONLY)
    endif()
    file(READ "${CMAKE_SOURCE_DIR}/core/Cargo.toml" RUST_CORE_MANIFEST)
    string(REPLACE "version = \"=0.11.0\"" "version = \"=${GOTATUN_VERSION}\"" RUST_CORE_MANIFEST "${RUST_CORE_MANIFEST}")
    foreach(override IN LISTS RUST_CRATE_OVERRIDES)
        string(REPLACE "=" ";" override "${override}")
        list(GET override 0 crate)
        list(GET override 1 version)
        set(before "${RUST_CORE_MANIFEST}")
        string(REGEX REPLACE "\n${crate} = { version = \"[^\"]*\"" "\n${crate} = { version = \"=${version}\""
            RUST_CORE_MANIFEST "${RUST_CORE_MANIFEST}")
        if(RUST_CORE_MANIFEST STREQUAL before)
            message(FATAL_ERROR "core/Cargo.toml has no ${crate} requirement to override")
        endif()
    endforeach()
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
    # OpenVPN links system OpenSSL. Embed AWS-LC with separate symbol names.
    COMMAND "${CMAKE_COMMAND}" -E env
            --unset=AWS_LC_SYS_SYSTEM_DIR
            AWS_LC_SYS_USE_SYSTEM=0
            AWS_LC_SYS_STATIC=1
            AWS_LC_SYS_NO_PREFIX=0
            "${CARGO_EXECUTABLE}" build --lib --release
            --manifest-path "${RUST_MANIFEST_ROOT}/Cargo.toml"
            --target-dir "${RUST_TARGET_DIR}"
    DEPENDS ${RUST_SOURCES} "${CMAKE_CURRENT_LIST_FILE}" "${CMAKE_SOURCE_DIR}/Cargo.toml" "${CMAKE_BINARY_DIR}/gotatun.revision"
            "${RUST_MANIFEST_ROOT}/core/Cargo.toml" "${RUST_MANIFEST_ROOT}/Cargo.lock"
    WORKING_DIRECTORY "${CMAKE_SOURCE_DIR}"
    VERBATIM
)
add_custom_target(rust_core DEPENDS "${RUST_LIBRARY}")
add_library(rustvpn_core STATIC IMPORTED GLOBAL)
set_target_properties(rustvpn_core PROPERTIES IMPORTED_LOCATION "${RUST_LIBRARY}")
add_dependencies(rustvpn_core rust_core)
