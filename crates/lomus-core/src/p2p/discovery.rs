use super::server::{P2P_PROTOCOL_VERSION, P2pServerConfig, P2pServerHandle, start_p2p_server};
use super::tls::ensure_tls_identity;
use crate::credentials::CredentialStore;
use crate::error::CoreError;
use crate::protocol::UpdateDeviceEndpointRequest;
use crate::remote::{CatalogRemote, HttpCatalogRemote};
use crate::store::LocalStore;
use crate::sync::load_sync_identity;
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// DNS-SD service type used by Lomus LAN P2P discovery.
pub const LOMUS_MDNS_SERVICE_TYPE: &str = "_lomus._tcp.local.";

/// Source through which a remote **Device** endpoint was learned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscoverySource {
    Mdns,
    Tailscale,
    Static,
}

/// Reachable LAN or Tailscale endpoint for a remote **Device**.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredDevice {
    pub device_id: Uuid,
    pub addr: SocketAddr,
    pub tls_fingerprint: Option<String>,
    pub source: DiscoverySource,
}

/// Service advertisement parameters passed to [`DeviceDiscovery::register`].
#[derive(Debug, Clone)]
pub struct DeviceAnnouncement {
    pub device_id: Uuid,
    pub device_name: String,
    pub port: u16,
    pub tls_fingerprint: String,
    pub bind_ip: Option<IpAddr>,
}

/// Handle returned by [`DeviceDiscovery::register`] that withdraws the advertisement on drop.
pub trait DiscoveryRegistration: Send + Sync {
    fn unregister(&self) -> Result<(), CoreError>;
}

/// Platform-abstract **Device** discovery boundary (`mdns-sd` on desktop, `NsdManager` on Android,
/// or in-memory adapter in deterministic tests).
pub trait DeviceDiscovery: Send + Sync {
    fn register(
        &self,
        announcement: &DeviceAnnouncement,
    ) -> Result<Box<dyn DiscoveryRegistration>, CoreError>;

    fn discover(
        &self,
        self_device_id: Uuid,
        timeout: Duration,
    ) -> Result<Vec<DiscoveredDevice>, CoreError>;
}

/// Returns `true` if `ip` falls inside Tailscale's CGNAT (`100.64.0.0/10`) or ULA (`fd7a:115c:a1e0::/48`) range.
pub fn is_tailscale_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => (u32::from(v4) & 0xffc0_0000) == 0x6440_0000,
        IpAddr::V6(v6) => {
            let segs = v6.segments();
            segs[0] == 0xfd7a && segs[1] == 0x115c && segs[2] == 0xa1e0
        }
    }
}

/// Scans local network interfaces for an active Tailscale IPv4 (preferred) or IPv6 address.
pub fn detect_tailscale_ip() -> Option<IpAddr> {
    let ifaces = if_addrs::get_if_addrs().ok()?;
    let mut v6_candidate = None;
    for iface in ifaces {
        let ip = iface.ip();
        if is_tailscale_ip(ip) {
            if ip.is_ipv4() {
                return Some(ip);
            }
            if v6_candidate.is_none() {
                v6_candidate = Some(ip);
            }
        }
    }
    v6_candidate
}

/// Picks the best non-loopback local IPv4 address for advertising LAN reachability.
pub fn detect_lan_ipv4() -> Option<IpAddr> {
    let ifaces = if_addrs::get_if_addrs().ok()?;
    for iface in ifaces {
        let ip = iface.ip();
        if let IpAddr::V4(v4) = ip
            && !v4.is_loopback()
            && !v4.is_link_local()
            && !is_tailscale_ip(ip)
        {
            return Some(ip);
        }
    }
    None
}

/// `mdns-sd`-backed [`DeviceDiscovery`] advertising and browsing `_lomus._tcp.local.`.
#[derive(Debug, Default, Clone)]
pub struct MdnsDeviceDiscovery;

struct MdnsRegistrationGuard {
    daemon: ServiceDaemon,
    fullname: String,
}

impl DiscoveryRegistration for MdnsRegistrationGuard {
    fn unregister(&self) -> Result<(), CoreError> {
        if let Ok(rx) = self.daemon.unregister(&self.fullname) {
            let _ = rx.recv_timeout(Duration::from_millis(500));
        }
        let _ = self.daemon.shutdown();
        Ok(())
    }
}

impl Drop for MdnsRegistrationGuard {
    fn drop(&mut self) {
        let _ = self.unregister();
    }
}

