//! On-disk directory entries.

use crate::inode::InodeId;

/// Size of an encoded directory entry.
pub const ENTRY_SIZE: usize = 256;

const ID_SIZE: usize = size_of::<InodeId>();
const HEADER_SIZE: usize = ID_SIZE + 1;

/// Maximum directory entry name length in bytes.
pub const MAX_NAME_LENGTH: usize = ENTRY_SIZE - HEADER_SIZE;

/// A named reference to a filesystem object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectoryEntry {
    id: InodeId,
    length: u8,
    name: [u8; MAX_NAME_LENGTH],
}

impl DirectoryEntry {
    /// Creates a directory entry with a valid name.
    pub fn new(id: InodeId, name: &str) -> Option<Self> {
        if id == 0 || !Self::valid_name(name) {
            return None;
        }

        let mut entry = Self {
            id,
            length: name.len() as u8,
            name: [0; MAX_NAME_LENGTH],
        };

        entry.name[..name.len()].copy_from_slice(name.as_bytes());

        Some(entry)
    }

    /// Returns the referenced inode.
    pub fn id(&self) -> InodeId {
        self.id
    }

    /// Returns the entry name.
    pub fn name(&self) -> &str {
        core::str::from_utf8(&self.name[..usize::from(self.length)]).unwrap()
    }

    /// Checks whether a name is supported.
    pub fn valid_name(name: &str) -> bool {
        !name.is_empty()
            && name.len() <= MAX_NAME_LENGTH
            && name != "."
            && name != ".."
            && !name.contains('/')
            && !name.contains('\0')
    }

    /// Encodes the entry into its on-disk representation.
    pub fn encode(&self) -> [u8; ENTRY_SIZE] {
        let mut bytes = [0; ENTRY_SIZE];

        bytes[..ID_SIZE].copy_from_slice(&self.id.to_le_bytes());
        bytes[ID_SIZE] = self.length;
        bytes[HEADER_SIZE..].copy_from_slice(&self.name);

        bytes
    }

    /// Decodes and validates a stored directory entry.
    pub fn decode(bytes: &[u8; ENTRY_SIZE]) -> Option<Self> {
        let id = InodeId::from_le_bytes(bytes[..ID_SIZE].try_into().unwrap());
        let length = usize::from(bytes[ID_SIZE]);

        if length > MAX_NAME_LENGTH {
            return None;
        }

        let name = core::str::from_utf8(&bytes[HEADER_SIZE..HEADER_SIZE + length]).ok()?;

        Self::new(id, name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_entry() {
        let entry = DirectoryEntry::new(4, "hello.txt").unwrap();

        assert_eq!(entry.id(), 4);
        assert_eq!(entry.name(), "hello.txt");
    }

    #[test]
    fn rejects_invalid_names() {
        for name in ["", ".", "..", "a/b", "a\0b"] {
            assert!(DirectoryEntry::new(4, name).is_none());
        }

        assert!(DirectoryEntry::new(0, "file").is_none());
    }

    #[test]
    fn validates_name_length() {
        let bytes = [b'a'; MAX_NAME_LENGTH + 1];

        let valid = core::str::from_utf8(&bytes[..MAX_NAME_LENGTH]).unwrap();
        let invalid = core::str::from_utf8(&bytes).unwrap();

        assert!(DirectoryEntry::new(4, valid).is_some());
        assert!(DirectoryEntry::new(4, invalid).is_none());
    }

    #[test]
    fn supports_unicode_names() {
        let entry = DirectoryEntry::new(4, "糸.txt").unwrap();

        assert_eq!(entry.name(), "糸.txt");
        assert_eq!(DirectoryEntry::decode(&entry.encode()), Some(entry));
    }

    #[test]
    fn round_trips_entry() {
        let entry = DirectoryEntry::new(42, "file.txt").unwrap();

        assert_eq!(DirectoryEntry::decode(&entry.encode()), Some(entry));
    }

    #[test]
    fn rejects_invalid_encoding() {
        let mut bytes = DirectoryEntry::new(4, "file").unwrap().encode();

        bytes[ID_SIZE] = u8::MAX;
        assert!(DirectoryEntry::decode(&bytes).is_none());

        bytes[ID_SIZE] = 1;
        bytes[HEADER_SIZE] = 0xff;
        assert!(DirectoryEntry::decode(&bytes).is_none());
    }

    #[test]
    fn on_disk_representation() {
        let bytes = DirectoryEntry::new(42, "ito").unwrap().encode();

        assert_eq!(&bytes[..8], &42u64.to_le_bytes());
        assert_eq!(bytes[8], 3);
        assert_eq!(&bytes[9..12], b"ito");
        assert!(bytes[12..].iter().all(|&byte| byte == 0));
    }
}
