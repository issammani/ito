//! Persistent journal commit records.

use crate::block::{BLOCK_SIZE, Block};
use crate::journal::{MAX_ENTRIES, checksum};

const MAGIC: [u8; 8] = *b"ITOJNL\0\0";
const VERSION: u32 = 1;

const MAGIC_END: usize = 8;
const VERSION_END: usize = 12;
const COUNT_END: usize = 16;
const DESCRIPTOR_CHECKSUM_END: usize = 20;
const CONTROL_CHECKSUM_OFFSET: usize = BLOCK_SIZE - 4;

/// Persistent journal control state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Control {
    Empty,
    Committed {
        count: usize,
        descriptor_checksum: u32,
    },
}

impl Control {
    pub(super) fn encode(&self) -> Block {
        let mut block = [0; BLOCK_SIZE];

        let Self::Committed {
            count,
            descriptor_checksum,
        } = self
        else {
            return block;
        };

        block[..MAGIC_END].copy_from_slice(&MAGIC);

        block[MAGIC_END..VERSION_END].copy_from_slice(&VERSION.to_le_bytes());

        block[VERSION_END..COUNT_END].copy_from_slice(&(*count as u32).to_le_bytes());

        block[COUNT_END..DESCRIPTOR_CHECKSUM_END]
            .copy_from_slice(&descriptor_checksum.to_le_bytes());

        let crc = checksum(&block[..CONTROL_CHECKSUM_OFFSET]);

        block[CONTROL_CHECKSUM_OFFSET..].copy_from_slice(&crc.to_le_bytes());

        block
    }

    pub(super) fn decode(block: &Block) -> Option<Self> {
        if block.iter().all(|&byte| byte == 0) {
            return Some(Self::Empty);
        }

        if block[..MAGIC_END] != MAGIC {
            return None;
        }

        let version = u32::from_le_bytes(block[MAGIC_END..VERSION_END].try_into().ok()?);

        if version != VERSION {
            return None;
        }

        let expected = u32::from_le_bytes(block[CONTROL_CHECKSUM_OFFSET..].try_into().ok()?);

        if checksum(&block[..CONTROL_CHECKSUM_OFFSET]) != expected {
            return None;
        }

        if block[DESCRIPTOR_CHECKSUM_END..CONTROL_CHECKSUM_OFFSET]
            .iter()
            .any(|&byte| byte != 0)
        {
            return None;
        }

        let count = u32::from_le_bytes(block[VERSION_END..COUNT_END].try_into().ok()?) as usize;

        if count == 0 || count > MAX_ENTRIES {
            return None;
        }

        let descriptor_checksum =
            u32::from_le_bytes(block[COUNT_END..DESCRIPTOR_CHECKSUM_END].try_into().ok()?);

        Some(Self::Committed {
            count,
            descriptor_checksum,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn committed() -> Control {
        Control::Committed {
            count: 8,
            descriptor_checksum: 0x1234_5678,
        }
    }

    #[test]
    fn empty_control_is_zero_filled() {
        assert_eq!(Control::Empty.encode(), [0; BLOCK_SIZE]);
    }

    #[test]
    fn decodes_empty_control() {
        assert_eq!(Control::decode(&[0; BLOCK_SIZE]), Some(Control::Empty));
    }

    #[test]
    fn committed_control_round_trip() {
        let control = committed();

        assert_eq!(Control::decode(&control.encode()), Some(control));
    }

    #[test]
    fn rejects_invalid_magic() {
        let mut block = committed().encode();
        block[0] ^= 1;

        assert_eq!(Control::decode(&block), None);
    }

    #[test]
    fn rejects_invalid_version() {
        let mut block = committed().encode();
        block[MAGIC_END] ^= 1;

        assert_eq!(Control::decode(&block), None);
    }

    #[test]
    fn rejects_corrupted_control() {
        let mut block = committed().encode();
        block[COUNT_END] ^= 1;

        assert_eq!(Control::decode(&block), None);
    }

    #[test]
    fn rejects_corrupted_checksum() {
        let mut block = committed().encode();
        block[BLOCK_SIZE - 1] ^= 1;

        assert_eq!(Control::decode(&block), None);
    }

    #[test]
    fn rejects_zero_entry_count() {
        let control = Control::Committed {
            count: 0,
            descriptor_checksum: 0,
        };

        assert_eq!(Control::decode(&control.encode()), None);
    }

    #[test]
    fn rejects_excessive_entry_count() {
        let control = Control::Committed {
            count: MAX_ENTRIES + 1,
            descriptor_checksum: 0,
        };

        assert_eq!(Control::decode(&control.encode()), None);
    }

    #[test]
    fn accepts_maximum_entry_count() {
        let control = Control::Committed {
            count: MAX_ENTRIES,
            descriptor_checksum: 0,
        };

        assert_eq!(Control::decode(&control.encode()), Some(control));
    }
}
