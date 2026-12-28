//! UNLink transport. Legacy UNMF/Z settings retain their serialized keys.
//!
//! 旧TCP宛先は保存し、接続時に再設定を要求する。

use un_motion_frame_zenoh::local::{self, Lan, Place, Role};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use un_motion_frame_zenoh::{ZenohSessionBackend, ZenohSubscriberBackend};

pub const DEFAULT_UNMFZ_TCP_PORT: u16 = 47_447;

fn default_listen_ip() -> IpAddr {
	IpAddr::V4(Ipv4Addr::UNSPECIFIED)
}

fn default_port() -> u16 {
	DEFAULT_UNMFZ_TCP_PORT
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct UnmfzListenConf {
	#[serde(default)]
	pub enabled: bool,
	#[serde(default = "default_listen_ip")]
	pub ip: IpAddr,
	#[serde(default = "default_port")]
	pub port: u16,
}

impl Default for UnmfzListenConf {
	fn default() -> Self {
		Self {
			enabled: false,
			ip: default_listen_ip(),
			port: default_port(),
		}
	}
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct UnmfzConnectConf {
	#[serde(default = "crate::utility::bool_true")]
	pub enabled: bool,
	pub ip: IpAddr,
	#[serde(default = "default_port")]
	pub port: u16,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct UnmfzTransportConf {
	#[serde(default)]
	pub listen: UnmfzListenConf,
	#[serde(default)]
	pub connect: Vec<UnmfzConnectConf>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct UnmfzTransportSnapshot {
	pub mode: &'static str,
	pub automatic_discovery: bool,
	pub listen_endpoint: Option<String>,
	pub connect_endpoints: Vec<String>,
}

/// UNVACプロセス内のUNMF/Z publisher / subscriberで共有するUNLink session。
///
/// 複数FlowgraphノードやAvatarLinkが同じlisten portを重複bindしないよう、sessionは
/// 初回利用時に一度だけ開く。各backendはcloneした同一session handleを使う。
#[derive(Clone)]
pub struct UnmfzTransportRuntime {
	config: UnmfzTransportConf,
	session: Arc<SharedSession>,
	place: Place,
	subjects: Arc<HashMap<String, Option<String>>>,
}

#[derive(Default)]
struct SharedSession(Mutex<Option<un_link_session::Session>>);

impl SharedSession {
	fn lock(&self) -> std::sync::LockResult<std::sync::MutexGuard<'_, Option<un_link_session::Session>>> {
		self.0.lock()
	}
}

impl std::fmt::Debug for UnmfzTransportRuntime {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("UnmfzTransportRuntime")
			.field("config", &self.config)
			.field(
				"session_open",
				&self.session.lock().map(|session| session.is_some()).unwrap_or(false),
			)
			.finish()
	}
}

impl UnmfzTransportRuntime {
	pub fn new(config: UnmfzTransportConf) -> Self {
		Self {
			config,
			session: Arc::new(SharedSession::default()),
			subjects: Arc::default(),
			#[cfg(not(test))]
			place: Place::shared(),
			#[cfg(test)]
			place: Place::new(format!("unc-test-{}", std::process::id()), 8).unwrap(),
		}
	}

    pub(crate) fn with_subjects<'a>(mut self, specs: impl Iterator<Item=&'a crate::conf::AvatarLinkUnmfzSpec>) -> Self {
        let map=Arc::make_mut(&mut self.subjects);
        for spec in specs {
            let key=spec.base_key_expr.trim().trim_end_matches('/').to_owned();
            map.entry(key).and_modify(|old| {
                if old != &spec.subject_id { *old=None; }
            }).or_insert_with(||spec.subject_id.clone());
        }
        self
    }

    pub(crate) fn check_subject(&self,key:&str,id:&str)->Result<(),String>{
        if self.subjects.get(key).and_then(|s|s.as_deref())!=Some(id) {
            return Err("UNLink companion binding does not match the selected AvatarLink".into());
        }
        Ok(())
    }

	pub fn snapshot(&self) -> UnmfzTransportSnapshot {
		self.config.snapshot()
	}

	pub fn publisher_backend(&self) -> Result<ZenohSessionBackend, String> {
		self.session().map(ZenohSessionBackend::from_session)
	}

	pub fn subscriber_backend(&self) -> Result<ZenohSubscriberBackend, String> {
		self.session().map(ZenohSubscriberBackend::from_session)
	}

	fn session(&self) -> Result<un_link_session::Session, String> {
		let mut session = self.session.lock().map_err(|_| "UNMF/Z session lock poisoned".to_string())?;
		if let Some(session) = session.as_ref() {
			return Ok(session.clone());
		}
		let lan = self.config.lan();
		if !lan.listen.is_empty() || !lan.connect.is_empty() {
			return Err("Legacy TCP is unavailable. Disable unmfz.listen and unmfz.connect for local UNLink.".into());
		}
		// This shared session also publishes. Without a seat, receive-only peers
		// cannot reach us even though opening the session itself succeeded.
		let opened = local::open_in(&self.place, &[], Role::Sender, Some(&lan)).map_err(|e| e.to_string())?;
		if opened.seat.is_none() {
			return Err(opened.refused.map_or_else(|| "UNMF/Z: no free local sender seat".into(), |e| e.to_string()));
		}
		let opened = opened.session;
		*session = Some(opened.clone());
		Ok(opened)
	}
}

impl Default for UnmfzTransportRuntime {
	fn default() -> Self {
		Self::new(UnmfzTransportConf::default())
	}
}

impl UnmfzTransportConf {
	pub fn validate(&self) -> anyhow::Result<()> {
		if self.listen.enabled && self.listen.port == 0 {
			anyhow::bail!("unmfz.listen.port must be between 1 and 65535");
		}
		let mut seen = HashSet::new();
		for (index, endpoint) in self.connect.iter().enumerate().filter(|(_, endpoint)| endpoint.enabled) {
			if endpoint.port == 0 {
				anyhow::bail!("unmfz.connect[{index}].port must be between 1 and 65535");
			}
			if endpoint.ip.is_unspecified() {
				anyhow::bail!("unmfz.connect[{index}].ip must be a destination IP address");
			}
			let address = SocketAddr::new(endpoint.ip, endpoint.port);
			if !seen.insert(address) {
				anyhow::bail!("unmfz.connect[{index}] duplicates {address}");
			}
		}
		Ok(())
	}

	fn lan(&self) -> Lan {
		Lan {
			listen: self.listen_endpoint().into_iter().collect(),
			connect: self.connect_endpoints(),
			..Lan::default()
		}
	}

	pub fn snapshot(&self) -> UnmfzTransportSnapshot {
		let listen_endpoint = self.listen_endpoint();
		let connect_endpoints = self.connect_endpoints();
		let mode = match (listen_endpoint.is_some(), connect_endpoints.is_empty()) {
			(false, true) => "automatic",
			(true, true) => "listen",
			(false, false) => "connect",
			(true, false) => "listen_connect",
		};
		UnmfzTransportSnapshot {
			mode,
			automatic_discovery: false,
			listen_endpoint,
			connect_endpoints,
		}
	}

	fn listen_endpoint(&self) -> Option<String> {
		(self.listen.enabled && !self.listen.ip.is_loopback())
			.then(|| format!("tcp/{}", SocketAddr::new(self.listen.ip, self.listen.port)))
	}

	fn connect_endpoints(&self) -> Vec<String> {
		self.connect
			.iter()
			.filter(|endpoint| endpoint.enabled && !endpoint.ip.is_loopback())
			.map(|endpoint| format!("tcp/{}", SocketAddr::new(endpoint.ip, endpoint.port)))
			.collect()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[tokio::test(flavor = "current_thread")]
	async fn shared_session_can_be_dropped_on_http_worker_runtime() {
		let session = std::thread::spawn(move || {
			un_link_session::isolated().unwrap()
		})
		.join()
		.unwrap();
		let transport = UnmfzTransportRuntime::default();
		*transport.session.lock().unwrap() = Some(session);
		let last_http_owner = transport.clone();
		drop(transport);
		drop(last_http_owner);
	}

	#[test]
	fn legacy_loopback_uses_local_transport_without_rewriting_the_document() {
		let mut config = UnmfzTransportConf::default();
		config.listen.enabled = true;
		config.listen.ip = "127.0.0.1".parse().unwrap();
		config.connect.push(UnmfzConnectConf { enabled: true, ip: "::1".parse().unwrap(), port: 47447 });
		assert_eq!(config.snapshot().mode, "automatic");
		assert!(config.lan().connect.is_empty() && config.lan().listen.is_empty());
		assert!(config.listen.enabled && config.connect[0].enabled);
		config.connect[0].ip = "192.0.2.1".parse().unwrap();
		assert_eq!(config.snapshot().mode, "connect");
		assert!(UnmfzTransportRuntime::new(config).session().is_err());
	}

	#[test]
	fn default_local_only() {
		assert!(!UnmfzTransportConf::default().snapshot().automatic_discovery);
		let config = UnmfzTransportConf::default();
		assert_eq!(config.snapshot().mode, "automatic");
		assert_eq!(config.snapshot().listen_endpoint, None);
		assert!(config.snapshot().connect_endpoints.is_empty());
		assert!(config.lan().listen.is_empty());
		assert!(config.lan().connect.is_empty());
	}

	#[test]
	fn explicit_ip_and_port_build_role_specific_endpoints() {
		let config = UnmfzTransportConf {
			listen: UnmfzListenConf {
				enabled: true,
				ip: "0.0.0.0".parse().unwrap(),
				port: DEFAULT_UNMFZ_TCP_PORT,
			},
			connect: vec![
				UnmfzConnectConf {
					enabled: true,
					ip: "192.0.2.10".parse().unwrap(),
					port: DEFAULT_UNMFZ_TCP_PORT,
				},
				UnmfzConnectConf {
					enabled: true,
					ip: "192.0.2.11".parse().unwrap(),
					port: 47_448,
				},
			],
		};
		config.validate().unwrap();
		let shared = config.lan();
		assert_eq!(shared.listen, ["tcp/0.0.0.0:47447"]);
		assert_eq!(shared.connect, ["tcp/192.0.2.10:47447", "tcp/192.0.2.11:47448"]);
		assert!(!shared.discover && !shared.announce);
		let snapshot = config.snapshot();
		assert_eq!(snapshot.listen_endpoint.as_ref(), shared.listen.first());
		assert_eq!(snapshot.connect_endpoints, shared.connect);
	}

	#[test]
	fn invalid_and_duplicate_connect_endpoints_are_rejected() {
		let unspecified = UnmfzTransportConf {
			connect: vec![UnmfzConnectConf {
				enabled: true,
				ip: "0.0.0.0".parse().unwrap(),
				port: DEFAULT_UNMFZ_TCP_PORT,
			}],
			..Default::default()
		};
		assert!(unspecified.validate().unwrap_err().to_string().contains("destination IP"));

		let endpoint = UnmfzConnectConf {
			enabled: true,
			ip: "192.0.2.10".parse().unwrap(),
			port: DEFAULT_UNMFZ_TCP_PORT,
		};
		let duplicate = UnmfzTransportConf {
			connect: vec![endpoint.clone(), endpoint],
			..Default::default()
		};
		assert!(duplicate.validate().unwrap_err().to_string().contains("duplicates"));
	}

	#[test]
	fn runtime_clones_share_one_lazy_session_slot_without_opening_a_socket() {
		let runtime = UnmfzTransportRuntime::default();
		let cloned = runtime.clone();
		assert!(Arc::ptr_eq(&runtime.session, &cloned.session));
		assert!(runtime.session.lock().unwrap().is_none());
	}
}
