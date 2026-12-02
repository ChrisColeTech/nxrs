//! am:app: the application's view of installed add-on content (3dbrew `Application Manager
//! Services`, Azahar `am_app.cpp` / `am.cpp`). nxrs installs no DLC titles and no tickets, so the
//! lists answer empty and a title-info lookup answers not found, as the reference does for a title
//! with no TMD. Senran Kagura 2 opens the service at boot and throws its GetServiceHandle failure
//! to err:f when it is missing. Commands not listed here are refused with a gap line.

use crate::hle::{Host, Reply, Request, R_INVALID_CMD, R_OK};
use runtime3ds::Process3ds;

/// ListDLCContentInfos (0x10030142: count, media type, title id, start index; one mapped
/// output buffer) -> result, number written
pub const LIST_DLC_CONTENT_INFOS: u32 = 0x1003;
/// GetDLCTitleInfos (0x10050084: media type, count; mapped title-id list, mapped output) ->
/// result, both buffers back
pub const GET_DLC_TITLE_INFOS: u32 = 0x1005;
/// ListDataTitleTicketInfos (0x10070102: count, title id, start index; one mapped output
/// buffer) -> result, number written
pub const LIST_DATA_TITLE_TICKET_INFOS: u32 = 0x1007;

/// the title-id high word of add-on content (Azahar `TID_HIGH_DLC`)
pub const TID_HIGH_DLC: u32 = 0x0004_008C;
/// Result(InvalidTIDInList 60, AM 32, InvalidArgument 7, Usage 28): a non-DLC title in a DLC call
pub const R_INVALID_TID_IN_LIST: u32 = 0xE0E0_803C;
/// Result(NotFound 1018, AM 32, InvalidState 5, Permanent 27): the title is not installed
pub const R_TITLE_NOT_FOUND: u32 = 0xD8A0_83FA;

fn title_id(low: u32, high: u32) -> u64 {
    (high as u64) << 32 | low as u64
}

pub fn command(host: &Host, process: &Process3ds, _tls: u32, request: &Request) -> Reply {
    match request.cmd {
        LIST_DLC_CONTENT_INFOS => {
            let title = title_id(request.word(2), request.word(3));
            if (title >> 32) as u32 != TID_HIGH_DLC {
                return Reply::err(R_INVALID_TID_IN_LIST);
            }
            host.say(format!("am:app: ListDLCContentInfos {title:016x} -> none installed"));
            Reply::new(vec![R_OK, 0], 0)
        }
        GET_DLC_TITLE_INFOS => {
            let count = request.word(1);
            let list = request.translated.get(1).copied().unwrap_or(0);
            let mut result = R_OK;
            for i in 0..count {
                let at = list.wrapping_add(8 * i);
                let title = title_id(process.memory.read32(at), process.memory.read32(at + 4));
                if (title >> 32) as u32 != TID_HIGH_DLC {
                    result = R_INVALID_TID_IN_LIST;
                    break;
                }
                result = R_TITLE_NOT_FOUND;
            }
            host.say(format!("am:app: GetDLCTitleInfos ({count} titles) -> {result:#010x}"));
            let mut words = vec![result];
            words.extend((0..4).map(|i| request.translated.get(i).copied().unwrap_or(0)));
            Reply::new(words, 4)
        }
        LIST_DATA_TITLE_TICKET_INFOS => {
            let title = title_id(request.word(1), request.word(2));
            host.say(format!("am:app: ListDataTitleTicketInfos {title:016x} -> no tickets"));
            Reply::new(vec![R_OK, 0], 0)
        }
        other => {
            host.gap(format!("am:app: command {other:#06x} not implemented"));
            Reply::err(R_INVALID_CMD)
        }
    }
}
