//! apt: the applet lifecycle. The state machine answers the SDK's init and menu-state calls from
//! the 3dbrew `NS and APT Services` table; the two Initialize events are real kernel events so a
//! `svcWaitSynchronization` on them works.

use crate::hle::{Host, Reply, Request, R_OK, R_INVALID_CMD};
use super::swkbd;
use runtime3ds::Process3ds;

pub const GET_LOCK_HANDLE: u32 = 0x0001;
pub const INITIALIZE: u32 = 0x0002;
pub const ENABLE: u32 = 0x0003;
pub const FINALIZE: u32 = 0x0004;
pub const GET_APPLET_MAN_INFO: u32 = 0x0005;
pub const GET_APPLET_INFO: u32 = 0x0006;
pub const GET_LAST_SIGNALED_APPLET_ID: u32 = 0x0007;
pub const COUNT_REGISTERED_APPLET: u32 = 0x0008;
pub const IS_REGISTERED: u32 = 0x0009;
pub const GET_ATTRIBUTE: u32 = 0x000A;
pub const INQUIRE_NOTIFICATION: u32 = 0x000B;
pub const RECEIVE_PARAMETER: u32 = 0x000D;
pub const GLANCE_PARAMETER: u32 = 0x000E;
pub const CANCEL_PARAMETER: u32 = 0x000F;
pub const GET_PREPARATION_STATE: u32 = 0x0013;
pub const PREPARE_TO_START_LIBRARY_APPLET: u32 = 0x0018;
pub const SEND_PARAMETER: u32 = 0x000C;
pub const START_LIBRARY_APPLET: u32 = 0x001E;
pub const SEND_CAPTURE_BUFFER_INFO: u32 = 0x0040;
pub const RECEIVE_CAPTURE_BUFFER_INFO: u32 = 0x0041;

/// Azahar's APT results (`ErrCodes::ParameterPresent` = 2 and `ErrorDescription::AlreadyExists`
/// = 1020 with Applet / InvalidState / Status; NotFound = 1018 with Applet / NotFound / Status)
pub const R_PARAMETER_PRESENT: u32 = 0xC8A0_3802;
pub const R_ALREADY_EXISTS: u32 = 0xC8A0_3BFC;
pub const R_PARAMETER_NOT_FOUND: u32 = 0xC880_3BFA;
pub const SET_PREPARATION_STATE: u32 = 0x0014;
pub const REPLY_SLEEP_QUERY: u32 = 0x003E;
pub const REPLY_SLEEP_NOTIFICATION_COMPLETE: u32 = 0x003F;
pub const NOTIFY_TO_WAIT: u32 = 0x0043;
pub const GET_SHARED_FONT: u32 = 0x0044;
pub const GET_PROGRAM_ID: u32 = 0x0058;
pub const APPLET_UTILITY: u32 = 0x004B;
pub const GET_PROGRAM_INFO: u32 = 0x0048;
pub const SET_FATAL_ERRDISP_MODE: u32 = 0x004C;
pub const GET_APPLET_PROGRAM_INFO: u32 = 0x004D;
pub const HARDWARE_RESET_ASYNC: u32 = 0x004E;
pub const SET_APPLICATION_CPU_TIME_LIMIT: u32 = 0x004F;
pub const GET_APPLICATION_CPU_TIME_LIMIT: u32 = 0x0050;
pub const GET_STARTUP_ARGUMENT: u32 = 0x0051;
pub const SET_SCREEN_CAPTURE_POST_PERMISSION: u32 = 0x0055;
pub const GET_SCREEN_CAPTURE_POST_PERMISSION: u32 = 0x0056;
pub const GET_CAPTURE_INFO: u32 = 0x004A;
pub const GET_TARGET_PLATFORM: u32 = 0x0101;
pub const CHECK_NEW_3DS: u32 = 0x0102;
pub const GET_APPLICATION_RUNNING_MODE: u32 = 0x0103;
pub const IS_STANDARD_MEMORY_LAYOUT: u32 = 0x0104;

/// the application applet id and POS_APP
const APP_ID: u32 = 0x300;

/// APT signal type Wakeup (3dbrew `NS and APT Services` §Signal)
pub const SIGNAL_WAKEUP: u32 = 1;

