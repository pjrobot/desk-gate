//! The Windows [`Enforcer`]: filters in the Windows Filtering Platform, added
//! from user mode through the Base Filtering Engine. No driver.
//!
//! Everything is in desk-gate's own sublayer, under its own provider, at the
//! layer where an inbound connection is accepted
//! (`FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V4` and `_V6`). Each filter matches TCP
//! to a gated port from a gated source address. There are four kinds:
//!
//! - **block**, persistent: there from the moment it is loaded until it is
//!   removed, across restarts of the engine and of the machine. It refuses
//!   the gated clients whenever nothing above it lets them in.
//! - **boot**, the same filter marked boot-time, which the network stack
//!   enforces from its own start until the engine is up and the persistent
//!   one takes over.
//! - **permit**, at a higher weight, added in a *dynamic session*. It is
//!   there while the gate is open.
//! - **drain**, like permit but matching only the re-authorisation of a
//!   connection that already exists. It is there while the gate is open and
//!   for the drain time after it shuts, so that taking the permit away
//!   refuses new connections and leaves established ones alone until the
//!   drain is over.
//!
//! The filters of a dynamic session are deleted by Windows when the session
//! ends, and a session ends when its process does. So the gate is open only
//! while a live daemon holds it open: killed, crashed or stopped, the permit
//! and the drain go with it and the block is what is left. A daemon that
//! hangs does not exit, so a watchdog thread does the same from inside: when
//! [`hold_open`](Enforcer::hold_open) has not been called for `open_ttl` it
//! removes the permit, and when the drain time has run out it ends the
//! session.
//!
//! A block in this sublayer cannot be overridden by another sublayer's
//! permit (Windows Firewall's, say), and a permit here does not override
//! another sublayer's block: desk-gate only ever takes access away.
//!
//! Not done yet: gating by local user, and telling both ends of a connection
//! at once when it is cut (it is cut at its next packet).

use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError, Weak};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    FWP_E_ALREADY_EXISTS, FWP_E_FILTER_NOT_FOUND, FWP_E_PROVIDER_NOT_FOUND,
    FWP_E_SUBLAYER_NOT_FOUND, HANDLE,
};
use windows_sys::Win32::NetworkManagement::WindowsFilteringPlatform::{
    FWP_ACTION_BLOCK, FWP_ACTION_PERMIT, FWP_BYTE_ARRAY16, FWP_BYTE_ARRAY16_TYPE,
    FWP_CONDITION_FLAG_IS_REAUTHORIZE, FWP_CONDITION_VALUE0, FWP_CONDITION_VALUE0_0,
    FWP_MATCH_EQUAL, FWP_MATCH_FLAGS_ALL_SET, FWP_UINT8, FWP_UINT16, FWP_UINT32, FWP_UINT64,
    FWP_VALUE0, FWP_VALUE0_0, FWPM_CONDITION_FLAGS, FWPM_CONDITION_IP_LOCAL_PORT,
    FWPM_CONDITION_IP_PROTOCOL, FWPM_CONDITION_IP_REMOTE_ADDRESS, FWPM_DISPLAY_DATA0,
    FWPM_FILTER_CONDITION0, FWPM_FILTER_FLAG_BOOTTIME, FWPM_FILTER_FLAG_PERSISTENT, FWPM_FILTER0,
    FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V4, FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V6,
    FWPM_PROVIDER_FLAG_PERSISTENT, FWPM_PROVIDER0, FWPM_SESSION_FLAG_DYNAMIC, FWPM_SESSION0,
    FWPM_SUBLAYER_FLAG_PERSISTENT, FWPM_SUBLAYER0, FwpmEngineClose0, FwpmEngineOpen0,
    FwpmFilterAdd0, FwpmFilterDeleteByKey0, FwpmFilterGetByKey0, FwpmFreeMemory0, FwpmProviderAdd0,
    FwpmProviderDeleteByKey0, FwpmProviderGetByKey0, FwpmSubLayerAdd0, FwpmSubLayerDeleteByKey0,
    FwpmSubLayerGetByKey0, FwpmTransactionAbort0, FwpmTransactionBegin0, FwpmTransactionCommit0,
};
use windows_sys::Win32::System::Rpc::RPC_C_AUTHN_DEFAULT;
use windows_sys::core::GUID;

use super::{describe, tcp, wide};
use crate::platform::{BackendError, Enforcer, Result};
use crate::ruleset::Gate;

/// TCP's number in the IP header.
const TCP: u8 = 6;

/// The weight ranges (0 to 15) the filters ask for. The engine orders
/// filters in a higher range before every filter in a lower one, whatever
/// their conditions, so a permit is always looked at before the block.
const BLOCK_WEIGHT: u8 = 1;
const PERMIT_WEIGHT: u8 = 14;

/// Where desk-gate's sublayer sits among the others. Any value works: a
/// block is final wherever it is made.
const SUBLAYER_WEIGHT: u16 = 0x8000;

/// How often the watchdog looks.
const WATCH_EVERY: Duration = Duration::from_millis(250);

/// The identifiers of desk-gate's objects in the engine. They are fixed, so
/// that a daemon finds and replaces what an earlier one left, and so that
/// what is installed can be listed and removed by name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Keys {
    base: u128,
}

impl Keys {
    /// The objects of an installed desk-gate.
    pub const fn installed() -> Self {
        Self {
            base: 0x23ff_fecc_ac94_493c_837d_f4c3_d590_c200,
        }
    }

    /// A second set, so that the tests can add and remove real filters on a
    /// machine where desk-gate is installed without touching its own.
    pub const fn for_tests() -> Self {
        Self {
            base: 0x9dfe_ff8e_d236_4750_8e9e_4725_a150_2500,
        }
    }

    const fn key(self, index: u128) -> GUID {
        GUID::from_u128(self.base + index)
    }

    const fn provider(self) -> GUID {
        self.key(0)
    }

    const fn sublayer(self) -> GUID {
        self.key(1)
    }

    fn filter(self, kind: Kind, family: Family) -> GUID {
        let kind = match kind {
            Kind::Block => 0x10,
            Kind::Boot => 0x20,
            Kind::Permit => 0x30,
            Kind::Drain => 0x40,
        };
        let family = match family {
            Family::V4 => 4,
            Family::V6 => 6,
        };
        self.key(kind + family)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Family {
    V4,
    V6,
}

const FAMILIES: [Family; 2] = [Family::V4, Family::V6];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Block,
    Boot,
    Permit,
    Drain,
}

/// The kinds that stay when the daemon is gone, and the ones that go.
const STANDING: [Kind; 2] = [Kind::Block, Kind::Boot];
const HELD: [Kind; 2] = [Kind::Permit, Kind::Drain];

/// The gated sources of one address family.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Sources {
    V4(Vec<Ipv4Addr>),
    V6(Vec<Ipv6Addr>),
}

/// One filter, as plain values: what [`Engine::add_filter`] turns into the
/// structure the engine takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FilterSpec {
    pub(crate) kind: Kind,
    pub(crate) ports: Vec<u16>,
    pub(crate) sources: Sources,
}

impl FilterSpec {
    pub(crate) fn family(&self) -> Family {
        match self.sources {
            Sources::V4(_) => Family::V4,
            Sources::V6(_) => Family::V6,
        }
    }

