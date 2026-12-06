//! Import WireGuard settings locally, then publish one private, non-autoconnecting profile.
use std::path::Path;

#[cfg(not(test))]
pub fn add(path: &Path, name: &str, username: &str, custom: bool) -> Result<String, String> {
    use std::ffi::{c_char, c_void, CStr, CString};
    use std::ptr::null_mut;
    type Ptr = *mut c_void;
    extern "C" {
        fn nm_conn_wireguard_import(path: *const c_char, error: *mut Ptr) -> Ptr;
        fn nm_connection_get_setting_connection(connection: Ptr) -> Ptr;
        fn nm_connection_get_setting_ip4_config(connection: Ptr) -> Ptr;
        fn nm_connection_get_setting_ip6_config(connection: Ptr) -> Ptr;
        fn nm_connection_get_uuid(connection: Ptr) -> *const c_char;
        fn nm_connection_to_dbus(connection: Ptr, flags: u32) -> Ptr;
        fn nm_setting_connection_add_permission(setting: Ptr, kind: *const c_char, user: *const c_char, detail: *const c_char) -> i32;
        fn nm_setting_ip_config_add_dns_search(setting: Ptr, domain: *const c_char) -> i32;
        fn nm_setting_ip_config_clear_dns_searches(setting: Ptr);
        fn nm_setting_ip_config_clear_dns(setting: Ptr);
        fn g_object_set(object: Ptr, property: *const c_char, ...);
        fn g_object_unref(object: Ptr);
        fn g_bus_get_sync(bus: i32, cancel: Ptr, error: *mut Ptr) -> Ptr;
        fn g_variant_new_tuple(children: *const Ptr, count: usize) -> Ptr;
        fn g_variant_unref(variant: Ptr);
        fn g_dbus_connection_call_sync(connection: Ptr, bus: *const c_char, path: *const c_char,
            interface: *const c_char, method: *const c_char, parameters: Ptr, reply_type: Ptr,
            flags: u32, timeout: i32, cancel: Ptr, error: *mut Ptr) -> Ptr;
    }
    struct Object(Ptr);
    impl Drop for Object {
        fn drop(&mut self) { unsafe { g_object_unref(self.0) } }
    }
    fn c(value: &[u8]) -> *const c_char { value.as_ptr().cast() }
    let path = CString::new(crate::user::text(path)?).map_err(|_|"Invalid WireGuard path")?;
    let name = CString::new(name).map_err(|_|"Invalid connection name")?;
    let username = CString::new(username).map_err(|_|"Invalid username")?;
    unsafe {
        // The importer has no side effects until AddConnectionUnsaved below.
        let connection = nm_conn_wireguard_import(path.as_ptr(), null_mut());
        if connection.is_null() { return Err("NetworkManager could not parse the WireGuard configuration.".into()); }
        let connection = Object(connection);
        let identity = nm_connection_get_setting_connection(connection.0);
        let uuid = nm_connection_get_uuid(connection.0);
        if identity.is_null() || uuid.is_null() { return Err("Imported profile is missing its identity.".into()); }
        let uuid = CStr::from_ptr(uuid).to_string_lossy().into_owned();
        if !crate::valid_uuid(&uuid) { return Err("Imported profile UUID is invalid.".into()); }
        g_object_set(identity, c(b"id\0"), name.as_ptr(), c(b"autoconnect\0"), 0i32, std::ptr::null::<c_char>());
        if nm_setting_connection_add_permission(identity, c(b"user\0"), username.as_ptr(), std::ptr::null()) == 0 {
            return Err("Could not restrict the WireGuard profile to your account.".into());
        }
        let ipv4=nm_connection_get_setting_ip4_config(connection.0);
        let ipv6=nm_connection_get_setting_ip6_config(connection.0);
        if custom {
            if ipv4.is_null() { return Err("The WireGuard profile has no IPv4 DNS settings.".into()); }
            nm_setting_ip_config_clear_dns(ipv4);
            if !ipv6.is_null() { nm_setting_ip_config_clear_dns(ipv6); }
        }
        for ip in [ipv4,ipv6] {
            if ip.is_null() { continue; }
            nm_setting_ip_config_clear_dns_searches(ip);
            if !custom {nm_setting_ip_config_add_dns_search(ip, c(b"~.\0"));}
            g_object_set(ip,c(b"dns-priority\0"),-50i32,std::ptr::null::<c_char>());
        }
        let bus = g_bus_get_sync(1, null_mut(), null_mut()); // G_BUS_TYPE_SYSTEM
        if bus.is_null() { return Err("Could not reach the system D-Bus.".into()); }
        let bus = Object(bus);
        let settings = nm_connection_to_dbus(connection.0, 0); // Include WireGuard secrets in the local D-Bus request.
        if settings.is_null() { return Err("Could not serialize WireGuard settings.".into()); }
        let args = g_variant_new_tuple(&settings, 1);
        let reply = g_dbus_connection_call_sync(bus.0,
            c(b"org.freedesktop.NetworkManager\0"),c(b"/org/freedesktop/NetworkManager/Settings\0"),
            c(b"org.freedesktop.NetworkManager.Settings\0"),c(b"AddConnectionUnsaved\0"),
            args,null_mut(),0,15000,null_mut(),null_mut());
        if reply.is_null() { return Err("NetworkManager rejected the temporary WireGuard profile. Check desktop authorization and the NetworkManager journal.".into()); }
        g_variant_unref(reply);
        Ok(uuid)
    }
}

#[cfg(test)]
pub fn add(_: &Path, _: &str, _: &str, _: bool) -> Result<String,String> {
    Err("NetworkManager profile publication requires the desktop runtime".into())
}
