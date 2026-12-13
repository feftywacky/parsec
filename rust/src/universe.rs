//! Asset registry: coin name <-> asset id, where the id is the coin's index in
//! `meta.universe`. Shared between the sockets and the fetch tasks; swapped whole on refresh.
use crate::codec::info::Meta;
use crate::ffi::types::PC_ASSET_NONE;
use std::collections::HashMap;
use std::sync::{Arc, RwLock};

#[derive(Debug, Clone)]
pub struct AssetInfo {
    pub name: String,
    pub sz_decimals: u8,
    pub max_leverage: u32,
    pub only_isolated: bool,
    pub is_delisted: bool,
}

#[derive(Debug, Default)]
struct Registry {
    by_index: Vec<AssetInfo>,
    by_name: HashMap<String, u32>,
}

#[derive(Debug, Clone, Default)]
pub struct SharedRegistry(Arc<RwLock<Registry>>);

impl SharedRegistry {
    pub fn set(&self, meta: &Meta) {
        let by_index: Vec<AssetInfo> = meta
            .universe
            .iter()
            .map(|entry| AssetInfo {
                name: entry.name.clone(),
                sz_decimals: entry.sz_decimals,
                max_leverage: entry.max_leverage,
                only_isolated: entry.isolated_only(),
                is_delisted: entry.is_delisted,
            })
            .collect();
        let by_name = by_index
            .iter()
            .enumerate()
            .map(|(i, info)| (info.name.clone(), i as u32))
            .collect();
        if let Ok(mut guard) = self.0.write() {
            *guard = Registry { by_index, by_name };
        }
    }

    /// The asset id for `coin`, or `PC_ASSET_NONE` when it is not a listed perp (spot pairs,
    /// builder-deployed markets) or `meta` has not loaded yet.
    pub fn index_of(&self, coin: &str) -> u32 {
        self.0
            .read()
            .ok()
            .and_then(|guard| guard.by_name.get(coin).copied())
            .unwrap_or(PC_ASSET_NONE)
    }

    pub fn info(&self, index: u32) -> Option<AssetInfo> {
        self.0.read().ok()?.by_index.get(index as usize).cloned()
    }

    pub fn len(&self) -> usize {
        self.0.read().map(|guard| guard.by_index.len()).unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
pub(crate) fn test_registry(names: &[&str]) -> SharedRegistry {
    use crate::codec::info::UniverseEntry;
    let registry = SharedRegistry::default();
    registry.set(&Meta {
        universe: names
            .iter()
            .map(|name| UniverseEntry {
                name: (*name).to_string(),
                sz_decimals: 5,
                max_leverage: 40,
                is_delisted: false,
                only_isolated: false,
                margin_mode: None,
            })
            .collect(),
    });
    registry
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_universe_positions_and_clones_share_updates() {
        let shared = SharedRegistry::default();
        let clone = shared.clone();
        assert_eq!(clone.index_of("BTC"), PC_ASSET_NONE);
        assert!(clone.is_empty());

        let path = format!("{}/../tests/fixtures/info/meta.json", env!("CARGO_MANIFEST_DIR"));
        let meta: Meta = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        shared.set(&meta);

        let btc = meta.universe.iter().position(|u| u.name == "BTC").unwrap() as u32;
        assert_eq!(clone.index_of("BTC"), btc);
        assert_eq!(clone.info(btc).unwrap().sz_decimals, 5);
        assert_eq!(clone.index_of("@107"), PC_ASSET_NONE);
        assert_eq!(clone.len(), meta.universe.len());
        assert!(clone.info(clone.index_of("MATIC")).unwrap().is_delisted);
        assert!(clone.info(clone.index_of("UNIBOT")).unwrap().only_isolated);
        assert!(!clone.info(btc).unwrap().only_isolated);
    }
}
