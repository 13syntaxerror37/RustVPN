# OpenVPN 3 Core 3.11.8 predates upstream's OpenSSL 4 support (28469efe3).
# Use an include overlay so the downloaded or locally supplied source stays intact.
set(OPENVPN3_COMPAT_DIR "${CMAKE_CURRENT_BINARY_DIR}/openvpn3-compat")
set(cert_header "openvpn/openssl/pki/x509certinfo.hpp")
set(ssl_header "openvpn/openssl/ssl/sslctx.hpp")
set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS
    "${openvpn3_SOURCE_DIR}/${cert_header}" "${openvpn3_SOURCE_DIR}/${ssl_header}")

file(READ "${openvpn3_SOURCE_DIR}/${cert_header}" contents)
string(REPLACE "X509_NAME *x509_name = X509_get_subject_name(cert);"
    "auto *x509_name = X509_get_subject_name(cert);" contents "${contents}")
string(REPLACE "        X509_NAME_ENTRY *ent = X509_NAME_get_entry"
    "        const X509_NAME_ENTRY *ent = X509_NAME_get_entry" contents "${contents}")
string(REPLACE "            ASN1_STRING *val = X509_NAME_ENTRY_get_data"
    "            const ASN1_STRING *val = X509_NAME_ENTRY_get_data" contents "${contents}")
string(REPLACE "X509_EXTENSION *ext = X509_get_ext(cert, i);"
    "auto *ext = X509_get_ext(cert, i);" contents "${contents}")
string(REPLACE "render_hex_sep(asn1_i->data, asn1_i->length, ':', false)"
    "render_hex_sep(ASN1_STRING_get0_data(asn1_i), ASN1_STRING_length(asn1_i), ':', false)"
    contents "${contents}")
file(CONFIGURE OUTPUT "${OPENVPN3_COMPAT_DIR}/${cert_header}" CONTENT "${contents}" @ONLY)

file(READ "${openvpn3_SOURCE_DIR}/${ssl_header}" contents)
string(REPLACE [=[        if (ai->type == V_ASN1_NEG_INTEGER) // negative serial number is considered to be undefined
            return;
]=] "" contents "${contents}")
string(REPLACE [=[        BN_bn2binpad(bn, authcert.serial.number(), static_cast<int>(authcert.serial.size()));]=]
    [=[        if (!BN_is_negative(bn))
            BN_bn2binpad(bn, authcert.serial.number(), static_cast<int>(authcert.serial.size()));]=]
    contents "${contents}")
file(CONFIGURE OUTPUT "${OPENVPN3_COMPAT_DIR}/${ssl_header}" CONTENT "${contents}" @ONLY)
