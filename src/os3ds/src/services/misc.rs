//! misc: the small services a title may only open (mic, cam, boss, frd, news, ndm, ir, nim:aoc).
//! ndm:u's daemon controls answer: there are no network daemons headless, so suspending, resuming
//! or overriding them has nothing to change (3dbrew `NDM Services`). frd:u's, boss:U's and
//! nim:aoc's library handshakes answer (3DS-MOON; nim:aoc for Senran Kagura 2). Every other
//! command is refused with a gap line naming it (plan §4's "defer/refuse" rows).

use crate::hle::{Host, Reply, Request, R_INVALID_CMD, R_OK};
use runtime3ds::Process3ds;

/// ndm:u daemon controls: Enter/LeaveExclusiveState 1/2, Suspend/ResumeDaemons 6/7,
/// Suspend/ResumeScheduler 8/9, OverrideDefaultDaemons 0x14, ResetDefaultDaemons 0x15
const NDM_CONTROLS: [u32; 8] = [0x0001, 0x0002, 0x0006, 0x0007, 0x0008, 0x0009, 0x0014, 0x0015];
/// ndm:u QueryExclusiveMode
const NDM_QUERY_EXCLUSIVE_MODE: u32 = 0x0003;
/// frd:u SetClientSdkVersion (0x00320042: version, process-id descriptor), the friend library's
/// handshake (3dbrew `Friend Services`)
pub const FRD_SET_CLIENT_SDK_VERSION: u32 = 0x0032;
/// boss:U InitializeSession (0x00010082: program id, process-id descriptor), the BOSS library's
/// handshake (3dbrew `BOSSU:InitializeSession`)
pub const BOSS_INITIALIZE_SESSION: u32 = 0x0001;
/// nim:aoc Initialize (0x00210000), the add-on-content shop library's handshake. Senran Kagura 2
/// sends it right after opening the service at boot and throws a failure to err:f. Azahar
/// registers nim:aoc with no handlers and answers every command 0 (`ReportUnimplementedFunction`);
/// here only this handshake answers, and the shop's commands (they need the eShop) are refused
pub const NIM_AOC_INITIALIZE: u32 = 0x0021;
/// frd:u GetMyFriendKey (0x00050000 -> result, FriendKey: id, unknown, u64 friend code)
pub const FRD_GET_MY_FRIEND_KEY: u32 = 0x0005;
/// frd:u GetMyPresence (0x00080000 -> result, static buffer 0 holding MyPresence, 0x12C bytes)
pub const FRD_GET_MY_PRESENCE: u32 = 0x0008;
/// frd:u GetFriendKeyList (0x00110080: unknown, count -> result, friends, static buffer 0 of
/// count FriendKeys)
pub const FRD_GET_FRIEND_KEY_LIST: u32 = 0x0011;
const MY_PRESENCE_SIZE: u32 = 0x12C;
const FRIEND_KEY_SIZE: u32 = 16;

/// frd:u as Azahar's `frd.cpp` answers it: this console has no friend account (key zero), an
/// empty presence and no friends. 3DS-MOON: Moon read all three at boot; refused, they left its
/// output buffers unset and it later formatted a string from a garbage pointer (0x5910521)
fn frd(host: &Host, process: &Process3ds, tls: u32, request: &Request) -> Option<Reply> {
    // a reply's static buffer: the receiving thread's static buffer 0 (TLS+0x184)
    let zeros_to_buffer = |size: u32| {
        let target = process.memory.read32(tls.wrapping_add(0x184));
        process.memory.write_bytes(target, &vec![0u8; size as usize]);
        ((size << 14) | 2, target)
    };
    Some(match request.cmd {
        FRD_GET_MY_FRIEND_KEY => Reply::new(vec![R_OK, 0, 0, 0, 0], 0),
        FRD_GET_MY_PRESENCE => {
            let (descriptor, target) = zeros_to_buffer(MY_PRESENCE_SIZE);
            Reply::new(vec![R_OK, descriptor, target], 2)
        }
        FRD_GET_FRIEND_KEY_LIST => {
            let count = request.word(1).min(100);
            let (descriptor, target) = zeros_to_buffer(count * FRIEND_KEY_SIZE);
            host.say(format!("frd:u: GetFriendKeyList (room for {count}) -> no friends"));
            Reply::new(vec![R_OK, 0, descriptor, target], 2)
        }
        _ => return None,
    })
}

pub fn command(
    host: &Host,
    process: &Process3ds,
    tls: u32,
    name: &'static str,
    request: &Request,
) -> Reply {
    if name == "frd:u" {
        if let Some(reply) = frd(host, process, tls, request) {
            return reply;
        }
    }
    if name == "ndm:u" {
        if NDM_CONTROLS.contains(&request.cmd) {
            host.say(format!("ndm:u: daemon control {:#06x} (no daemons headless)", request.cmd));
            return Reply::ok();
        }
        if request.cmd == NDM_QUERY_EXCLUSIVE_MODE {
            return Reply::new(vec![R_OK, 0], 0);
        }
    }
    let handshake = matches!(
        (name, request.cmd),
        ("frd:u", FRD_SET_CLIENT_SDK_VERSION) | ("boss:U", BOSS_INITIALIZE_SESSION) | ("nim:aoc", NIM_AOC_INITIALIZE)
    );
    if handshake {
        host.say(format!("{name}: handshake {:#06x} ({:#x})", request.cmd, request.word(0)));
        return Reply::ok();
    }
    host.gap(format!("{name}: command {:#06x} refused (this service is deferred)", request.cmd));
    Reply::err(R_INVALID_CMD)
}
