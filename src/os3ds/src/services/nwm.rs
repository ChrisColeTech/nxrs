//! nwm::UDS: local wireless (3dbrew `NWM Services`), answered as a console with no wireless peers
//! in range, as Azahar's `nwm_uds.cpp` does with no network room: initialize hands out a real
//! connection-status event and the status reads "not connected"; a beacon scan finds nothing;
//! hosting makes the console the only node of its own network (no one is in range to join).
//! Joining another console's network and data exchange cannot be real here and are refused with
//! a gap line naming the command.
//! 3DS-MOON5 (C-41): Moon opens the service in its opening (~309 s) and it was not registered.

use crate::hle::{Host, Reply, Request, R_INVALID_CMD, R_OK};
use runtime3ds::Process3ds;

pub const INITIALIZE_DEPRECATED: u32 = 0x0001;
pub const SHUTDOWN: u32 = 0x0003;
pub const GET_CONNECTION_STATUS: u32 = 0x000B;
pub const RECV_BEACON_BROADCAST_DATA: u32 = 0x000F;
pub const DESTROY_NETWORK: u32 = 0x0008;
pub const GET_CHANNEL: u32 = 0x001A;
pub const INITIALIZE_WITH_VERSION: u32 = 0x001B;
/// SetProbeResponseParam: a parameter for answering other consoles' probes; kept (there are no
/// peers to probe). Moon sets it at each initialization in the field (FieldMenu, ~293 s)
pub const SET_PROBE_RESPONSE_PARAM: u32 = 0x0021;

/// DestroyNetwork while not hosting: WrongStatus (490), UDS (68), InvalidState, Status (Azahar
/// `DestroyNetworkHLE`)
pub const R_WRONG_STATUS: u32 = 0xC8A1_11EA;

/// Azahar `NetworkStatus::NotConnected`
pub const STATUS_NOT_CONNECTED: u32 = 3;
/// `ConnectionStatus` is 0x30 bytes: status, an unknown word, own node id, changed nodes, 16
/// node ids, total and max nodes, the node bitmask
const CONNECTION_STATUS_WORDS: usize = 12;
/// `BeaconDataReplyHeader`: max output size, total size, total entries
const BEACON_REPLY_HEADER_SIZE: u32 = 12;

/// BeginHostingNetwork (0x001D0044: passphrase size; static buffers: NetworkInfo, passphrase) and
/// its deprecated form (0x0004): Moon's field hosts a network at each initialization (~293 s)
pub const BEGIN_HOSTING_NETWORK: u32 = 0x001D;
pub const BEGIN_HOSTING_NETWORK_DEPRECATED: u32 = 0x0004;
/// Azahar `NetworkStatus::ConnectedAsHost`, `DefaultNetworkChannel`
pub const STATUS_HOST: u32 = 6;
pub const DEFAULT_CHANNEL: u32 = 11;

#[derive(Debug, Default)]
pub struct UdsState {
    pub initialized: bool,
    pub status_event: Option<u32>,
    /// hosting a network: (max nodes); the host alone is node 1
    pub hosting: Option<u8>,
}

/// GetConnectionStatus' 12 words: not connected, or the lone host (node 1 of max)
fn connection_status(state: &UdsState) -> Vec<u32> {
    let mut words = vec![0u32; CONNECTION_STATUS_WORDS];
    match state.hosting {
        None => words[0] = STATUS_NOT_CONNECTED,
        Some(max) => {
            words[0] = STATUS_HOST;
            words[2] = 1; // network node id 1, no changed nodes
            words[3] = 1; // nodes[0] = 1
            words[11] = 1 | (max as u32) << 8 | 1 << 16; // total 1, max, node bitmask bit 0
        }
    }
    words
}