impl DeviceDiscovery for MdnsDeviceDiscovery {
    fn register(
        &self,
        announcement: &DeviceAnnouncement,
    ) -> Result<Box<dyn DiscoveryRegistration>, CoreError> {
        let daemon = ServiceDaemon::new()
            .map_err(|err| CoreError::Discovery(format!("failed starting mDNS daemon: {err}")))?;

        let short_id = announcement.device_id.simple().to_string();
        let instance_name = format!(
            "lomus-{}-{}",
            announcement
                .device_name
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
                .take(16)
                .collect::<String>(),
            &short_id[..8]
        );
        let host_name = format!("lomus-{}.local.", &short_id[..8]);
        let device_id_str = announcement.device_id.to_string();
        let proto_str = P2P_PROTOCOL_VERSION.to_string();
        let properties = [
            ("device_id", device_id_str.as_str()),
            ("proto", proto_str.as_str()),
            ("tls_fp", announcement.tls_fingerprint.as_str()),
        ];

        let ip_str = announcement
            .bind_ip
            .filter(|ip| !ip.is_unspecified())
            .or_else(detect_lan_ipv4)
            .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST))
            .to_string();

        let mut service = ServiceInfo::new(
            LOMUS_MDNS_SERVICE_TYPE,
            &instance_name,
            &host_name,
            ip_str.as_str(),
            announcement.port,
            &properties[..],
        )
        .map_err(|err| CoreError::Discovery(format!("invalid mDNS service info: {err}")))?;

        if announcement.bind_ip.is_none() {
            service = service.enable_addr_auto();
        }

        let fullname = service.get_fullname().to_string();
        daemon
            .register(service)
            .map_err(|err| CoreError::Discovery(format!("mDNS register failed: {err}")))?;

        Ok(Box::new(MdnsRegistrationGuard { daemon, fullname }))
    }

    fn discover(
        &self,
        self_device_id: Uuid,
        timeout: Duration,
    ) -> Result<Vec<DiscoveredDevice>, CoreError> {
        let daemon = ServiceDaemon::new()
            .map_err(|err| CoreError::Discovery(format!("failed starting mDNS daemon: {err}")))?;
        let receiver = daemon
            .browse(LOMUS_MDNS_SERVICE_TYPE)
            .map_err(|err| CoreError::Discovery(format!("mDNS browse failed: {err}")))?;

        let deadline = Instant::now() + timeout;
        let mut devices: HashMap<Uuid, DiscoveredDevice> = HashMap::new();

        while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
            if remaining.is_zero() {
                break;
            }
            match receiver.recv_timeout(remaining) {
                Ok(ServiceEvent::ServiceResolved(resolved)) => {
                    let Some(dev_str) = resolved.get_property_val_str("device_id") else {
                        continue;
                    };
                    let Ok(device_id) = Uuid::parse_str(dev_str) else {
                        continue;
                    };
                    if device_id == self_device_id {
                        continue;
                    }
                    if let Some(ip_addr) = select_best_mdns_ip(resolved.get_addresses()) {
                        let tls_fingerprint =
                            resolved.get_property_val_str("tls_fp").map(str::to_string);
                        devices.insert(
                            device_id,
                            DiscoveredDevice {
                                device_id,
                                addr: SocketAddr::new(ip_addr, resolved.get_port()),
                                tls_fingerprint,
                                source: DiscoverySource::Mdns,
                            },
                        );
                    }
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }

        let _ = daemon.stop_browse(LOMUS_MDNS_SERVICE_TYPE);
        let _ = daemon.shutdown();
        Ok(devices.into_values().collect())
    }
}

fn select_best_mdns_ip(addrs: &std::collections::HashSet<mdns_sd::ScopedIp>) -> Option<IpAddr> {
    let mut fallback_v6 = None;
    let mut loopback = None;
    for scoped in addrs {
        let ip = scoped.to_ip_addr();
        if ip.is_loopback() {
            loopback.get_or_insert(ip);
            continue;
        }
        if ip.is_ipv4() {
            return Some(ip);
        }
        fallback_v6.get_or_insert(ip);
    }
    fallback_v6.or(loopback)
}

/// In-memory [`DeviceDiscovery`] implementation for deterministic integration tests.
#[derive(Debug, Default, Clone)]
pub struct MemoryDeviceDiscovery {
    devices: Arc<Mutex<HashMap<Uuid, DiscoveredDevice>>>,
}

impl MemoryDeviceDiscovery {
    pub fn new() -> Self {
        Self::default()
    }
}

struct MemoryRegistrationGuard {
    device_id: Uuid,
    devices: Arc<Mutex<HashMap<Uuid, DiscoveredDevice>>>,
}

impl DiscoveryRegistration for MemoryRegistrationGuard {
    fn unregister(&self) -> Result<(), CoreError> {
        let mut guard = self
            .devices
            .lock()
            .expect("memory discovery mutex poisoned");
        guard.remove(&self.device_id);
        Ok(())
    }
}

impl Drop for MemoryRegistrationGuard {
    fn drop(&mut self) {
        let _ = self.unregister();
    }
}

impl DeviceDiscovery for MemoryDeviceDiscovery {
    fn register(
        &self,
        announcement: &DeviceAnnouncement,
    ) -> Result<Box<dyn DiscoveryRegistration>, CoreError> {
        let ip = announcement
            .bind_ip
            .filter(|ip| !ip.is_unspecified())
            .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
        let discovered = DiscoveredDevice {
            device_id: announcement.device_id,
            addr: SocketAddr::new(ip, announcement.port),
            tls_fingerprint: Some(announcement.tls_fingerprint.clone()),
            source: DiscoverySource::Static,
        };
        let mut guard = self
            .devices
            .lock()
            .expect("memory discovery mutex poisoned");
        guard.insert(announcement.device_id, discovered);
        Ok(Box::new(MemoryRegistrationGuard {
            device_id: announcement.device_id,
            devices: self.devices.clone(),
        }))
    }