    fn name(&self) -> &'static str {
        match self.kind {
            Kind::Block => "desk-gate: block the gated clients",
            Kind::Boot => "desk-gate: block the gated clients (boot-time)",
            Kind::Permit => "desk-gate: the gate is open",
            Kind::Drain => "desk-gate: established connections may finish",
        }
    }

    fn permits(&self) -> bool {
        matches!(self.kind, Kind::Permit | Kind::Drain)
    }

    pub(crate) fn weight(&self) -> u8 {
        if self.permits() {
            PERMIT_WEIGHT
        } else {
            BLOCK_WEIGHT
        }
    }

    fn flags(&self) -> u32 {
        match self.kind {
            Kind::Block => FWPM_FILTER_FLAG_PERSISTENT,
            Kind::Boot => FWPM_FILTER_FLAG_BOOTTIME,
            Kind::Permit | Kind::Drain => 0,
        }
    }
}

/// The filters of `kinds` for `gate`: one per kind and address family that
/// has gated sources. A family with none gets no filter at all, since a
/// filter with no source condition would match everyone.
pub(crate) fn filters(gate: &Gate, kinds: &[Kind]) -> Vec<FilterSpec> {
    let mut specs = Vec::new();
    for sources in [Sources::V4(gate.v4.clone()), Sources::V6(gate.v6.clone())] {
        let empty = match &sources {
            Sources::V4(addresses) => addresses.is_empty(),
            Sources::V6(addresses) => addresses.is_empty(),
        };
        if empty || gate.ports.is_empty() {
            continue;
        }
        for kind in kinds {
            specs.push(FilterSpec {
                kind: *kind,
                ports: gate.ports.clone(),
                sources: sources.clone(),
            });
        }
    }
    specs
}

fn failed(what: &str, status: u32) -> BackendError {
    BackendError::new(format!("{what}: {}", describe(status)))
}

/// A condition on a value that fits in the structure itself.
fn condition(
    field: GUID,
    match_type: i32,
    value_type: i32,
    value: FWP_CONDITION_VALUE0_0,
) -> FWPM_FILTER_CONDITION0 {
    FWPM_FILTER_CONDITION0 {
        fieldKey: field,
        matchType: match_type,
        conditionValue: FWP_CONDITION_VALUE0 {
            r#type: value_type,
            Anonymous: value,
        },
    }
}

/// What a filter in the engine says about itself, read back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Installed {
    pub(crate) persistent: bool,
    pub(crate) boot_time: bool,
    pub(crate) permits: bool,
    pub(crate) in_own_sublayer: bool,
    /// The weight the engine gave it within the sublayer.
    pub(crate) weight: u64,
    pub(crate) tcp_only: bool,
    pub(crate) ports: Vec<u16>,
    pub(crate) v4: Vec<Ipv4Addr>,
    pub(crate) v6: Vec<Ipv6Addr>,
    pub(crate) reauthorised_only: bool,
    /// Conditions that are none of the above. There should be none.
    pub(crate) other_conditions: usize,
}

fn same(a: &GUID, b: &GUID) -> bool {
    (a.data1, a.data2, a.data3, a.data4) == (b.data1, b.data2, b.data3, b.data4)
}

/// A session with the Base Filtering Engine.
struct Engine {
    handle: HANDLE,
}

// SAFETY: the handle is an RPC context handle to the engine's service, not a
// pointer into this thread's memory, and may be used from any thread. It is
// only ever used by one at a time: the enforcer keeps it behind a mutex.
#[allow(unsafe_code)]
unsafe impl Send for Engine {}

impl Drop for Engine {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: the handle came open from FwpmEngineOpen0, this is its
        // only owner, and nothing uses it after the drop. Closing ends the
        // session, and with it any transaction and every dynamic object.
        unsafe {
            FwpmEngineClose0(self.handle);
        }
    }
}

impl Engine {
    /// Opens a session. What a `dynamic` one adds is deleted by Windows when
    /// the session ends, however it ends.
    #[allow(unsafe_code)]
    fn open(dynamic: bool) -> Result<Self> {
        let mut name = wide("desk-gate");
        let session = FWPM_SESSION0 {
            displayData: FWPM_DISPLAY_DATA0 {
                name: name.as_mut_ptr(),
                description: std::ptr::null_mut(),
            },
            flags: if dynamic {
                FWPM_SESSION_FLAG_DYNAMIC
            } else {
                0
            },
            ..FWPM_SESSION0::default()
        };
        let mut handle: HANDLE = std::ptr::null_mut();
        // SAFETY: `session` and the name it points at live until the call
        // returns; the server name and the credentials may be null (this
        // machine, this process's own); `handle` receives the session.
        let status = unsafe {
            FwpmEngineOpen0(
                std::ptr::null(),
                RPC_C_AUTHN_DEFAULT as u32,
                std::ptr::null(),
                &session,
                &mut handle,
            )
        };
        if status != 0 {
            return Err(failed("can't reach the Base Filtering Engine", status));
        }
        Ok(Self { handle })
    }

    /// Runs `work` as one transaction: all of it takes effect, or none.
    #[allow(unsafe_code)]
    fn transaction(&self, work: impl FnOnce() -> Result<()>) -> Result<()> {
        // SAFETY: the handle is an open session; these three take nothing
        // else. A session has one transaction at a time, and the mutex
        // around the engine keeps it to that.
        unsafe {
            let status = FwpmTransactionBegin0(self.handle, 0);
            if status != 0 {
                return Err(failed("can't begin a firewall transaction", status));
            }
            match work() {
                Ok(()) => match FwpmTransactionCommit0(self.handle) {
                    0 => Ok(()),
                    status => {
                        FwpmTransactionAbort0(self.handle);
                        Err(failed("can't commit the firewall transaction", status))
                    }
                },
                Err(e) => {
                    FwpmTransactionAbort0(self.handle);
                    Err(e)
                }
            }
        }
    }

    /// Adds desk-gate's provider, unless it is there.
    #[allow(unsafe_code)]
    fn add_provider(&self, keys: Keys) -> Result<()> {
        let mut name = wide("desk-gate");
        let mut description =
            wide("Keeps automated clients off this machine's GPU services while it is in use");
        let provider = FWPM_PROVIDER0 {
            providerKey: keys.provider(),
            displayData: FWPM_DISPLAY_DATA0 {
                name: name.as_mut_ptr(),
                description: description.as_mut_ptr(),
            },
            flags: FWPM_PROVIDER_FLAG_PERSISTENT,
            ..FWPM_PROVIDER0::default()
        };
        // SAFETY: `provider` and the strings it points at live until the
        // call returns; a null security descriptor means the default one.
        match unsafe { FwpmProviderAdd0(self.handle, &provider, std::ptr::null_mut()) } {
            0 => Ok(()),
            status if status == FWP_E_ALREADY_EXISTS as u32 => Ok(()),
            status => Err(failed("can't add the firewall provider", status)),
        }
    }

    /// Adds desk-gate's sublayer, unless it is there.
    #[allow(unsafe_code)]
    fn add_sublayer(&self, keys: Keys) -> Result<()> {
        let mut name = wide("desk-gate");
        let mut provider = keys.provider();
        let sublayer = FWPM_SUBLAYER0 {
            subLayerKey: keys.sublayer(),
            displayData: FWPM_DISPLAY_DATA0 {
                name: name.as_mut_ptr(),
                description: std::ptr::null_mut(),
            },
            flags: FWPM_SUBLAYER_FLAG_PERSISTENT,
            providerKey: &mut provider,
            weight: SUBLAYER_WEIGHT,
            ..FWPM_SUBLAYER0::default()
        };
        // SAFETY: `sublayer` and what it points at (the name, the provider's
        // key) live until the call returns.
        match unsafe { FwpmSubLayerAdd0(self.handle, &sublayer, std::ptr::null_mut()) } {
            0 => Ok(()),
            status if status == FWP_E_ALREADY_EXISTS as u32 => Ok(()),
            status => Err(failed("can't add the firewall sublayer", status)),
        }
    }