pub fn command(host: &Host, process: &Process3ds, _tls: u32, request: &Request) -> Reply {
    match request.cmd {
        INITIALIZE_DEPRECATED | INITIALIZE_WITH_VERSION => {
            let event = {
                let known = host.state.lock().unwrap().uds.status_event;
                known.unwrap_or_else(|| process.create_event(0))
            };
            let mut state = host.state.lock().unwrap();
            let first = state.uds.status_event.is_none();
            state.uds = UdsState { initialized: true, status_event: Some(event), hosting: None };
            drop(state);
            if first {
                host.say(format!("nwm::UDS: initialized (no wireless peers) -> status event {event:#x}"));
            }
            // result, copy-handle descriptor (one handle), the connection-status event
            Reply::new(vec![R_OK, 0, event], 2)
        }
        SHUTDOWN => {
            host.state.lock().unwrap().uds.initialized = false;
            Reply::ok()
        }
        GET_CONNECTION_STATUS => {
            let mut words = vec![R_OK];
            words.extend(connection_status(&host.state.lock().unwrap().uds));
            Reply::new(words, 0)
        }
        GET_CHANNEL => {
            let hosting = host.state.lock().unwrap().uds.hosting.is_some();
            Reply::new(vec![R_OK, if hosting { DEFAULT_CHANNEL } else { 0 }], 0)
        }
        SET_PROBE_RESPONSE_PARAM => Reply::ok(),
        // hosting alone is a real state (Azahar BeginHostingNetwork): the console is the network's
        // only node and no other console can join, as with no one in range. No beacon goes out
        // (there is no radio), which no peer could tell apart
        BEGIN_HOSTING_NETWORK | BEGIN_HOSTING_NETWORK_DEPRECATED => {
            let info = request.translated.get(1).copied().unwrap_or(0);
            let max = if request.cmd == BEGIN_HOSTING_NETWORK && info != 0 {
                process.memory.read8(info + 0x1D)
            } else {
                0
            };
            let event = {
                let mut state = host.state.lock().unwrap();
                state.uds.hosting = Some(max);
                state.uds.status_event
            };
            if let Some(event) = event {
                process.signal_event(event);
            }
            Reply::ok()
        }
        DESTROY_NETWORK => {
            let (was, event) = {
                let mut state = host.state.lock().unwrap();
                (state.uds.hosting.take(), state.uds.status_event)
            };
            match (was, event) {
                (None, _) => Reply::err(R_WRONG_STATUS),
                (Some(_), event) => {
                    if let Some(event) = event {
                        process.signal_event(event);
                    }
                    Reply::ok()
                }
            }
        }
        RECV_BEACON_BROADCAST_DATA => {
            // words: output size, scan fields; translated: the event (copy handle) then the
            // output buffer (mapped write); the reply hands the buffer back
            let size = request.word(0);
            let descriptor = request.translated.get(2).copied().unwrap_or(0);
            let buffer = request.translated.get(3).copied().unwrap_or(0);
            if buffer != 0 && size >= BEACON_REPLY_HEADER_SIZE {
                process.memory.write32(buffer, size);
                process.memory.write32(buffer + 4, BEACON_REPLY_HEADER_SIZE);
                process.memory.write32(buffer + 8, 0);
            }
            // Moon scans about once a second in the field: said once
            static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
                host.say("nwm::UDS: beacon scan -> no networks in range".to_string());
            }
            Reply::new(vec![R_OK, descriptor, buffer], 2)
        }
        other => {
            host.gap(format!(
                "nwm::UDS: command {other:#06x} refused (no local wireless: hosting, joining and data need peers)"
            ));
            Reply::err(R_INVALID_CMD)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use runtime3ds::context;
    use runtime3ds::dispatch::Library;
    use runtime3ds::mem::{Kind, Memory, Perm, State};
    use std::sync::Arc;

    fn request(cmd: u32, params: Vec<u32>, translated: Vec<u32>) -> Request {
        Request { cmd, normal: params.len(), translate: translated.len(), params, translated }
    }

    #[test]
    fn a_console_with_no_peers_initializes_scans_nothing_and_hosts_alone() {
        let memory = Arc::new(Memory::new().unwrap());
        memory.map(0x0800_0000, 0x1000, Perm::Rw, State::Private, Kind::Heap).unwrap();
        // SAFETY: an empty library (no recompiled code), as the service tests use
        let library = unsafe {
            Library::linked(context::ABI, [].as_ptr(), 0, std::ptr::null(), 0, std::ptr::null(), 0)
        };
        let process = Process3ds::new(library, memory.clone(), Default::default());
        let host = Host::new(std::env::temp_dir(), Vec::new());
        let init = command(&host, &process, 0, &request(INITIALIZE_WITH_VERSION, vec![0x3000; 12], vec![0, 0x1234]));
        assert_eq!(init.words[..2], [R_OK, 0]);
        assert_ne!(init.words[2], 0, "a real event");
        assert_eq!(init.translate, 2);
        let status = command(&host, &process, 0, &request(GET_CONNECTION_STATUS, vec![], vec![]));
        assert_eq!(status.words.len(), 13);
        assert_eq!(status.words[..2], [R_OK, STATUS_NOT_CONNECTED]);
        memory.write32(0x0800_0004, 0xDEAD);
        let scan = request(RECV_BEACON_BROADCAST_DATA, vec![0x200, 0, 0], vec![0, 0x99, (0x200 << 4) | 0xC, 0x0800_0000]);
        let reply = command(&host, &process, 0, &scan);
        assert_eq!(reply.words, vec![R_OK, (0x200 << 4) | 0xC, 0x0800_0000]);
        assert_eq!([memory.read32(0x0800_0000), memory.read32(0x0800_0004), memory.read32(0x0800_0008)], [0x200, 12, 0]);
        // Moon's field sequence (~293 s): initialize, the probe parameter, destroy any old network
        assert_eq!(command(&host, &process, 0, &request(SET_PROBE_RESPONSE_PARAM, vec![1], vec![])).words, vec![R_OK]);
        assert_eq!(command(&host, &process, 0, &request(DESTROY_NETWORK, vec![], vec![])).words, vec![R_WRONG_STATUS]);
        assert_eq!(R_WRONG_STATUS, 490 | (68 << 10) | (5 << 21) | (25 << 27));
        // hosting alone: node 1 of the NetworkInfo's max, then destroyed
        memory.write8(0x0800_0100 + 0x1D, 4);
        let begin = request(BEGIN_HOSTING_NETWORK, vec![0], vec![(0x108 << 14) | 2, 0x0800_0100, 2, 0x0800_0300]);
        assert_eq!(command(&host, &process, 0, &begin).words, vec![R_OK]);
        let status = command(&host, &process, 0, &request(GET_CONNECTION_STATUS, vec![], vec![]));
        assert_eq!(status.words[..4], [R_OK, STATUS_HOST, 0, 1]);
        assert_eq!(status.words[12], 1 | 4 << 8 | 1 << 16);
        assert_eq!(command(&host, &process, 0, &request(GET_CHANNEL, vec![], vec![])).words, vec![R_OK, DEFAULT_CHANNEL]);
        assert_eq!(command(&host, &process, 0, &request(DESTROY_NETWORK, vec![], vec![])).words, vec![R_OK]);
        assert_eq!(command(&host, &process, 0, &request(GET_CONNECTION_STATUS, vec![], vec![])).words[1], STATUS_NOT_CONNECTED);
        assert_eq!(command(&host, &process, 0, &request(0x001E, vec![], vec![])).words, vec![R_INVALID_CMD]);
        assert!(host.gaps().iter().any(|(line, _)| line.contains("nwm::UDS: command 0x001e refused")));
        assert_eq!(command(&host, &process, 0, &request(SHUTDOWN, vec![], vec![])).words, vec![R_OK]);
        assert!(!host.state.lock().unwrap().uds.initialized);
    }
}
