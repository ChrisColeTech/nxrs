//! srv: the service manager. `ConnectToPort("srv:")` hands out the srv session; SRV
//! `GetServiceHandle` (0x00050100) creates a session per name; `err:f` is a port of its own.
//! 3dbrew `Services` rev 24351, `SRV:GetServiceHandle` rev 24639.

use crate::hle::{Host, Reply, Request, R_OK, R_INVALID_CMD};
use runtime3ds::Process3ds;

/// SRV:GetServiceHandle
pub const GET_SERVICE_HANDLE: u32 = 0x0005;
/// SRV:EnableNotification
pub const ENABLE_NOTIFICATION: u32 = 0x0002;
/// SRV:RegisterClient
pub const REGISTER_CLIENT: u32 = 0x0001;
/// SRV:IsServiceRegistered
pub const IS_SERVICE_REGISTERED: u32 = 0x000E;
/// SRV:Subscribe (0x00090040: notification id) and Unsubscribe (0x000A0040)
pub const SUBSCRIBE: u32 = 0x0009;
pub const UNSUBSCRIBE: u32 = 0x000A;
/// SRV:ReceiveNotification (0x000B0000 -> result, notification id)
pub const RECEIVE_NOTIFICATION: u32 = 0x000B;
/// SRV:PublishToSubscriber (0x000C0080: notification id, flags)
pub const PUBLISH_TO_SUBSCRIBER: u32 = 0x000C;

/// the 8-byte UTF-8 name in request words 1-2 (the caller's `params[0..2]`), NUL-terminated
pub fn name_of(request: &Request) -> String {
    let mut bytes = Vec::new();
    for word in request.params.iter().take(2) {
        for byte in word.to_le_bytes() {
            if byte == 0 {
                return String::from_utf8_lossy(&bytes).into_owned();
            }
            bytes.push(byte);
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

pub fn command(
    host: &Host,
    process: &Process3ds,
    _tls: u32,
    _session: u32,
    request: &Request,
) -> Reply {
    match request.cmd {
        ENABLE_NOTIFICATION => {
            // 3dbrew SRV:EnableNotification, response 0x00020042: result, copy-handle
            // descriptor 0, the notification semaphore. Headless nothing is ever published, so
            // the semaphore stays at zero; a wait on it parks like on hardware.
            let semaphore = host.srv_semaphore(process);
            host.say(format!("srv: EnableNotification -> semaphore {semaphore:#x}"));
            Reply::new(vec![R_OK, 0, semaphore], 2)
        }
        // 3dbrew SRV:RegisterClient, response 0x00010040: the result only
        REGISTER_CLIENT => Reply::ok(),
        GET_SERVICE_HANDLE => {
            let name = name_of(request);
            match host.connect(&name) {
                Some(handle) => Reply::new(vec![R_OK, 0, handle], 2),
                None => {
                    host.gap(format!("srv:GetServiceHandle: {name:?} is not registered"));
                    Reply::err(crate::hle::R_NOT_FOUND)
                }
            }
        }
        IS_SERVICE_REGISTERED => {
            let name = name_of(request);
            let known = host.service_known(&name);
            Reply::new(vec![R_OK, known as u32], 0)
        }
        // the notification subscriptions (3dbrew SRV): nothing on this host publishes system
        // notifications (home button, sleep, shutdown), so a subscription is kept as a log line,
        // the EnableNotification semaphore is never signaled, and ReceiveNotification (only
        // called after that semaphore fires) has none to hand out: id 0, as Azahar answers
        SUBSCRIBE | UNSUBSCRIBE => {
            let verb = if request.cmd == SUBSCRIBE { "Subscribe" } else { "Unsubscribe" };
            host.say(format!("srv: {verb} {:#x}", request.word(0)));
            Reply::ok()
        }
        RECEIVE_NOTIFICATION => Reply::new(vec![R_OK, 0], 0),
        PUBLISH_TO_SUBSCRIBER => {
            host.say(format!("srv: PublishToSubscriber {:#x} flags {:#x}", request.word(0), request.word(1)));
            Reply::ok()
        }
        other => {
            host.gap(format!("srv: command {other:#010x} not implemented"));
            Reply::err(R_INVALID_CMD)
        }
    }
}

/// err:f Throw (3dbrew `ERR:Throw`, 0x00010800): the 0x80-byte fatal-error record
pub const ERRF_THROW: u32 = 0x0001;
/// err:f SetUserString (0x00020042)
pub const ERRF_SET_USER_STRING: u32 = 0x0002;

/// err:f: ErrDisp. A Throw is the title reporting a fatal error: ErrDisp shows it and the
/// title stops. Headless the record is put in the gap ledger (type, result, pc) and the reply
/// returns, so the trace shows exactly what the title considered fatal.
pub fn errf_command(
    host: &Host,
    _process: &Process3ds,
    _tls: u32,
    request: &Request,
) -> Reply {
    match request.cmd {
        ERRF_THROW => {
            // record word 0 low byte = type, word 1 = result, word 3 = pc (3dbrew ERR:Throw)
            let kind = request.word(0) & 0xFF;
            let result = request.word(1);
            let pc = request.word(3);
            host.gap(format!(
                "err:f Throw: type {kind}, result {result:#010x}, pc {pc:#x} (the title reported a fatal error)"
            ));
            Reply::ok()
        }
        ERRF_SET_USER_STRING => {
            host.say("err:f: SetUserString".to_owned());
            Reply::ok()
        }
        other => {
            host.gap(format!("err:f: command {other:#010x} not implemented"));
            Reply::err(R_INVALID_CMD)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_reads_from_two_words() {
        let request = Request {
            cmd: GET_SERVICE_HANDLE,
            normal: 4,
            translate: 2,
            params: vec![u32::from_le_bytes(*b"fs:U"), u32::from_le_bytes(*b"SER\0"), 8, 0],
            translated: vec![0, 0],
        };
        assert_eq!(name_of(&request), "fs:USER");
    }

    /// 3DS-MOON: Moon subscribes to system notifications at boot; Subscribe was refused and the
    /// title threw a fatal err:f
    #[test]
    fn notification_subscriptions_answer() {
        let host = Host::new(std::env::temp_dir(), Vec::new());
        let memory = std::sync::Arc::new(runtime3ds::mem::Memory::new().unwrap());
        // safe: an empty code table, nothing is called
        let library = unsafe {
            runtime3ds::dispatch::Library::linked(runtime3ds::context::ABI, [].as_ptr(), 0, std::ptr::null(), 0, std::ptr::null(), 0)
        };
        let process = Process3ds::new(library, memory, Default::default());
        let call = |cmd: u32, params: Vec<u32>| {
            let request = Request { cmd, normal: params.len(), translate: 0, params, translated: vec![] };
            command(&host, &process, 0, 0, &request).words
        };
        assert_eq!(call(SUBSCRIBE, vec![0x100]), vec![R_OK]);
        assert_eq!(call(RECEIVE_NOTIFICATION, vec![]), vec![R_OK, 0], "nothing published");
        assert_eq!(call(PUBLISH_TO_SUBSCRIBER, vec![0x100, 0]), vec![R_OK]);
        assert_eq!(call(UNSUBSCRIBE, vec![0x100]), vec![R_OK]);
        assert!(host.gaps().is_empty());
    }
}