    fn discover(
        &self,
        self_device_id: Uuid,
        _timeout: Duration,
    ) -> Result<Vec<DiscoveredDevice>, CoreError> {
        let guard = self
            .devices
            .lock()
            .expect("memory discovery mutex poisoned");
        Ok(guard
            .values()
            .filter(|d| d.device_id != self_device_id)
            .cloned()
            .collect())
    }
}

/// Options for [`start_serve_session`] (`lomus serve`).
#[derive(Debug, Clone)]
pub struct ServeOptions {
    pub bind_addr: SocketAddr,
    pub advertise_addr: Option<SocketAddr>,
    pub enable_mdns: bool,
    pub register_tailscale_fallback: bool,
}

impl Default for ServeOptions {
    fn default() -> Self {
        Self {
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0),
            advertise_addr: None,
            enable_mdns: true,
            register_tailscale_fallback: true,
        }
    }
}

/// Running trigger-first LAN P2P serve session combining the HTTPS listener,
/// discovery registration, and optional Tailscale endpoint advertisement.
pub struct ServeSession {
    pub local_addr: SocketAddr,
    pub fingerprint: String,
    pub advertised_p2p_addr: Option<String>,
    server: P2pServerHandle,
    registration: Option<Box<dyn DiscoveryRegistration>>,
    remote: Arc<dyn CatalogRemote>,
}

impl ServeSession {
    /// Gracefully stops the discovery advertisement, HTTPS listener, and clears `p2p_addr`.
    pub async fn shutdown(self) {
        drop(self.registration);
        self.server.shutdown().await;
        if self.advertised_p2p_addr.is_some() {
            let _ = self
                .remote
                .update_device_endpoint(&UpdateDeviceEndpointRequest {
                    tls_fingerprint: None,
                    p2p_addr: None,
                    clear_p2p_addr: true,
                })
                .await;
        }
    }
}

pub(crate) struct ServeSessionTarget<'a> {
    pub store: &'a LocalStore,
    pub credentials: &'a dyn CredentialStore,
    pub device_id: Uuid,
    pub library_root: PathBuf,
    pub remote: Arc<dyn CatalogRemote>,
    pub discovery: &'a dyn DeviceDiscovery,
}

/// Starts a trigger-first LAN P2P serve session (`lomus serve`).
pub async fn start_serve_session(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
    discovery: &dyn DeviceDiscovery,
    opts: ServeOptions,
) -> Result<ServeSession, CoreError> {
    let identity = load_sync_identity(store, credentials)?;
    let http_remote = HttpCatalogRemote::new(identity.server_url, identity.token);
    start_serve_session_with(
        ServeSessionTarget {
            store,
            credentials,
            device_id: identity.device_id,
            library_root: identity.library_root,
            remote: Arc::new(http_remote),
            discovery,
        },
        opts,
    )
    .await
}

pub(crate) async fn start_serve_session_with(
    target: ServeSessionTarget<'_>,
    opts: ServeOptions,
) -> Result<ServeSession, CoreError> {
    let device_id = target.device_id;
    let device_label = device_id.simple().to_string();
    let identity = ensure_tls_identity(target.credentials, device_id, &device_label)?;

    let server = start_p2p_server(
        target.store.clone(),
        P2pServerConfig {
            bind_addr: opts.bind_addr,
            device_id,
            library_root: target.library_root,
            identity: identity.clone(),
        },
    )
    .await?;

    let local_addr = server.local_addr();
    let advertised_p2p_addr = opts.advertise_addr.map(|a| a.to_string()).or_else(|| {
        if opts.register_tailscale_fallback {
            detect_tailscale_ip().map(|ip| SocketAddr::new(ip, local_addr.port()).to_string())
        } else {
            None
        }
    });

    // Register local discovery before publishing `p2p_addr` so failures roll back cleanly.
    let registration = if opts.enable_mdns {
        let bind_ip = if !local_addr.ip().is_unspecified() {
            Some(local_addr.ip())
        } else {
            None
        };
        match target.discovery.register(&DeviceAnnouncement {
            device_id,
            device_name: device_label,
            port: local_addr.port(),
            tls_fingerprint: identity.fingerprint.clone(),
            bind_ip,
        }) {
            Ok(reg) => Some(reg),
            Err(err) => {
                server.shutdown().await;
                return Err(err);
            }
        }
    } else {
        None
    };

    if let Err(err) = target
        .remote
        .update_device_endpoint(&UpdateDeviceEndpointRequest {
            tls_fingerprint: Some(identity.fingerprint.clone()),
            p2p_addr: advertised_p2p_addr.clone(),
            clear_p2p_addr: false,
        })
        .await
    {
        drop(registration);
        server.shutdown().await;
        return Err(err);
    }

    Ok(ServeSession {
        local_addr,
        fingerprint: identity.fingerprint,
        advertised_p2p_addr,
        server,
        registration,
        remote: target.remote,
    })
}
