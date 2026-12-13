use super::Error;

/// Normal guest memory. Check permissions and the entire span before copying;
/// return None on failure without partial writes. No host address escapes.
pub trait Memory {
    fn read<const N: usize>(&self, address: u32) -> Option<[u8; N]>;
    fn write<const N: usize>(&mut self, address: u32, bytes: [u8; N]) -> Option<()>;
    /// The default is for an unshared Window. Shared mappings override with a host CAS.
    fn exchange<const N: usize>(&mut self, a: u32, old: [u8; N], new: [u8; N]) -> Option<bool> {
        if self.read::<N>(a)? != old {
            return Some(false);
        }
        self.write(a, new)?;
        Some(true)
    }
}

/// One borrowed read/write mapping, useful for executing an isolated function.
pub struct Window<'a> {
    base: u32,
    data: &'a mut [u8],
}

impl<'a> Window<'a> {
    pub fn new(base: u32, data: &'a mut [u8]) -> Result<Self, Error> {
        if data.len() as u64 + base as u64 > 1 << 32 {
            return Err(Error::DataRange);
        }
        Ok(Self { base, data })
    }
}

impl Memory for Window<'_> {
    fn read<const N: usize>(&self, address: u32) -> Option<[u8; N]> {
        let i = address.checked_sub(self.base)? as usize;
        self.data.get(i..)?.first_chunk().copied()
    }

    fn write<const N: usize>(&mut self, address: u32, bytes: [u8; N]) -> Option<()> {
        let i = address.checked_sub(self.base)? as usize;
        *self.data.get_mut(i..)?.first_chunk_mut()? = bytes;
        Some(())
    }
}

pub(super) fn load<const N: usize>(mem: &impl Memory, address: u32) -> Result<[u8; N], Error> {
    address
        .checked_add(N as u32 - 1)
        .and_then(|_| mem.read(address))
        .ok_or(Error::Memory {
            address,
            write: false,
        })
}

pub(super) fn store<const N: usize>(
    mem: &mut impl Memory,
    address: u32,
    bytes: [u8; N],
) -> Result<(), Error> {
    address
        .checked_add(N as u32 - 1)
        .and_then(|_| mem.write(address, bytes))
        .ok_or(Error::Memory {
            address,
            write: true,
        })
}