    /// Adds the filter `spec` describes.
    #[allow(unsafe_code)]
    fn add_filter(&self, keys: Keys, spec: &FilterSpec) -> Result<()> {
        let family = spec.family();
        let mut name = wide(spec.name());
        let mut provider = keys.provider();
        // IPv6 addresses are passed by pointer: these must outlive the call.
        let mut v6: Vec<FWP_BYTE_ARRAY16> = match &spec.sources {
            Sources::V6(addresses) => addresses
                .iter()
                .map(|address| FWP_BYTE_ARRAY16 {
                    byteArray16: address.octets(),
                })
                .collect(),
            Sources::V4(_) => Vec::new(),
        };
        // Conditions on different fields must all hold; consecutive
        // conditions on one field are alternatives. So: TCP, and one of the
        // ports, and one of the sources.
        let mut conditions = vec![condition(
            FWPM_CONDITION_IP_PROTOCOL,
            FWP_MATCH_EQUAL,
            FWP_UINT8,
            FWP_CONDITION_VALUE0_0 { uint8: TCP },
        )];
        for port in &spec.ports {
            conditions.push(condition(
                FWPM_CONDITION_IP_LOCAL_PORT,
                FWP_MATCH_EQUAL,
                FWP_UINT16,
                FWP_CONDITION_VALUE0_0 { uint16: *port },
            ));
        }
        if let Sources::V4(addresses) = &spec.sources {
            for address in addresses {
                conditions.push(condition(
                    FWPM_CONDITION_IP_REMOTE_ADDRESS,
                    FWP_MATCH_EQUAL,
                    FWP_UINT32,
                    // The engine takes IPv4 addresses in host byte order.
                    FWP_CONDITION_VALUE0_0 {
                        uint32: u32::from(*address),
                    },
                ));
            }
        }
        for address in &mut v6 {
            conditions.push(condition(
                FWPM_CONDITION_IP_REMOTE_ADDRESS,
                FWP_MATCH_EQUAL,
                FWP_BYTE_ARRAY16_TYPE,
                FWP_CONDITION_VALUE0_0 {
                    byteArray16: address,
                },
            ));
        }
        if spec.kind == Kind::Drain {
            conditions.push(condition(
                FWPM_CONDITION_FLAGS,
                FWP_MATCH_FLAGS_ALL_SET,
                FWP_UINT32,
                FWP_CONDITION_VALUE0_0 {
                    uint32: FWP_CONDITION_FLAG_IS_REAUTHORIZE,
                },
            ));
        }
        let mut filter = FWPM_FILTER0 {
            filterKey: keys.filter(spec.kind, family),
            displayData: FWPM_DISPLAY_DATA0 {
                name: name.as_mut_ptr(),
                description: std::ptr::null_mut(),
            },
            flags: spec.flags(),
            providerKey: &mut provider,
            layerKey: match family {
                Family::V4 => FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V4,
                Family::V6 => FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V6,
            },
            subLayerKey: keys.sublayer(),
            weight: FWP_VALUE0 {
                r#type: FWP_UINT8,
                Anonymous: FWP_VALUE0_0 {
                    uint8: spec.weight(),
                },
            },
            numFilterConditions: conditions.len() as u32,
            filterCondition: conditions.as_mut_ptr(),
            ..FWPM_FILTER0::default()
        };
        filter.action.r#type = if spec.permits() {
            FWP_ACTION_PERMIT
        } else {
            FWP_ACTION_BLOCK
        };
        // SAFETY: `filter` and everything it points at (the name, the
        // provider's key, the conditions, and the IPv6 addresses the
        // conditions point at) are locals that live until the call returns,
        // and the engine copies what it keeps. The count matches the array.
        let status = unsafe {
            FwpmFilterAdd0(
                self.handle,
                &filter,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if status != 0 {
            return Err(failed(
                &format!("can't add the firewall filter '{}'", spec.name()),
                status,
            ));
        }
        Ok(())
    }

    /// Deletes the filter with this key. One that is not there is not an
    /// error.
    #[allow(unsafe_code)]
    fn delete_filter(&self, key: &GUID) -> Result<()> {
        // SAFETY: `key` is a live GUID, read during the call.
        match unsafe { FwpmFilterDeleteByKey0(self.handle, key) } {
            0 => Ok(()),
            status if status == FWP_E_FILTER_NOT_FOUND as u32 => Ok(()),
            status => Err(failed("can't delete a firewall filter", status)),
        }
    }

    /// Deletes desk-gate's sublayer and provider, which must be empty.
    #[allow(unsafe_code)]
    fn delete_sublayer_and_provider(&self, keys: Keys) -> Result<()> {
        // SAFETY: the keys are live GUIDs, read during the calls.
        unsafe {
            match FwpmSubLayerDeleteByKey0(self.handle, &keys.sublayer()) {
                0 => {}
                status if status == FWP_E_SUBLAYER_NOT_FOUND as u32 => {}
                status => return Err(failed("can't delete the firewall sublayer", status)),
            }
            match FwpmProviderDeleteByKey0(self.handle, &keys.provider()) {
                0 => Ok(()),
                status if status == FWP_E_PROVIDER_NOT_FOUND as u32 => Ok(()),
                status => Err(failed("can't delete the firewall provider", status)),
            }
        }
    }

    /// Reads back the filter with this key, or `None` if there is none.
    #[allow(unsafe_code)]
    fn filter(&self, keys: Keys, key: &GUID) -> Result<Option<Installed>> {
        let mut found: *mut FWPM_FILTER0 = std::ptr::null_mut();
        // SAFETY: on success `found` points at a filter the engine
        // allocated, whose condition array has `numFilterConditions`
        // entries and whose pointers (the weight, the IPv6 addresses) are
        // valid until it is freed with FwpmFreeMemory0. Each union member is
        // read only after its type tag says it is the live one.
        unsafe {
            match FwpmFilterGetByKey0(self.handle, key, &mut found) {
                0 => {}
                status if status == FWP_E_FILTER_NOT_FOUND as u32 => return Ok(None),
                status => return Err(failed("can't read a firewall filter", status)),
            }
            let filter = &*found;
            let mut installed = Installed {
                persistent: filter.flags & FWPM_FILTER_FLAG_PERSISTENT != 0,
                boot_time: filter.flags & FWPM_FILTER_FLAG_BOOTTIME != 0,
                permits: filter.action.r#type == FWP_ACTION_PERMIT,
                in_own_sublayer: same(&filter.subLayerKey, &keys.sublayer()),
                weight: if filter.effectiveWeight.r#type == FWP_UINT64
                    && !filter.effectiveWeight.Anonymous.uint64.is_null()
                {
                    *filter.effectiveWeight.Anonymous.uint64
                } else {
                    0
                },
                tcp_only: false,
                ports: Vec::new(),
                v4: Vec::new(),
                v6: Vec::new(),
                reauthorised_only: false,
                other_conditions: 0,
            };
            let conditions = if filter.filterCondition.is_null() {
                &[][..]
            } else {
                std::slice::from_raw_parts(
                    filter.filterCondition,
                    filter.numFilterConditions as usize,
                )
            };
            for condition in conditions {
                let value = &condition.conditionValue;
                let equal = condition.matchType == FWP_MATCH_EQUAL;
                if same(&condition.fieldKey, &FWPM_CONDITION_IP_PROTOCOL)
                    && equal
                    && value.r#type == FWP_UINT8
                {
                    installed.tcp_only = value.Anonymous.uint8 == TCP;
                } else if same(&condition.fieldKey, &FWPM_CONDITION_IP_LOCAL_PORT)
                    && equal
                    && value.r#type == FWP_UINT16
                {
                    installed.ports.push(value.Anonymous.uint16);
                } else if same(&condition.fieldKey, &FWPM_CONDITION_IP_REMOTE_ADDRESS)
                    && equal
                    && value.r#type == FWP_UINT32
                {
                    installed.v4.push(Ipv4Addr::from(value.Anonymous.uint32));
                } else if same(&condition.fieldKey, &FWPM_CONDITION_IP_REMOTE_ADDRESS)
                    && equal
                    && value.r#type == FWP_BYTE_ARRAY16_TYPE
                    && !value.Anonymous.byteArray16.is_null()
                {
                    installed
                        .v6
                        .push(Ipv6Addr::from((*value.Anonymous.byteArray16).byteArray16));
                } else if same(&condition.fieldKey, &FWPM_CONDITION_FLAGS)
                    && condition.matchType == FWP_MATCH_FLAGS_ALL_SET
                    && value.r#type == FWP_UINT32
                    && value.Anonymous.uint32 == FWP_CONDITION_FLAG_IS_REAUTHORIZE
                {
                    installed.reauthorised_only = true;
                } else {
                    installed.other_conditions += 1;
                }
            }
            FwpmFreeMemory0(std::ptr::addr_of_mut!(found).cast());
            Ok(Some(installed))
        }
    }

    /// Whether desk-gate's sublayer and its provider are in the engine.
    #[allow(unsafe_code)]
    fn containers(&self, keys: Keys) -> Result<(bool, bool)> {
        let mut sublayer: *mut FWPM_SUBLAYER0 = std::ptr::null_mut();
        let mut provider: *mut FWPM_PROVIDER0 = std::ptr::null_mut();
        // SAFETY: the keys are live GUIDs, read during the calls. On
        // success each pointer receives memory the engine allocated, which
        // is not read and is freed with FwpmFreeMemory0.
        unsafe {
            let has_sublayer =
                match FwpmSubLayerGetByKey0(self.handle, &keys.sublayer(), &mut sublayer) {
                    0 => {
                        FwpmFreeMemory0(std::ptr::addr_of_mut!(sublayer).cast());
                        true
                    }
                    status if status == FWP_E_SUBLAYER_NOT_FOUND as u32 => false,
                    status => return Err(failed("can't read the firewall sublayer", status)),
                };
            let has_provider =
                match FwpmProviderGetByKey0(self.handle, &keys.provider(), &mut provider) {
                    0 => {
                        FwpmFreeMemory0(std::ptr::addr_of_mut!(provider).cast());
                        true
                    }
                    status if status == FWP_E_PROVIDER_NOT_FOUND as u32 => false,
                    status => return Err(failed("can't read the firewall provider", status)),
                };
            Ok((has_sublayer, has_provider))
        }
    }

    /// Fails unless every standing filter `gate` calls for is in the engine.
    /// Something else with the rights can delete them, and then nothing is
    /// blocked; the daemon loads them again when told.
    fn check_standing(&self, gate: &Gate, keys: Keys) -> Result<()> {
        for spec in filters(gate, &STANDING) {
            if self
                .filter(keys, &keys.filter(spec.kind, spec.family()))?
                .is_none()
            {
                return Err(BackendError::new(format!(
                    "the firewall filter '{}' is gone",
                    spec.name()
                )));
            }
        }
        Ok(())
    }
}

/// Puts the standing filters for `gate` in place, replacing any that are
/// there. Nothing is let in by this: it is the blocked state.
pub fn install(gate: &Gate, keys: Keys) -> Result<()> {
    let engine = Engine::open(false)?;
    engine.transaction(|| {
        for kind in STANDING {
            for family in FAMILIES {
                engine.delete_filter(&keys.filter(kind, family))?;
            }
        }
        engine.add_provider(keys)?;
        engine.add_sublayer(keys)?;
        for spec in filters(gate, &STANDING) {
            engine.add_filter(keys, &spec)?;
        }
        Ok(())
    })
}

/// Removes everything desk-gate has in the engine: the filters, the sublayer
/// and the provider. For uninstalling. After it nobody is gated.
pub fn remove(keys: Keys) -> Result<()> {
    let engine = Engine::open(false)?;
    engine.transaction(|| {
        for kind in [Kind::Permit, Kind::Drain, Kind::Block, Kind::Boot] {
            for family in FAMILIES {
                engine.delete_filter(&keys.filter(kind, family))?;
            }
        }
        engine.delete_sublayer_and_provider(keys)
    })
}

/// What desk-gate has in the engine at this moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Present {
    /// The filters that refuse the gated clients, boot-time twins included.
    pub blocking: usize,
    /// The filters that let them in: there while a daemon holds the gate
    /// open, and for the drain time after.
    pub permitting: usize,
    pub sublayer: bool,
    pub provider: bool,
}

