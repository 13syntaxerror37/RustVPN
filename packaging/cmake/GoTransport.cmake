find_program(GO_EXECUTABLE go REQUIRED)
set(MASQUE_DIR "${CMAKE_BINARY_DIR}/masque")
file(MAKE_DIRECTORY "${MASQUE_DIR}")
configure_file(transport/go.mod "${MASQUE_DIR}/source.go.mod" COPYONLY)
configure_file(transport/go.sum "${MASQUE_DIR}/source.go.sum" COPYONLY)
set(MASQUE_SOURCES)
foreach(source bridge.go masque.go)
    configure_file(transport/${source} "${MASQUE_DIR}/${source}" COPYONLY)
    list(APPEND MASQUE_SOURCES "${MASQUE_DIR}/${source}")
endforeach()
file(STRINGS "${CMAKE_SOURCE_DIR}/transport/go.mod" USQUE_REV REGEX "^// usque revision ")
string(REPLACE "// usque revision " "" USQUE_REV "${USQUE_REV}")
set(RUSTVPN_USQUE_REV "${USQUE_REV}" CACHE STRING "usque source revision")
if(NOT RUSTVPN_USQUE_REV MATCHES "^[0-9a-f]+$")
    message(FATAL_ERROR "Invalid usque revision")
endif()
set(MASQUE_MODULES "github.com/Diniboy1123/usque@${RUSTVPN_USQUE_REV}")
# Empty keeps the Lyrebird version that transport/go.mod requires.
set(RUSTVPN_LYREBIRD_VERSION "" CACHE STRING "Lyrebird (obfs4) Go module version")
if(NOT RUSTVPN_LYREBIRD_VERSION STREQUAL "")
    if(NOT RUSTVPN_LYREBIRD_VERSION MATCHES "^v[0-9]+\\.[0-9]+\\.[0-9]+(-[0-9A-Za-z.-]+)?$")
        message(FATAL_ERROR "Invalid Lyrebird module version")
    endif()
    list(APPEND MASQUE_MODULES
        "gitlab.torproject.org/tpo/anti-censorship/pluggable-transports/lyrebird@${RUSTVPN_LYREBIRD_VERSION}")
endif()
string(JOIN "\n" MASQUE_SELECTION ${MASQUE_MODULES})
file(CONFIGURE OUTPUT "${MASQUE_DIR}/revision" CONTENT "${MASQUE_SELECTION}
" @ONLY)
add_custom_command(OUTPUT "${MASQUE_DIR}/module-ready"
    BYPRODUCTS "${MASQUE_DIR}/go.mod" "${MASQUE_DIR}/go.sum"
    COMMAND ${CMAKE_COMMAND} -E copy source.go.mod go.mod
    COMMAND ${CMAKE_COMMAND} -E copy source.go.sum go.sum
    COMMAND "${GO_EXECUTABLE}" get ${MASQUE_MODULES}
    COMMAND ${CMAKE_COMMAND} -E touch module-ready
    DEPENDS "${MASQUE_DIR}/source.go.mod" "${MASQUE_DIR}/source.go.sum" "${MASQUE_DIR}/revision"
    WORKING_DIRECTORY "${MASQUE_DIR}" VERBATIM)
add_custom_command(OUTPUT "${MASQUE_DIR}/libmasque.a"
    COMMAND ${CMAKE_COMMAND} -E env CGO_ENABLED=1 "${GO_EXECUTABLE}" build -buildvcs=false -mod=mod -trimpath -ldflags=-w -buildmode=c-archive -o libmasque.a .
    DEPENDS ${MASQUE_SOURCES} "${MASQUE_DIR}/module-ready"
    WORKING_DIRECTORY "${MASQUE_DIR}" VERBATIM)
add_custom_target(masque_archive DEPENDS "${MASQUE_DIR}/libmasque.a")
