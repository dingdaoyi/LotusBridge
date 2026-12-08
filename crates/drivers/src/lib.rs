//! Southbound drivers and northbound sinks.
//!
//! Each protocol driver implements [`Protocol`] (one instance per protocol name) and yields
//! per-device [`Session`]s. Everything protocol-specific — addresses, decoding rules, device
//! config shape — is owned by the driver and described to the UI through [`ProtocolMeta`].
pub mod sinks;

#[cfg(feature = "exec")]
pub mod exec;
#[cfg(feature = "gpio")]
pub mod gpio;
#[cfg(feature = "modbus")]
pub mod modbus;
#[cfg(feature = "mqtt")]
pub mod mqtt;

use lotus_core::{Protocol, ProtocolMeta};
use std::{collections::BTreeMap, sync::Arc};

/// `Device.protocol` → driver. Immutable snapshot; rebuilt when the plugin table changes.
#[derive(Clone, Default)]
pub struct Registry(Arc<BTreeMap<String, Arc<dyn Protocol>>>);

impl Registry {
    pub fn new(protocols: impl IntoIterator<Item = Arc<dyn Protocol>>) -> Self {
        Self(Arc::new(
            protocols
                .into_iter()
                .map(|p| (p.meta().name.clone(), p))
                .collect(),
        ))
    }

    pub fn get(&self, name: &str) -> Option<Arc<dyn Protocol>> {
        self.0.get(name).cloned()
    }

    pub fn metas(&self) -> Vec<&ProtocolMeta> {
        self.0.values().map(|p| p.meta()).collect()
    }
}

/// Compile-time builtin protocols, each behind a cargo feature.
pub fn builtin_protocols() -> Vec<Arc<dyn Protocol>> {
    let mut v: Vec<Arc<dyn Protocol>> = Vec::new();
    #[cfg(feature = "modbus")]
    {
        v.push(Arc::new(modbus::ModbusTcp::new()));
        v.push(Arc::new(modbus::ModbusRtu::new()));
    }
    #[cfg(feature = "mqtt")]
    v.push(Arc::new(mqtt::MqttProtocol::new()));
    #[cfg(feature = "gpio")]
    v.push(Arc::new(gpio::GpioProtocol::new()));
    v
}