impl Present {
    /// Nothing of desk-gate's is left: what uninstalling must end with.
    pub fn nothing(&self) -> bool {
        *self == Self::default()
    }
}

impl std::fmt::Display for Present {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.nothing() {
            return f.write_str("nothing of desk-gate's is loaded");
        }
        write!(
            f,
            "{} blocking and {} permitting filters, sublayer {}, provider {}",
            self.blocking,
            self.permitting,
            if self.sublayer { "present" } else { "absent" },
            if self.provider { "present" } else { "absent" }
        )
    }
}

/// Looks for everything desk-gate could have in the engine, and changes
/// nothing. Reading the filters needs an administrator's rights.
pub fn present(keys: Keys) -> Result<Present> {
    let engine = Engine::open(false)?;
    let mut present = Present::default();
    for family in FAMILIES {
        for kind in STANDING {
            if engine.filter(keys, &keys.filter(kind, family))?.is_some() {
                present.blocking += 1;
            }
        }
        for kind in HELD {
            if engine.filter(keys, &keys.filter(kind, family))?.is_some() {
                present.permitting += 1;
            }
        }
    }
    (present.sublayer, present.provider) = engine.containers(keys)?;
    Ok(present)
}

/// The dynamic session, and what the daemon last asked of it.
struct Live {
    /// Open while the permit or the drain filters exist.
    session: Option<Engine>,
    /// The permit filters are in the session: the gate is open.
    permitting: bool,
    /// When `hold_open` was last called.
    held: Instant,
    /// When the drain filters are to go, once the permit has.
    drain_until: Option<Instant>,
}

impl Live {
    fn shut(&mut self) {
        self.session = None;
        self.permitting = false;
        self.drain_until = None;
    }

    /// Takes the permit away and leaves the drain filters for `drain`. If
    /// the permit can't be taken away the whole session goes: shut early is
    /// better than left open.
    fn stop_permitting(&mut self, gate: &Gate, keys: Keys, drain: Duration) {
        let Some(engine) = &self.session else {
            return;
        };
        if self.permitting {
            let removed = engine.transaction(|| {
                for spec in filters(gate, &[Kind::Permit]) {
                    engine.delete_filter(&keys.filter(spec.kind, spec.family()))?;
                }
                Ok(())
            });
            if removed.is_err() {
                self.shut();
                return;
            }
            self.permitting = false;
        }
        self.drain_until = Some(Instant::now() + drain);
    }