pub fn command(host: &Host, process: &Process3ds, tls: u32, request: &Request) -> Reply {
    match request.cmd {
        GET_LOCK_HANDLE => {
            // the APT lock is one kernel mutex APT owns, created unlocked; each GetLockHandle
            // copies a handle to it (the app waits on it and releases it like any mutex)
            let lock = {
                let mut state = host.state.lock().unwrap();
                *state.apt_lock.get_or_insert_with(|| process.create_mutex(false, 0))
            };
            let copy = process.duplicate_handle(lock, 0).unwrap_or(lock);
            host.say(format!("apt: GetLockHandle -> {copy:#x} (kernel mutex {lock:#x})"));
            Reply::new(vec![R_OK, 0, 0, 0, copy], 2)
        }
        INITIALIZE => {
            // response: result, translation descriptor 0x04000000 + the notification and
            // parameter events (one-shot). An application starts with a Wakeup parameter
            // pending, so the parameter event starts signaled.
            let notification = process.create_event(0);
            let parameter = process.create_event(0);
            process.signal_event(parameter);
            {
                let mut state = host.state.lock().unwrap();
                state.apt.initialized = true;
                state.apt.applet_id = request.word(0).max(APP_ID);
                state.apt.applet_pos = request.word(1) & 0b111;
                state.apt.parameter_pending = true;
                state.apt.next_parameter = Some(crate::hle::AptParameter {
                    sender: 0,
                    destination: state.apt.applet_id,
                    signal: SIGNAL_WAKEUP,
                    object: 0,
                    buffer: Vec::new(),
                });
                state.apt_parameter_event = Some(parameter);
            }
            host.say(format!(
                "apt: Initialize appID {:#x}, attr {:#x} (notification {notification:#x}, parameter {parameter:#x})",
                request.word(0),
                request.word(1)
            ));
            Reply::new(vec![R_OK, 0x0400_0000, notification, parameter], 3)
        }
        ENABLE => {
            host.state.lock().unwrap().apt.enabled = true;
            Reply::ok()
        }
        FINALIZE => {
            let mut state = host.state.lock().unwrap();
            state.apt.enabled = false;
            state.apt.initialized = false;
            Reply::ok()
        }
        GET_APPLET_MAN_INFO => {
            let pos = request.word(0);
            let state = host.state.lock().unwrap();
            let app = state.apt.applet_id;
            Reply::new(vec![R_OK, pos, app, 0x101, app], 0)
        }
        GET_APPLET_INFO => {
            let state = host.state.lock().unwrap();
            let app = request.word(0);
            // the system applets the SDK checks for (e.g. the home menu) report a registered,
            // loaded title; the application itself reports this title
            let tid = if app == APP_ID || app == state.apt.applet_id {
                0x0004_0000_0006_2300u64
            } else if app >= 0x100 {
                0x0004_0030_0000_0101u64
            } else {
                0
            };
            Reply::new(
                vec![R_OK, tid as u32, (tid >> 32) as u32, 0, 1, 1, state.apt.applet_pos],
                0,
            )
        }
        GET_LAST_SIGNALED_APPLET_ID => {
            let id = host.state.lock().unwrap().apt.last_signaled;
            Reply::new(vec![R_OK, id], 0)
        }
        COUNT_REGISTERED_APPLET => Reply::new(vec![R_OK, 1], 0),
        IS_REGISTERED => {
            let app = request.word(0);
            // a library applet is registered while it sits in the library slot (Azahar
            // `IsRegistered`); the system applets and the application as before
            let registered = if (0x400..0x500).contains(&app) || app == swkbd::SOFTWARE_KEYBOARD_1 {
                host.state.lock().unwrap().apt.library.as_ref().is_some_and(|a| a.id == app)
            } else {
                app == APP_ID || app >= 0x100
            };
            Reply::new(vec![R_OK, registered as u32], 0)
        }
        GET_ATTRIBUTE => Reply::new(vec![R_OK, 0], 0),
        INQUIRE_NOTIFICATION => Reply::new(vec![R_OK, 0], 0),
        RECEIVE_PARAMETER | GLANCE_PARAMETER => {
            // Azahar `GlanceParameter` / `ReceiveParameter`: the parameter waiting for this
            // applet (the application starts with APT's Wakeup); Glance leaves it, Receive takes
            // it. Words: AppID, buffer size.
            let (app, capacity) = (request.word(0), request.word(1) as usize);
            let parameter = host.state.lock().unwrap().apt.next_parameter.clone();
            let Some(parameter) = parameter else {
                // 3dbrew's "no parameter pending" result
                return Reply::err(0xC8A0_CFFA);
            };
            if parameter.destination != app {
                // Azahar: NotFound (Applet, NotFound, Status) when it is for another applet
                return Reply::err(R_PARAMETER_NOT_FOUND);
            }
            if request.cmd == RECEIVE_PARAMETER {
                // delivered: the parameter event's one-shot signal is consumed with it
                let event = {
                    let mut state = host.state.lock().unwrap();
                    state.apt.next_parameter = None;
                    state.apt.parameter_pending = false;
                    state.apt_parameter_event
                };
                if let Some(event) = event {
                    process.clear_event(event);
                }
            }
            host.say(format!(
                "apt: {} -> signal {:#x} from {:#x} ({} bytes, object {:#x})",
                if request.cmd == RECEIVE_PARAMETER { "ReceiveParameter" } else { "GlanceParameter" },
                parameter.signal,
                parameter.sender,
                parameter.buffer.len(),
                parameter.object
            ));
            // response (3dbrew 0x000D0104): result, sender AppID, signal type, actual parameter
            // size; a move-handle descriptor + handle, and the static buffer descriptor + the
            // receiving thread's static buffer 0 (TLS+0x184), which holds the payload
            let size = parameter.buffer.len().min(capacity);
            let buffer = process.memory.read32(tls.wrapping_add(0x184));
            if size > 0 {
                process.memory.write_bytes(buffer, &parameter.buffer[..size]);
            }
            let descriptor = ((capacity as u32) << 14) | 2;
            Reply::new(
                vec![R_OK, parameter.sender, parameter.signal, size as u32, 0x10, parameter.object, descriptor, buffer],
                4,
            )
        }
        SEND_PARAMETER => {
            // Azahar `SendParameter`: words source, destination, signal, buffer size; translate:
            // a handle descriptor + handle, a static buffer descriptor + address. A parameter
            // for the HLE library applet goes to it; the application never sends to itself here.
            let (sender, destination, signal, size) =
                (request.word(0), request.word(1), request.word(2), request.word(3) as usize);
            let object = request.translated.get(1).copied().unwrap_or(0);
            let address = request.translated.get(3).copied().unwrap_or(0);
            let mut buffer = vec![0u8; size];
            if address != 0 && size > 0 {
                process.memory.read_bytes(address, &mut buffer);
            }
            if host.state.lock().unwrap().apt.next_parameter.is_some() {
                return Reply::err(R_PARAMETER_PRESENT);
            }
            let is_library = host.state.lock().unwrap().apt.library.as_ref().is_some_and(|a| a.id == destination);
            if !is_library {
                host.gap(format!(
                    "apt: SendParameter from {sender:#x} to {destination:#x} (signal {signal:#x}): no such applet runs"
                ));
                return Reply::err(R_PARAMETER_NOT_FOUND);
            }
            let parameter = crate::hle::AptParameter { sender, destination, signal, object, buffer };
            match swkbd::receive(host, process, parameter) {
                Ok(()) => Reply::ok(),
                Err(why) => {
                    host.gap(format!("apt: SendParameter to the software keyboard: {why}"));
                    Reply::err(R_INVALID_CMD)
                }
            }
        }
        START_LIBRARY_APPLET => {
            // Azahar `StartLibraryApplet`: words AppID, buffer size; translate: a handle
            // descriptor + handle (the text memory), a static buffer descriptor + address (the
            // config). The applet gets the Wakeup with both.
            let (applet, size) = (request.word(0), request.word(1) as usize);
            let object = request.translated.get(1).copied().unwrap_or(0);
            let address = request.translated.get(3).copied().unwrap_or(0);
            let mut buffer = vec![0u8; size];
            if address != 0 && size > 0 {
                process.memory.read_bytes(address, &mut buffer);
            }
            let parent = {
                let state = host.state.lock().unwrap();
                if state.apt.next_parameter.is_some() {
                    return Reply::err(R_PARAMETER_PRESENT);
                }
                match &state.apt.library {
                    Some(library) if library.id == applet => library.parent,
                    _ => {
                        drop(state);
                        host.gap(format!("apt: StartLibraryApplet {applet:#x} before it was prepared"));
                        return Reply::err(R_INVALID_CMD);
                    }
                }
            };
            host.say(format!("apt: StartLibraryApplet {applet:#x} ({size:#x}-byte parameter, object {object:#x})"));
            let parameter = crate::hle::AptParameter {
                sender: parent,
                destination: applet,
                signal: swkbd::SIGNAL_WAKEUP,
                object,
                buffer,
            };
            match swkbd::receive(host, process, parameter) {
                Ok(()) => Reply::ok(),
                Err(why) => {
                    host.gap(format!("apt: StartLibraryApplet {applet:#x}: {why}"));
                    Reply::err(R_INVALID_CMD)
                }
            }
        }
        CANCEL_PARAMETER => {
            // Azahar `CancelParameter`: words check sender, sender AppID, check receiver,
            // receiver AppID; the pending parameter is dropped when it matches. Answers whether
            // it was (Senran Kagura 2 cancels the keyboard's callback Message after glancing at
            // it, then sends its verdict)
            let (check_sender, sender) = (request.word(0) & 0xFF != 0, request.word(1));
            let (check_receiver, receiver) = (request.word(2) & 0xFF != 0, request.word(3));
            let mut state = host.state.lock().unwrap();
            let cancelled = state.apt.next_parameter.as_ref().is_some_and(|p| {
                (!check_sender || p.sender == sender) && (!check_receiver || p.destination == receiver)
            });
            if cancelled {
                state.apt.next_parameter = None;
                state.apt.parameter_pending = false;
            }
            Reply::new(vec![R_OK, cancelled as u32], 0)
        }
        SEND_CAPTURE_BUFFER_INFO => {
            // Azahar `SendCaptureBufferInfo`: word size; translate: the static buffer
            let size = request.word(0) as usize;
            let address = request.translated.get(1).copied().unwrap_or(0);
            let mut info = vec![0u8; size.min(0x100)];
            if address != 0 {
                process.memory.read_bytes(address, &mut info);
            }
            host.state.lock().unwrap().apt.capture_buffer_info = info;
            Reply::ok()
        }
        RECEIVE_CAPTURE_BUFFER_INFO => {
            // Azahar `ReceiveCaptureBufferInfo`: word size -> the real size and the info in the
            // receiving thread's static buffer 0
            let size = request.word(0) as usize;
            let info = host.state.lock().unwrap().apt.capture_buffer_info.clone();
            let real = info.len().min(size);
            let buffer = process.memory.read32(tls.wrapping_add(0x184));
            process.memory.write_bytes(buffer, &info[..real]);
            Reply::new(vec![R_OK, real as u32, ((size as u32) << 14) | 2, buffer], 2)
        }
        GET_PREPARATION_STATE => {
            let preparation = host.state.lock().unwrap().apt.preparation;
            Reply::new(vec![R_OK, preparation], 0)
        }
        SET_PREPARATION_STATE => {
            host.state.lock().unwrap().apt.preparation = request.word(0);
            Reply::ok()
        }
        REPLY_SLEEP_QUERY => {
            // 3dbrew APT:ReplySleepQuery (0x003E0080): AppID, reply (0 reject, 1 accept, 2
            // later). The applet manager keeps the answer for the next sleep request (Azahar
            // records it the same way); no sleep query is pending headless, so nothing else moves
            let reply = request.word(1);
            host.state.lock().unwrap().apt.sleep_reply = Some(reply);
            host.say(format!("apt: ReplySleepQuery appID {:#x} reply {reply}", request.word(0)));
            Reply::ok()
        }
        REPLY_SLEEP_NOTIFICATION_COMPLETE => {
            // 3dbrew APT:ReplySleepNotificationComplete (0x003F0040): AppID; the title is done
            // with a sleep it was told about. With no sleep in progress there is nothing to finish.
            host.say(format!("apt: ReplySleepNotificationComplete appID {:#x}", request.word(0)));
            Reply::ok()
        }
        NOTIFY_TO_WAIT => Reply::ok(),
        GET_SHARED_FONT => {
            // a zero page for now: W4 owns the font. The map address is ours to pick, outside the
            // exe/heap/stack/LINEAR windows; the caller maps the returned handle there.
            let handle = host.register_shared(process, crate::hle::SharedKind::Other, 0x1000);
            match handle {
                Some(handle) => {
                    host.gap("apt:GetSharedFont returns a zero page (the real shared font is 3DS-W4)");
                    Reply::new(vec![R_OK, 0x1E00_0000, 0, handle], 2)
                }
                None => Reply::err(crate::hle::R_INVALID),
            }
        }
        GET_PROGRAM_ID => Reply::new(vec![R_OK, 0x0006_2300, 0x0004_0000], 0),
        APPLET_UTILITY => {
            // word 1 = utility id. There is no applet manager headless (no home menu, no other
            // applet), so the utility is named in the ledger; its out-value is 0 (none).
            host.say(format!("apt: AppletUtility id {:#x}", request.word(0)));
            host.gap(format!(
                "apt: AppletUtility {:#x} has no applet manager behind it (answered 0)",
                request.word(0)
            ));
            Reply::new(vec![R_OK, 0], 0)
        }
        GET_PROGRAM_INFO | GET_APPLET_PROGRAM_INFO => {
            host.gap(format!("apt: command {:#06x} (program info) not implemented", request.cmd));
            Reply::err(R_INVALID_CMD)
        }
        SET_FATAL_ERRDISP_MODE => Reply::ok(),
        HARDWARE_RESET_ASYNC | GET_CAPTURE_INFO => {
            host.gap(format!("apt: command {:#06x} refused headless", request.cmd));
            Reply::err(R_INVALID_CMD)
        }
        SET_APPLICATION_CPU_TIME_LIMIT => Reply::ok(),
        GET_APPLICATION_CPU_TIME_LIMIT => Reply::new(vec![R_OK, 0], 0),
        GET_STARTUP_ARGUMENT => Reply::new(vec![R_OK, 0, 0], 0),
        SET_SCREEN_CAPTURE_POST_PERMISSION => Reply::ok(),
        GET_SCREEN_CAPTURE_POST_PERMISSION => Reply::new(vec![R_OK, 0], 0),
        GET_TARGET_PLATFORM => Reply::new(vec![R_OK, 0], 0),
        CHECK_NEW_3DS => Reply::new(vec![R_OK, 0], 0),
        GET_APPLICATION_RUNNING_MODE => Reply::new(vec![R_OK, 0], 0),
        IS_STANDARD_MEMORY_LAYOUT => Reply::new(vec![R_OK, 1], 0),
        PREPARE_TO_START_LIBRARY_APPLET => {
            // 3dbrew APT:PrepareToStartLibraryApplet (0x00180040): AppID. Azahar
            // `AppletManager::PrepareToStartLibraryApplet`: refused while a parameter is pending
            // or a library applet is registered; then the HLE applet is created in the library
            // slot (registered, its parent the caller). Only the software keyboard is built; the
            // others stop here by name.
            let applet = request.word(0);
            let mut state = host.state.lock().unwrap();
            if state.apt.next_parameter.is_some() {
                return Reply::err(R_PARAMETER_PRESENT);
            }
            if state.apt.library.is_some() {
                return Reply::err(R_ALREADY_EXISTS);
            }
            if applet != swkbd::SOFTWARE_KEYBOARD && applet != swkbd::SOFTWARE_KEYBOARD_1 {
                drop(state);
                host.gap(format!(
                    "apt: PrepareToStartLibraryApplet {applet:#x} ({}): only the software keyboard is built",
                    library_applet_name(applet)
                ));
                return Reply::err(R_INVALID_CMD);
            }
            let parent = state.apt.applet_id;
            state.apt.library = Some(swkbd::LibraryApplet::new(applet, parent));
            drop(state);
            host.say(format!("apt: PrepareToStartLibraryApplet {applet:#x} ({})", library_applet_name(applet)));
            Reply::ok()
        }
        other => {
            host.gap(format!("apt: command {other:#010x} not implemented"));
            Reply::err(R_INVALID_CMD)
        }
    }
}

