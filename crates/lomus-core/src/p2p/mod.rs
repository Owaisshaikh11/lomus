pub mod discovery;
pub mod server;
pub mod tls;

pub use discovery::{
    DeviceAnnouncement, DeviceDiscovery, DiscoveredDevice, DiscoveryRegistration, DiscoverySource,
    LOMUS_MDNS_SERVICE_TYPE, MdnsDeviceDiscovery, MemoryDeviceDiscovery, ServeOptions,
    ServeSession, detect_lan_ipv4, detect_tailscale_ip, is_tailscale_ip, start_serve_session,
};
pub(crate) use discovery::{ServeSessionTarget, start_serve_session_with};
pub use server::{
    P2P_PROTOCOL_VERSION, P2pServerConfig, P2pServerHandle, device_https_base_url,
    parse_http_range, start_p2p_server,
};
pub use tls::{
    build_pinned_https_client, build_rustls_server_config, cert_sha256_fingerprint,
    ensure_tls_identity, generate_tls_identity,
};