    /// What the watchdog does when the daemon has stopped calling: the
    /// permit goes when it has not been renewed for `ttl`, and the drain
    /// filters go when their time is up.
    fn lapse(&mut self, gate: &Gate, keys: Keys, ttl: Duration, drain: Duration) {
        if self.session.is_none() {
            return;
        }
        if self.permitting && self.held.elapsed() > ttl {
            self.stop_permitting(gate, keys, drain);
        }
        if !self.permitting && self.drain_until.is_none_or(|until| Instant::now() >= until) {
            self.shut();
        }
    }
}

/// The gate, as filters in the Windows Filtering Platform.
pub struct WfpEnforcer {
    gate: Gate,
    keys: Keys,
    live: Arc<Mutex<Live>>,
}

impl WfpEnforcer {
    /// An enforcer for `gate` and the thread that shuts the gate if this
    /// stops being told to hold it open. Nothing is changed until
    /// [`load_blocked`](Enforcer::load_blocked).
    pub fn new(gate: Gate, keys: Keys) -> Result<Self> {
        let live = Arc::new(Mutex::new(Live {
            session: None,
            permitting: false,
            held: Instant::now(),
            drain_until: None,
        }));
        let watched = Arc::downgrade(&live);
        let watched_gate = gate.clone();
        std::thread::Builder::new()
            .name("gate watchdog".to_string())
            .spawn(move || watch(&watched, &watched_gate, keys))
            .map_err(|e| BackendError::new(format!("can't start the gate's watchdog: {e}")))?;
        Ok(Self { gate, keys, live })
    }

    fn live(&self) -> MutexGuard<'_, Live> {
        // A thread that panicked with the lock left the fields as they
        // were; the session itself is still whatever Windows says it is.
        self.live
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// The watchdog: shuts the gate when the daemon stops renewing it. It ends
/// when the enforcer is dropped.
fn watch(live: &Weak<Mutex<Live>>, gate: &Gate, keys: Keys) {
    let ttl = Duration::from_secs(gate.open_ttl);
    let drain = Duration::from_secs(gate.drain_seconds);
    let mut busy_since: Option<Instant> = None;
    loop {
        std::thread::sleep(WATCH_EVERY);
        let Some(live) = live.upgrade() else {
            return;
        };
        match live.try_lock() {
            Ok(mut live) => {
                busy_since = None;
                live.lapse(gate, keys, ttl, drain);
            }
            Err(TryLockError::Poisoned(poisoned)) => {
                busy_since = None;
                poisoned.into_inner().lapse(gate, keys, ttl, drain);
            }
            Err(TryLockError::WouldBlock) => {
                // The lock is held for the length of a call into the engine.
                // Held at every look for longer than an allow lasts, that
                // call is not coming back, and the session can't be ended
                // from here while it is in use. Ending the process ends it:
                // Windows then deletes the permit.
                let since = *busy_since.get_or_insert_with(Instant::now);
                if since.elapsed() > ttl {
                    eprintln!(
                        "desk-gate: the firewall has not answered for {}s; stopping so that the gate shuts",
                        since.elapsed().as_secs()
                    );
                    std::process::abort();
                }
            }
        }
    }
}

impl Enforcer for WfpEnforcer {
    fn load_blocked(&mut self) -> Result<()> {
        let mut live = self.live();
        live.shut();
        install(&self.gate, self.keys)
    }

    fn regate(&mut self, gate: Gate) -> Result<()> {
        // The watchdog has the old gate's times, so there is a new one; the
        // old one ends when what it watches is dropped. The standing filters
        // are left: until the new ones replace them, the old clients stay
        // blocked.
        let fresh = Self::new(gate, self.keys)?;
        self.live().shut();
        *self = fresh;
        Ok(())
    }

    fn hold_open(&mut self) -> Result<()> {
        let mut live = self.live();
        let (gate, keys) = (&self.gate, self.keys);
        let engine = match live.session.take() {
            Some(engine) => engine,
            None => {
                live.shut();
                Engine::open(true)?
            }
        };
        let kinds: &[Kind] = match (live.permitting, live.drain_until) {
            (true, _) => &[],
            // The drain filters are still there from the last close.
            (false, Some(_)) => &[Kind::Permit],
            (false, None) => &HELD,
        };
        let opened = engine.check_standing(gate, keys).and_then(|()| {
            if kinds.is_empty() {
                // Open already: the call is the heartbeat.
                return Ok(());
            }
            engine.transaction(|| {
                for spec in filters(gate, kinds) {
                    engine.add_filter(keys, &spec)?;
                }
                Ok(())
            })
        });
        if let Err(e) = opened {
            // `engine` is dropped here, and its session with it: shut.
            live.shut();
            return Err(e);
        }
        live.session = Some(engine);
        live.permitting = true;
        live.held = Instant::now();
        live.drain_until = None;
        Ok(())
    }

    fn close(&mut self, drain: Duration) -> Result<()> {
        let mut live = self.live();
        if drain.is_zero() {
            live.shut();
        } else {
            live.stop_permitting(&self.gate, self.keys, drain);
        }
        match &live.session {
            Some(engine) => engine.check_standing(&self.gate, self.keys),
            None => Engine::open(false)?.check_standing(&self.gate, self.keys),
        }
    }