/// the library applets' names (Azahar `AppletId`)
pub fn library_applet_name(applet: u32) -> &'static str {
    match applet {
        0x401 => "the software keyboard",
        0x402 => "the Mii selector",
        0x404 => "Pnote",
        0x405 => "Snote",
        0x406 => "the error display",
        0x407 => "the eShop (mint)",
        0x408 => "the Circle Pad Pro calibration (extrapad)",
        0x409 => "the memo library",
        _ => "an unknown applet",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hle::Host;
    use runtime3ds::context;
    use runtime3ds::dispatch::Library;
    use runtime3ds::mem::{Kind, Memory, Perm, State};
    use runtime3ds::BootOptions;
    use std::sync::Arc;

    fn process() -> (Arc<Memory>, Box<Process3ds>) {
        let memory = Arc::new(Memory::new().unwrap());
        memory
            .map(0x0800_0000, 0x0010_0000, Perm::Rw, State::Private, Kind::Heap)
            .unwrap();
        let library = unsafe {
            Library::linked(context::ABI, [].as_ptr(), 0, std::ptr::null(), 0, std::ptr::null(), 0)
        };
        (memory.clone(), Box::new(Process3ds::new(library, memory, BootOptions::default())))
    }

    fn request(cmd: u32, params: Vec<u32>) -> Request {
        Request { cmd, normal: params.len(), translate: 0, params, translated: Vec::new() }
    }

    #[test]
    fn initialize_then_enable_sets_the_state() {
        let host = Host::new(std::env::temp_dir(), Vec::new());
        let (_memory, process) = process();
        let reply = command(&host, &process, 0, &request(INITIALIZE, vec![0x300, 0]));
        assert_eq!(reply.words[0], R_OK);
        assert_eq!(reply.translate, 3);
        assert_eq!(reply.words[1], 0x0400_0000);
        assert_ne!(reply.words[2], 0, "notification event");
        assert_ne!(reply.words[3], 0, "resume event");
        assert!(host.state.lock().unwrap().apt.initialized);
        command(&host, &process, 0, &request(ENABLE, vec![]));
        assert!(host.state.lock().unwrap().apt.enabled);
    }

    #[test]
    fn get_applet_man_info_answers_the_menu_state() {
        let host = Host::new(std::env::temp_dir(), Vec::new());
        let (_memory, process) = process();
        command(&host, &process, 0, &request(INITIALIZE, vec![0x300, 0]));
        let reply = command(&host, &process, 0, &request(GET_APPLET_MAN_INFO, vec![0]));
        assert_eq!(reply.words, vec![R_OK, 0, 0x300, 0x101, 0x300]);
    }

    /// 3DS-W5b: an application starts with the Wakeup parameter pending and nothing in the
    /// notification slot: the notification event stays unsignaled (a poll on it times out) while
    /// the parameter event is ready, InquireNotification answers none, and a ReplySleepQuery is
    /// kept for the applet manager
    #[test]
    fn the_notification_event_is_quiet_until_a_notification_exists() {
        let host = Host::new(std::env::temp_dir(), Vec::new());
        let (_memory, process) = process();
        let init = command(&host, &process, 0, &request(INITIALIZE, vec![0x300, 0]));
        let (notification, parameter) = (init.words[2], init.words[3]);
        assert!(!process.try_acquire(notification, 0), "no notification is queued at start");
        assert!(process.try_acquire(parameter, 0), "the Wakeup parameter is");
        let inquire = command(&host, &process, 0, &request(INQUIRE_NOTIFICATION, vec![0x300]));
        assert_eq!(inquire.words, vec![R_OK, 0]);
        let reply = command(&host, &process, 0, &request(REPLY_SLEEP_QUERY, vec![0x300, 1]));
        assert_eq!(reply.words[0], R_OK);
        assert_eq!(host.state.lock().unwrap().apt.sleep_reply, Some(1));
        assert!(host.gaps().is_empty(), "{:?}", host.gaps());
    }

    /// a library applet other than the keyboard stops by name
    #[test]
    fn an_unbuilt_library_applet_stops_by_name() {
        let host = Host::new(std::env::temp_dir(), Vec::new());
        let (_memory, process) = process();
        // the start-up Wakeup taken first (a pending parameter refuses any prepare)
        let pending = command(&host, &process, 0, &request(PREPARE_TO_START_LIBRARY_APPLET, vec![0x401]));
        assert_eq!(pending.words[0], R_PARAMETER_PRESENT);
        command(&host, &process, 0, &request(RECEIVE_PARAMETER, vec![0x300, 0]));
        let reply = command(&host, &process, 0, &request(PREPARE_TO_START_LIBRARY_APPLET, vec![0x406]));
        assert_eq!(reply.words[0], R_INVALID_CMD);
        let gaps = host.gaps();
        assert!(gaps[0].0.contains("0x406 (the error display)"), "{gaps:?}");
    }

    fn with_translate(cmd: u32, params: Vec<u32>, translated: Vec<u32>) -> Request {
        Request { cmd, normal: params.len(), translate: translated.len(), params, translated }
    }

    /// Senran Kagura 2's name entry, the way the SDK drives the keyboard (Azahar's applet
    /// manager + SoftwareKeyboard): prepare, registered, the capture Request answered with a
    /// Response carrying a shared memory, Start with the config and the text memory, then
    /// WakeupByExit from 0x401 with the config back (OK of two buttons, the text's length) and
    /// keyboard_text ("Player") in the text memory
    #[test]
    fn the_software_keyboard_answers_through_the_apt_parameters() {
        // SAFETY: tests in this binary read NXOS_SWKBD only through the keyboard
        unsafe { std::env::set_var("NXOS_SWKBD", "auto") };
        let host = Host::new(std::env::temp_dir(), Vec::new());
        let (memory, process) = process();
        let tls = 0x0800_0000;
        let receive_at = 0x0800_1000;
        memory.write32(tls + 0x184, receive_at);
        let init = command(&host, &process, tls, &request(INITIALIZE, vec![0x300, 0]));
        let parameter_event = init.words[3];
        let wake = command(&host, &process, tls, &request(RECEIVE_PARAMETER, vec![0x300, 0x1000]));
        assert_eq!((wake.words[0], wake.words[2]), (R_OK, SIGNAL_WAKEUP));

        assert_eq!(command(&host, &process, tls, &request(PREPARE_TO_START_LIBRARY_APPLET, vec![0x401])).words[0], R_OK);
        assert_eq!(command(&host, &process, tls, &request(IS_REGISTERED, vec![0x401])).words, vec![R_OK, 1]);

        // the capture-buffer Request
        let capture_at = 0x0800_2000;
        memory.write32(capture_at, 0x7BC00);
        let sent = command(
            &host,
            &process,
            tls,
            &with_translate(SEND_PARAMETER, vec![0x300, 0x401, swkbd::SIGNAL_REQUEST, 0x20], vec![0, 0, (0x20 << 14) | 2, capture_at]),
        );
        assert_eq!(sent.words[0], R_OK);
        assert!(process.try_acquire(parameter_event, 0), "the Response signals the parameter event");
        let response = command(&host, &process, tls, &request(RECEIVE_PARAMETER, vec![0x300, 0x1000]));
        assert_eq!((response.words[1], response.words[2]), (0x401, swkbd::SIGNAL_RESPONSE));
        assert_ne!(response.words[5], 0, "the Response moves a shared memory to the title");

        // Start: two buttons, max 8, not empty and not blank; the text memory at 0x08010000
        let text_at = 0x0801_0000;
        let text_memory = process.create_memory_block(text_at, 0x1000);
        let config_at = 0x0800_3000;
        let mut config = vec![0u8; swkbd::CONFIG_SIZE];
        config[4] = 1;
        config[8] = 2;
        config[0x20] = 8;
        config[0x120..0x124].copy_from_slice(&u32::MAX.to_le_bytes());
        memory.write_bytes(config_at, &config);
        let started = command(
            &host,
            &process,
            tls,
            &with_translate(START_LIBRARY_APPLET, vec![0x401, 0x400], vec![0x10, text_memory, (0x400 << 14) | 2, config_at]),
        );
        assert_eq!(started.words[0], R_OK);
        let began = std::time::Instant::now();
        while !process.try_acquire(parameter_event, 0) {
            assert!(began.elapsed().as_secs() < 5, "the keyboard never answered: {:?}", host.gaps());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let exit = command(&host, &process, tls, &request(RECEIVE_PARAMETER, vec![0x300, 0x1000]));
        assert_eq!((exit.words[0], exit.words[1], exit.words[2], exit.words[3]), (R_OK, 0x401, swkbd::SIGNAL_WAKEUP_BY_EXIT, 0x400));
        let mut back = vec![0u8; 0x400];
        memory.read_bytes(receive_at, &mut back);
        assert_eq!(u32::from_le_bytes(back[0x138..0x13C].try_into().unwrap()), 2, "D1Click1: OK of two");
        assert_eq!(u16::from_le_bytes([back[0x148], back[0x149]]), 6, "'Player' is six units");
        let mut text = [0u8; 14];
        memory.read_bytes(text_at, &mut text);
        assert_eq!(&text, b"P\0l\0a\0y\0e\0r\0\0\0");
        assert_eq!(command(&host, &process, tls, &request(IS_REGISTERED, vec![0x401])).words, vec![R_OK, 0], "the slot is free again");
    }

    /// a keyboard whose title checks the text itself (Senran Kagura 2): the Message with the
    /// config comes first; the title glances at it, cancels it (CancelParameter answers 1 and
    /// the slot is empty) and sends its verdict (OK), then WakeupByExit follows
    #[test]
    fn the_title_checks_the_keyboard_text_through_a_message() {
        // SAFETY: tests in this binary read NXOS_SWKBD only through the keyboard
        unsafe { std::env::set_var("NXOS_SWKBD", "auto") };
        let host = Host::new(std::env::temp_dir(), Vec::new());
        let (memory, process) = process();
        let tls = 0x0800_0000;
        let receive_at = 0x0800_1000;
        memory.write32(tls + 0x184, receive_at);
        let init = command(&host, &process, tls, &request(INITIALIZE, vec![0x300, 0]));
        let parameter_event = init.words[3];
        command(&host, &process, tls, &request(RECEIVE_PARAMETER, vec![0x300, 0x1000]));
        command(&host, &process, tls, &request(PREPARE_TO_START_LIBRARY_APPLET, vec![0x401]));
        let text_memory = process.create_memory_block(0x0801_0000, 0x1000);
        let config_at = 0x0800_3000;
        let mut config = vec![0u8; swkbd::CONFIG_SIZE];
        config[4] = 1;
        config[0x18] = 1 << 5; // the callback filter
        config[0x20] = 15;
        config[0x120..0x124].copy_from_slice(&u32::MAX.to_le_bytes());
        memory.write_bytes(config_at, &config);
        let start = with_translate(START_LIBRARY_APPLET, vec![0x401, 0x400], vec![0x10, text_memory, (0x400 << 14) | 2, config_at]);
        assert_eq!(command(&host, &process, tls, &start).words[0], R_OK);
        let began = std::time::Instant::now();
        while !process.try_acquire(parameter_event, 0) {
            assert!(began.elapsed().as_secs() < 5, "no Message: {:?}", host.gaps());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let glance = command(&host, &process, tls, &request(GLANCE_PARAMETER, vec![0x300, 0x1000]));
        assert_eq!((glance.words[1], glance.words[2]), (0x401, swkbd::SIGNAL_MESSAGE));
        let cancel = command(&host, &process, tls, &request(CANCEL_PARAMETER, vec![0, 0, 1, 0x300]));
        assert_eq!(cancel.words, vec![R_OK, 1], "the Message for 0x300 is cancelled");
        // the verdict: the config back with callback_result 0 (OK)
        let mut verdict = vec![0u8; 0x400];
        memory.read_bytes(receive_at, &mut verdict);
        verdict[0x14C..0x150].copy_from_slice(&0u32.to_le_bytes());
        memory.write_bytes(config_at, &verdict);
        let send = with_translate(SEND_PARAMETER, vec![0x300, 0x401, swkbd::SIGNAL_MESSAGE, 0x400], vec![0, 0, (0x400 << 14) | 2, config_at]);
        assert_eq!(command(&host, &process, tls, &send).words[0], R_OK, "no parameter is left to block it");
        let exit = command(&host, &process, tls, &request(RECEIVE_PARAMETER, vec![0x300, 0x1000]));
        assert_eq!((exit.words[1], exit.words[2]), (0x401, swkbd::SIGNAL_WAKEUP_BY_EXIT));
    }

    #[test]
    fn an_unknown_apt_command_is_a_gap() {
        let host = Host::new(std::env::temp_dir(), Vec::new());
        let (_memory, process) = process();
        let reply = command(&host, &process, 0, &request(0x00FF_0000, vec![]));
        assert_eq!(reply.words[0], R_INVALID_CMD);
        assert_eq!(host.gaps()[0].1, 1);
    }
}
