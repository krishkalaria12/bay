//! Phone ↔ computer sync through Bay's relay: the chain's keys and sealed files, the recovery phrase, pairing by
//! code, and the relay transport. The keys, sealed files and recovery phrase are bay-sync's, shared with
//! the desktops.

pub mod canon;
pub mod hlc;
pub mod http;
pub mod order;
pub mod pairing;
pub mod phone;
pub mod scope;
pub mod service;
pub mod tab_search;
pub mod transport;

#[cfg(test)]
mod scope_tests;
#[cfg(any(test, feature = "stand-in"))]
pub mod stand_in;