    fn connections(&mut self) -> Result<usize> {
        tcp::count(&self.gate)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn gate() -> Gate {
        Gate {
            ports: vec![11434, 8188],
            v4: vec![Ipv4Addr::new(192, 0, 2, 20), Ipv4Addr::new(192, 0, 2, 21)],
            v6: vec!["2001:db8::20".parse().unwrap()],
            uids: Vec::new(),
            open_ttl: 60,
            drain_seconds: 120,
        }
    }

    #[test]
    fn each_family_with_sources_gets_a_block_and_its_boot_time_twin() {
        let standing = filters(&gate(), &STANDING);
        let shape: Vec<(Kind, Family)> = standing.iter().map(|s| (s.kind, s.family())).collect();
        assert_eq!(
            shape,
            [
                (Kind::Block, Family::V4),
                (Kind::Boot, Family::V4),
                (Kind::Block, Family::V6),
                (Kind::Boot, Family::V6),
            ]
        );
        for spec in &standing {
            assert_eq!(spec.ports, [11434, 8188]);
            assert!(!spec.permits());
        }
        assert_eq!(standing[0].flags(), FWPM_FILTER_FLAG_PERSISTENT);
        assert_eq!(standing[1].flags(), FWPM_FILTER_FLAG_BOOTTIME);
    }

    /// A filter without a source condition would match every client there
    /// is: a family nobody is gated in must get no filter.
    #[test]
    fn a_family_with_no_sources_gets_no_filter() {
        let only_v4 = Gate {
            v6: Vec::new(),
            ..gate()
        };
        for kinds in [&STANDING[..], &HELD[..]] {
            let specs = filters(&only_v4, kinds);
            assert_eq!(specs.len(), 2);
            assert!(specs.iter().all(|spec| spec.family() == Family::V4));
        }
        let nobody = Gate {
            v4: Vec::new(),
            v6: Vec::new(),
            ..gate()
        };
        assert!(filters(&nobody, &STANDING).is_empty());
        assert!(filters(&nobody, &HELD).is_empty());
    }

    #[test]
    fn what_lets_clients_in_outweighs_the_block_and_is_never_persistent() {
        for spec in filters(&gate(), &HELD) {
            assert!(spec.permits());
            assert!(spec.weight() > BLOCK_WEIGHT);
            assert_eq!(spec.flags(), 0, "{:?} must die with its session", spec.kind);
        }
        for spec in filters(&gate(), &STANDING) {
            assert_eq!(spec.weight(), BLOCK_WEIGHT);
        }
    }

    #[test]
    fn every_object_has_its_own_key_and_the_tests_have_their_own_set() {
        let mut seen = Vec::new();
        for keys in [Keys::installed(), Keys::for_tests()] {
            let mut guids = vec![keys.provider(), keys.sublayer()];
            for kind in [Kind::Block, Kind::Boot, Kind::Permit, Kind::Drain] {
                for family in FAMILIES {
                    guids.push(keys.filter(kind, family));
                }
            }
            for guid in guids {
                assert!(!seen.iter().any(|other| same(other, &guid)));
                seen.push(guid);
            }
        }
        assert_eq!(seen.len(), 20);
    }

    // What follows adds and removes real filters, with the tests' own keys,
    // and sends real connections through them. It needs an elevated
    // process, which a CI runner is. Loopback addresses stand in for the
    // machines: a connection made from 127.0.0.2 arrives with that as its
    // remote address, which is what a filter on a remote source matches.

    use std::io::{BufRead as _, BufReader, Read as _, Write as _};
    use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use socket2::{Domain, Protocol, Socket, Type};

    use crate::clock::Utc;
    use crate::control::Control;
    use crate::control::tests::RunDir;
    use crate::daemon::{Backends, Daemon, Settings};
    use crate::decide::Limits;
    use crate::platform::windows::identity;
    use crate::platform::{GpuFaultProbe, MemoryProbe, SessionProbe};
    use crate::session::DeskSession;

    pub(crate) const GATED: IpAddr = IpAddr::V4(Ipv4Addr::new(127, 0, 0, 2));
    pub(crate) const OTHER: IpAddr = IpAddr::V4(Ipv4Addr::new(127, 0, 0, 3));
    const KEYS: Keys = Keys::for_tests();

    /// One firewall test at a time: they share the tests' keys.
    static FIREWALL: Mutex<()> = Mutex::new(());

    /// Holds the firewall for one test, and takes everything the test added
    /// out of the engine when it ends, passed or failed.
    struct Firewall(#[allow(dead_code)] MutexGuard<'static, ()>);

    impl Drop for Firewall {
        fn drop(&mut self) {
            if let Err(e) = remove(KEYS) {
                eprintln!("NOTE could not clean up the test filters: {e}");
            }
        }
    }

    /// The firewall, or `None` where the test can't run. With
    /// `DESK_GATE_TEST_WFP=required`, as CI sets it, not being able to run
    /// is a failure, so a green run means the tests ran.
    fn firewall(test: &str) -> Option<Firewall> {
        if identity::own().ok() != Some(identity::ADMINISTRATOR) {
            assert!(
                std::env::var_os("DESK_GATE_TEST_WFP").is_none_or(|v| v != "required"),
                "{test}: changing the firewall needs an elevated process"
            );
            crate::skipped(test, "changing the firewall needs an elevated process");
            return None;
        }
        let guard = FIREWALL
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // Whatever an earlier run that was killed left behind.
        remove(KEYS).unwrap();
        Some(Firewall(guard))
    }

    /// A server that sends back what it is sent, on a port of its own.
    pub(crate) fn echo_server(address: &str) -> std::io::Result<u16> {
        let listener = TcpListener::bind((address, 0))?;
        let port = listener.local_addr()?.port();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                std::thread::spawn(move || {
                    let mut buffer = [0; 64];
                    while let Ok(read) = stream.read(&mut buffer) {
                        if read == 0 || stream.write_all(&buffer[..read]).is_err() {
                            break;
                        }
                    }
                });
            }
        });
        Ok(port)
    }

    /// Connects to the echo server on `port` from the address `from`.
    pub(crate) fn connect(from: IpAddr, port: u16) -> std::io::Result<TcpStream> {
        let (domain, to) = match from {
            IpAddr::V4(_) => (Domain::IPV4, IpAddr::V4(Ipv4Addr::LOCALHOST)),
            IpAddr::V6(_) => (Domain::IPV6, IpAddr::V6(Ipv6Addr::LOCALHOST)),
        };
        let socket = Socket::new(domain, Type::STREAM, Some(Protocol::TCP))?;
        socket.bind(&SocketAddr::new(from, 0).into())?;
        socket.connect_timeout(&SocketAddr::new(to, port).into(), Duration::from_secs(2))?;
        let stream: TcpStream = socket.into();
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        stream.set_write_timeout(Some(Duration::from_secs(2)))?;
        Ok(stream)
    }

    /// Whether a byte still makes it there and back.
    pub(crate) fn echoes(mut stream: &TcpStream) -> bool {
        let mut answer = [0; 1];
        stream.write_all(b"x").is_ok() && stream.read_exact(&mut answer).is_ok() && &answer == b"x"
    }

    /// Whether a new connection from `from` gets through to the server.
    pub(crate) fn reaches(from: IpAddr, port: u16) -> bool {
        match connect(from, port) {
            Ok(stream) => echoes(&stream),
            Err(e) => {
                eprintln!("NOTE a connection from {from} was kept out: {e}");
                false
            }
        }
    }

    fn gate_for(port: u16) -> Gate {
        Gate {
            ports: vec![port],
            v4: vec![Ipv4Addr::new(127, 0, 0, 2)],
            v6: Vec::new(),
            uids: Vec::new(),
            open_ttl: 60,
            drain_seconds: 120,
        }
    }

    #[test]
    fn loaded_it_refuses_a_gated_source_on_a_gated_port_and_nobody_else() {
        let test = "loaded_it_refuses_a_gated_source_on_a_gated_port_and_nobody_else";
        let Some(_firewall) = firewall(test) else {
            return;
        };
        let port = echo_server("127.0.0.1").unwrap();
        let ungated_port = echo_server("127.0.0.1").unwrap();
        // Before anything is loaded, everyone gets in.
        assert!(reaches(GATED, port));
        let mut enforcer = WfpEnforcer::new(gate_for(port), KEYS).unwrap();
        enforcer.load_blocked().unwrap();
        assert!(!reaches(GATED, port), "the gated source got in");
        assert!(reaches(OTHER, port), "another source was kept out");
        assert!(
            reaches(GATED, ungated_port),
            "the gated source was kept from a port that is not gated"
        );
        // Loading again, as the daemon does when it starts, changes nothing.
        enforcer.load_blocked().unwrap();
        assert!(!reaches(GATED, port));
        assert!(reaches(OTHER, port));
    }

    #[test]
    fn held_open_it_lets_the_gated_source_in_and_closed_it_refuses_again() {
        let test = "held_open_it_lets_the_gated_source_in_and_closed_it_refuses_again";
        let Some(_firewall) = firewall(test) else {
            return;
        };
        let port = echo_server("127.0.0.1").unwrap();
        let mut enforcer = WfpEnforcer::new(gate_for(port), KEYS).unwrap();
        enforcer.load_blocked().unwrap();
        assert!(!reaches(GATED, port));
        enforcer.hold_open().unwrap();
        assert!(
            reaches(GATED, port),
            "held open, the gated source was kept out"
        );
        // Held again, as on every tick.
        enforcer.hold_open().unwrap();
        assert!(reaches(GATED, port));
        assert!(reaches(OTHER, port));
        enforcer.close(Duration::ZERO).unwrap();
        assert!(!reaches(GATED, port), "closed, the gated source got in");
        enforcer.hold_open().unwrap();
        assert!(reaches(GATED, port));
        // The enforcer going away is the session going away.
        drop(enforcer);
        assert!(
            !reaches(GATED, port),
            "with the enforcer gone, the gate is open"
        );
        assert!(reaches(OTHER, port));
    }

    #[test]
    fn an_ipv6_source_is_gated_too() {
        let test = "an_ipv6_source_is_gated_too";
        let Some(_firewall) = firewall(test) else {
            return;
        };
        let Ok(port) = echo_server("::1") else {
            crate::skipped(test, "no IPv6 loopback here");
            return;
        };
        let localhost = IpAddr::V6(Ipv6Addr::LOCALHOST);
        assert!(reaches(localhost, port));
        let gate = Gate {
            v4: Vec::new(),
            v6: vec![Ipv6Addr::LOCALHOST],
            ..gate_for(port)
        };
        let mut enforcer = WfpEnforcer::new(gate, KEYS).unwrap();
        enforcer.load_blocked().unwrap();
        assert!(!reaches(localhost, port), "the gated IPv6 source got in");
        enforcer.hold_open().unwrap();
        assert!(reaches(localhost, port));
        enforcer.close(Duration::ZERO).unwrap();
        assert!(!reaches(localhost, port));
    }

    /// The invariant: only new connections are refused at once; established
    /// ones are cut when the drain time is up.
    #[test]
    fn an_established_connection_outlives_the_gate_for_the_drain_time_only() {
        let test = "an_established_connection_outlives_the_gate_for_the_drain_time_only";
        let Some(_firewall) = firewall(test) else {
            return;
        };
        let port = echo_server("127.0.0.1").unwrap();
        let mut enforcer = WfpEnforcer::new(gate_for(port), KEYS).unwrap();
        enforcer.load_blocked().unwrap();
        enforcer.hold_open().unwrap();
        let established = connect(GATED, port).unwrap();
        let bystander = connect(OTHER, port).unwrap();
        assert!(echoes(&established));

        enforcer.close(Duration::from_secs(60)).unwrap();
        assert!(!reaches(GATED, port), "draining, a new connection got in");
        assert!(
            echoes(&established),
            "draining, the established one was cut"
        );
        enforcer.close(Duration::from_secs(30)).unwrap();
        assert!(echoes(&established));
        assert_eq!(enforcer.connections(), Ok(1));

        // Opened again mid-drain, it is simply open.
        enforcer.hold_open().unwrap();
        assert!(reaches(GATED, port));
        assert!(echoes(&established));

        enforcer.close(Duration::from_secs(60)).unwrap();
        enforcer.close(Duration::ZERO).unwrap();
        assert!(
            !echoes(&established),
            "the drain is over and it still talks"
        );
        assert!(echoes(&bystander), "another source's connection was cut");
        assert!(!reaches(GATED, port));
    }

    /// A daemon that hangs keeps its process and its session. The watchdog
    /// is what shuts the gate then.
    #[test]
    fn the_gate_shuts_by_itself_when_it_stops_being_held_open() {
        let test = "the_gate_shuts_by_itself_when_it_stops_being_held_open";
        let Some(_firewall) = firewall(test) else {
            return;
        };
        let port = echo_server("127.0.0.1").unwrap();
        let gate = Gate {
            open_ttl: 2,
            drain_seconds: 3,
            ..gate_for(port)
        };
        let mut enforcer = WfpEnforcer::new(gate, KEYS).unwrap();
        enforcer.load_blocked().unwrap();
        enforcer.hold_open().unwrap();
        let established = connect(GATED, port).unwrap();
        // Renewed within the time, it stays open past it.
        for _ in 0..3 {
            std::thread::sleep(Duration::from_secs(1));
            enforcer.hold_open().unwrap();
        }
        assert!(reaches(GATED, port));
        // Not renewed: shut to new connections after open_ttl...
        std::thread::sleep(Duration::from_millis(2600));
        assert!(!reaches(GATED, port), "nobody held it open, and it is open");
        assert!(echoes(&established), "the drain had not run out yet");
        // ...and the established one is cut after the drain time.
        std::thread::sleep(Duration::from_millis(3600));
        assert!(
            !echoes(&established),
            "the drain ran out and it still talks"
        );
        // The daemon coming back to life opens it again.
        enforcer.hold_open().unwrap();
        assert!(reaches(GATED, port));
    }

    /// Not a test of its own: the daemon that
    /// `a_daemon_that_is_killed_leaves_the_gate_shut` starts and kills.
    #[test]
    #[ignore = "run by a_daemon_that_is_killed_leaves_the_gate_shut"]
    fn child_holds_the_gate_open() {
        let Some(port) = std::env::var("DESK_GATE_WFP_CHILD_PORT")
            .ok()
            .and_then(|port| port.parse().ok())
        else {
            return;
        };
        let mut enforcer = WfpEnforcer::new(gate_for(port), KEYS).unwrap();
        enforcer.hold_open().unwrap();
        println!("open");
        loop {
            std::thread::sleep(Duration::from_millis(200));
            enforcer.hold_open().unwrap();
        }
    }

    /// Kills the child if the test ends before it has.
    struct Child(std::process::Child);

    impl Drop for Child {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// Fail closed, for real: another process holds the gate open and is
    /// killed outright, with no chance to tidy up.
    #[test]
    fn a_daemon_that_is_killed_leaves_the_gate_shut() {
        let test = "a_daemon_that_is_killed_leaves_the_gate_shut";
        let Some(_firewall) = firewall(test) else {
            return;
        };
        let port = echo_server("127.0.0.1").unwrap();
        install(&gate_for(port), KEYS).unwrap();
        assert!(!reaches(GATED, port));

        let mut child = Child(
            std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--ignored",
                    "--exact",
                    "platform::windows::wfp::tests::child_holds_the_gate_open",
                    "--nocapture",
                ])
                .env("DESK_GATE_WFP_CHILD_PORT", port.to_string())
                .stdout(std::process::Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let mut lines = BufReader::new(child.0.stdout.take().unwrap()).lines();
        assert!(
            lines.any(|line| line.is_ok_and(|line| line.trim() == "open")),
            "the child never opened the gate"
        );
        assert!(
            reaches(GATED, port),
            "the child holds it open, and it is shut"
        );
        let established = connect(GATED, port).unwrap();
        assert!(echoes(&established));

        child.0.kill().unwrap();
        child.0.wait().unwrap();
        // Windows deletes the dead session's filters; give it a moment.
        let killed = Instant::now();
        while reaches(GATED, port) {
            assert!(
                killed.elapsed() < Duration::from_secs(10),
                "the daemon is dead and the gate is still open"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
        eprintln!(
            "NOTE the gate was shut {:?} after the kill",
            killed.elapsed()
        );
        assert!(
            !echoes(&established),
            "the daemon is dead and its clients talk on"
        );
        assert!(reaches(OTHER, port));
    }

    fn read_back(kind: Kind, family: Family) -> Option<Installed> {
        Engine::open(false)
            .unwrap()
            .filter(KEYS, &KEYS.filter(kind, family))
            .unwrap()
    }

    #[test]
    fn the_filters_in_the_engine_are_the_ones_described() {
        let test = "the_filters_in_the_engine_are_the_ones_described";
        let Some(_firewall) = firewall(test) else {
            return;
        };
        let gate = gate();
        let mut enforcer = WfpEnforcer::new(gate.clone(), KEYS).unwrap();
        enforcer.load_blocked().unwrap();
        for family in FAMILIES {
            let block = read_back(Kind::Block, family).unwrap();
            let boot = read_back(Kind::Boot, family).unwrap();
            assert!(block.persistent && !block.boot_time, "{block:?}");
            assert!(boot.boot_time && !boot.persistent, "{boot:?}");
            for filter in [&block, &boot] {
                assert!(!filter.permits, "{filter:?}");
                assert!(filter.in_own_sublayer, "{filter:?}");
                assert!(filter.tcp_only, "{filter:?}");
                assert_eq!(filter.ports, gate.ports);
                assert!(!filter.reauthorised_only);
                assert_eq!(filter.other_conditions, 0);
            }
            match family {
                Family::V4 => assert_eq!((&block.v4, block.v6.len()), (&gate.v4, 0)),
                Family::V6 => assert_eq!((block.v4.len(), &block.v6), (0, &gate.v6)),
            }
            assert_eq!(read_back(Kind::Permit, family), None);
            assert_eq!(read_back(Kind::Drain, family), None);
        }

        let loaded = present(KEYS).unwrap();
        assert_eq!(
            loaded,
            Present {
                blocking: 4,
                permitting: 0,
                sublayer: true,
                provider: true
            }
        );

        enforcer.hold_open().unwrap();
        assert_eq!(present(KEYS).unwrap().permitting, 4);
        for family in FAMILIES {
            let block = read_back(Kind::Block, family).unwrap();
            let permit = read_back(Kind::Permit, family).unwrap();
            let drain = read_back(Kind::Drain, family).unwrap();
            for filter in [&permit, &drain] {
                assert!(filter.permits, "{filter:?}");
                assert!(!filter.persistent && !filter.boot_time, "{filter:?}");
                assert!(filter.in_own_sublayer, "{filter:?}");
                assert!(filter.tcp_only, "{filter:?}");
                assert_eq!(filter.ports, gate.ports);
                assert_eq!((&filter.v4, &filter.v6), (&block.v4, &block.v6));
                assert_eq!(filter.other_conditions, 0);
                assert!(
                    filter.weight > block.weight,
                    "{filter:?} does not outweigh {block:?}"
                );
            }
            assert!(!permit.reauthorised_only);
            assert!(drain.reauthorised_only);
        }

        enforcer.close(Duration::from_secs(30)).unwrap();
        for family in FAMILIES {
            assert_eq!(read_back(Kind::Permit, family), None);
            assert!(read_back(Kind::Drain, family).is_some());
        }
        enforcer.close(Duration::ZERO).unwrap();
        for family in FAMILIES {
            assert_eq!(read_back(Kind::Drain, family), None);
            assert!(read_back(Kind::Block, family).is_some());
            assert!(read_back(Kind::Boot, family).is_some());
        }

        // A gate with nobody in one family takes that family's filters out.
        let only_v4 = Gate {
            v6: Vec::new(),
            ..gate
        };
        install(&only_v4, KEYS).unwrap();
        assert!(read_back(Kind::Block, Family::V4).is_some());
        assert_eq!(read_back(Kind::Block, Family::V6), None);
        assert_eq!(read_back(Kind::Boot, Family::V6), None);

        remove(KEYS).unwrap();
        for kind in [Kind::Block, Kind::Boot, Kind::Permit, Kind::Drain] {
            for family in FAMILIES {
                assert_eq!(read_back(kind, family), None);
            }
        }
        assert!(present(KEYS).unwrap().nothing());
        // Removing what is not there is not an error.
        remove(KEYS).unwrap();
    }

    #[test]
    fn filters_taken_from_under_it_are_an_error_and_loading_puts_them_back() {
        let test = "filters_taken_from_under_it_are_an_error_and_loading_puts_them_back";
        let Some(_firewall) = firewall(test) else {
            return;
        };
        let port = echo_server("127.0.0.1").unwrap();
        let mut enforcer = WfpEnforcer::new(gate_for(port), KEYS).unwrap();
        // Before the first load there is nothing to hold open or close.
        assert!(enforcer.hold_open().is_err());
        assert!(enforcer.close(Duration::ZERO).is_err());
        enforcer.load_blocked().unwrap();
        enforcer.hold_open().unwrap();

        Engine::open(false)
            .unwrap()
            .delete_filter(&KEYS.filter(Kind::Block, Family::V4))
            .unwrap();
        let error = enforcer.hold_open().unwrap_err();
        assert!(error.0.contains("is gone"), "{error}");
        // The error left it shut as far as this enforcer goes: no permit.
        assert_eq!(read_back(Kind::Permit, Family::V4), None);
        assert!(enforcer.close(Duration::from_secs(5)).is_err());

        // What the daemon does next: load, then the same again.
        enforcer.load_blocked().unwrap();
        assert!(!reaches(GATED, port));
        enforcer.hold_open().unwrap();
        assert!(reaches(GATED, port));
    }

    struct Desk(Arc<AtomicBool>);

    impl SessionProbe for Desk {
        fn desk(&mut self) -> Result<Option<DeskSession>> {
            Ok(Some(DeskSession {
                id: "1".to_string(),
                uid: 1000,
                locked: self.0.load(Ordering::SeqCst),
                foreground: true,
            }))
        }
    }

    struct Plenty;

    impl MemoryProbe for Plenty {
        fn available_mib(&mut self) -> Result<u64> {
            Ok(32_768)
        }

        fn installed_mib(&mut self) -> Result<u64> {
            Ok(65_536)
        }
    }

    impl GpuFaultProbe for Plenty {
        fn last_fault(&mut self) -> Result<Option<f64>> {
            Ok(None)
        }
    }

    /// The daemon's own tick, unchanged, over the real firewall: the logic
    /// needs nothing from Windows but the traits.
    #[test]
    fn the_daemons_tick_opens_and_shuts_the_real_gate() {
        let test = "the_daemons_tick_opens_and_shuts_the_real_gate";
        let Some(_firewall) = firewall(test) else {
            return;
        };
        let port = echo_server("127.0.0.1").unwrap();
        let run = RunDir::new();
        let locked = Arc::new(AtomicBool::new(false));
        let mut daemon = Daemon::new(
            Backends {
                enforcer: WfpEnforcer::new(gate_for(port), KEYS).unwrap(),
                session: Desk(Arc::clone(&locked)),
                memory: Plenty,
                gpu: Plenty,
            },
            Settings {
                limits: Limits {
                    min_mem_mib: 8192,
                    mem_resume_margin_mib: 2048,
                    gpu_cooldown_seconds: 1800,
                    idle_minutes: 10,
                },
                drain_seconds: 0,
                heartbeat_seconds: 0,
                clients: "127.0.0.2".to_string(),
                run: run.0.clone(),
            },
            Arc::new(Control::new(run.0.clone(), 600, Vec::new())),
            Box::new(Utc),
            Box::new(|_| ()),
        );
        daemon.start().unwrap();
        // Someone is at the desk.
        daemon.tick(1_800_000_000).unwrap();
        assert!(!reaches(GATED, port));
        assert!(reaches(OTHER, port));
        // They lock the screen.
        locked.store(true, Ordering::SeqCst);
        daemon.tick(1_800_000_015).unwrap();
        assert!(reaches(GATED, port));
        // And come back.
        locked.store(false, Ordering::SeqCst);
        daemon.tick(1_800_000_030).unwrap();
        assert!(!reaches(GATED, port));
        let state = std::fs::read_to_string(run.0.join("state")).unwrap();
        assert!(state.starts_with("blocked 1800000030 "), "{state}");
        daemon.stop(1_800_000_045);
        assert!(!reaches(GATED, port));
    }
}
