//! Physical storage of logical blocks.

use crate::allocator::BlockKind;
use crate::block::{BLOCK_SIZE, Block, BlockDevice};
use crate::block_ref::BlockRef;
use crate::encoding::{Adaptive, Encoding};
use crate::error::FilesystemError;
use crate::inode::{Inode, MAX_BLOCKS};
use crate::packed::{PAYLOAD_CAPACITY, PackedError, PackedPage};

use crate::observer::AccessObserver;

use super::Filesystem;

impl<D: BlockDevice, T: AccessObserver> Filesystem<D, T> {
    /// Reads and decodes a logical block.
    pub(super) fn read_physical(
        &mut self,
        reference: BlockRef,
        output: &mut Block,
    ) -> Result<(), FilesystemError<D::Error>> {
        let Some(address) = reference.address() else {
            output.fill(0);
            return Ok(());
        };

        match reference.encoding() {
            Encoding::Zero => Err(FilesystemError::InvalidReference),
            Encoding::Raw => self
                .device
                .read_block(address, output)
                .map_err(FilesystemError::Device),
            Encoding::Rle => {
                let mut block = [0; BLOCK_SIZE];

                self.device
                    .read_block(address, &mut block)
                    .map_err(FilesystemError::Device)?;

                let page =
                    PackedPage::open(&mut block).map_err(|_| FilesystemError::InvalidReference)?;

                let payload = page
                    .read(reference.offset() as u16, reference.length() as u16)
                    .map_err(|_| FilesystemError::InvalidReference)?;

                Adaptive::decode(reference.encoding(), payload, output)
                    .map_err(|_| FilesystemError::InvalidReference)
            }
        }
    }

    /// Stores a logical block using an appropriate representation.
    pub(super) fn store_physical(
        &mut self,
        inode: &Inode,
        previous: BlockRef,
        block: &Block,
    ) -> Result<BlockRef, FilesystemError<D::Error>> {
        let mut encoded = [0; BLOCK_SIZE];

        let representation =
            Adaptive::encode(block, &mut encoded).map_err(|_| FilesystemError::InvalidReference)?;

        match representation.encoding() {
            Encoding::Zero => Ok(BlockRef::zero()),
            Encoding::Rle if representation.size() <= PAYLOAD_CAPACITY => {
                let payload = &encoded[..representation.size()];

                if previous.encoding() == Encoding::Rle && previous.length() == payload.len() {
                    self.overwrite_packed(previous, payload)
                } else {
                    self.store_packed(inode, payload)
                }
            }
            _ => self.store_raw(previous, block),
        }
    }

    /// Stores a dedicated raw block.
    pub(super) fn store_raw(
        &mut self,
        previous: BlockRef,
        block: &Block,
    ) -> Result<BlockRef, FilesystemError<D::Error>> {
        let existing = if previous.encoding() == Encoding::Raw {
            previous.address()
        } else {
            None
        };

        let address = match existing {
            Some(address) => address,
            None => self.allocator.allocate(&mut self.device)?,
        };

        if let Err(error) = self.device.write_block(address, block) {
            if existing.is_none() {
                self.allocator.free(&mut self.device, address)?;
            }

            return Err(FilesystemError::Device(error));
        }

        BlockRef::raw(address).ok_or(FilesystemError::InvalidReference)
    }

    /// Replaces a packed payload without changing its allocation.
    fn overwrite_packed(
        &mut self,
        reference: BlockRef,
        payload: &[u8],
    ) -> Result<BlockRef, FilesystemError<D::Error>> {
        let address = reference
            .address()
            .ok_or(FilesystemError::InvalidReference)?;

        if payload.len() != reference.length() {
            return Err(FilesystemError::InvalidReference);
        }

        let mut block = [0; BLOCK_SIZE];

        self.device
            .read_block(address, &mut block)
            .map_err(FilesystemError::Device)?;

        {
            let page =
                PackedPage::open(&mut block).map_err(|_| FilesystemError::InvalidReference)?;

            page.read(reference.offset() as u16, reference.length() as u16)
                .map_err(|_| FilesystemError::InvalidReference)?;
        }

        block[reference.offset()..reference.end()].copy_from_slice(payload);

        self.device
            .write_block(address, &block)
            .map_err(FilesystemError::Device)?;

        Ok(reference)
    }

    /// Stores a compressed payload in an inode's packed pages.
    fn store_packed(
        &mut self,
        inode: &Inode,
        payload: &[u8],
    ) -> Result<BlockRef, FilesystemError<D::Error>> {
        let mut block = [0; BLOCK_SIZE];

        for index in 0..MAX_BLOCKS {
            let reference = inode
                .reference(index)
                .ok_or(FilesystemError::InvalidReference)?;

            if reference.encoding() != Encoding::Rle {
                continue;
            }

            let address = reference
                .address()
                .ok_or(FilesystemError::InvalidReference)?;

            // Examine each packed page only once.
            if (0..index).any(|previous| inode.block(previous) == Some(address)) {
                continue;
            }

            self.device
                .read_block(address, &mut block)
                .map_err(FilesystemError::Device)?;

            let mut page =
                PackedPage::open(&mut block).map_err(|_| FilesystemError::InvalidReference)?;

            match page.insert(payload) {
                Ok(allocation) => {
                    let reference = BlockRef::new(
                        address,
                        allocation.offset(),
                        allocation.length(),
                        Encoding::Rle,
                    )
                    .ok_or(FilesystemError::InvalidReference)?;

                    self.device
                        .write_block(address, page.as_block())
                        .map_err(FilesystemError::Device)?;

                    return Ok(reference);
                }
                Err(PackedError::OutOfSpace) => continue,
                Err(_) => return Err(FilesystemError::InvalidReference),
            }
        }

        // No existing page has enough contiguous free space.
        let mut page = PackedPage::format(&mut block);

        let allocation = page
            .insert(payload)
            .map_err(|_| FilesystemError::InvalidReference)?;

        let address = self
            .allocator
            .allocate_kind(&mut self.device, BlockKind::Packed)?;

        if let Err(error) = self.device.write_block(address, page.as_block()) {
            self.allocator.free(&mut self.device, address)?;

            return Err(FilesystemError::Device(error));
        }

        BlockRef::new(
            address,
            allocation.offset(),
            allocation.length(),
            Encoding::Rle,
        )
        .ok_or(FilesystemError::InvalidReference)
    }

    /// Releases the physical representation of a logical block.
    pub(super) fn release_physical(
        &mut self,
        reference: BlockRef,
    ) -> Result<(), FilesystemError<D::Error>> {
        let Some(address) = reference.address() else {
            return Ok(());
        };

        match reference.encoding() {
            Encoding::Zero => Err(FilesystemError::InvalidReference),
            Encoding::Raw => {
                self.allocator.free(&mut self.device, address)?;

                Ok(())
            }
            Encoding::Rle => {
                let mut block = [0; BLOCK_SIZE];

                self.device
                    .read_block(address, &mut block)
                    .map_err(FilesystemError::Device)?;

                let mut page =
                    PackedPage::open(&mut block).map_err(|_| FilesystemError::InvalidReference)?;

                page.remove(reference.offset() as u16, reference.length() as u16)
                    .map_err(|_| FilesystemError::InvalidReference)?;

                if page.is_empty() {
                    self.allocator.free(&mut self.device, address)?;
                } else {
                    self.device
                        .write_block(address, page.as_block())
                        .map_err(FilesystemError::Device)?;
                }

                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inode::InodeKind;
    use crate::memory::MemoryDevice;

    #[test]
    fn stores_zero_block_without_allocation() {
        let mut blocks = [[0; BLOCK_SIZE]; 4];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let inode = Inode::new(InodeKind::File);

        let reference = fs
            .store_physical(&inode, BlockRef::zero(), &[0; BLOCK_SIZE])
            .unwrap();

        assert!(reference.is_zero());

        assert!(!fs.allocator.is_allocated(&mut fs.device, 3).unwrap());
    }

    #[test]
    fn stores_and_reads_compressed_block() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let inode = Inode::new(InodeKind::File);
        let input = [42; BLOCK_SIZE];
        let mut output = [0; BLOCK_SIZE];

        let reference = fs.store_physical(&inode, BlockRef::zero(), &input).unwrap();

        assert_eq!(reference.encoding(), Encoding::Rle);

        fs.read_physical(reference, &mut output).unwrap();

        assert_eq!(input, output);
    }

    #[test]
    fn stores_incompressible_block_as_raw() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let inode = Inode::new(InodeKind::File);
        let input = core::array::from_fn(|index| index as u8);
        let mut output = [0; BLOCK_SIZE];

        let reference = fs.store_physical(&inode, BlockRef::zero(), &input).unwrap();

        assert_eq!(reference.encoding(), Encoding::Raw);

        fs.read_physical(reference, &mut output).unwrap();

        assert_eq!(input, output);
    }

    #[test]
    fn shares_packed_page_within_inode() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let mut inode = Inode::new(InodeKind::File);

        let first = fs
            .store_physical(&inode, BlockRef::zero(), &[1; BLOCK_SIZE])
            .unwrap();

        inode.set_reference(0, first).unwrap();

        let second = fs
            .store_physical(&inode, BlockRef::zero(), &[2; BLOCK_SIZE])
            .unwrap();

        assert_eq!(first.address(), second.address());
        assert!(!first.overlaps(&second));
    }

    #[test]
    fn preserves_neighboring_packed_payloads() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let mut inode = Inode::new(InodeKind::File);

        let first = fs
            .store_physical(&inode, BlockRef::zero(), &[1; BLOCK_SIZE])
            .unwrap();

        inode.set_reference(0, first).unwrap();

        let second = fs
            .store_physical(&inode, BlockRef::zero(), &[2; BLOCK_SIZE])
            .unwrap();

        fs.release_physical(first).unwrap();

        let mut output = [0; BLOCK_SIZE];

        fs.read_physical(second, &mut output).unwrap();

        assert_eq!(output, [2; BLOCK_SIZE]);
    }

    #[test]
    fn reclaims_empty_packed_page() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let inode = Inode::new(InodeKind::File);

        let reference = fs
            .store_physical(&inode, BlockRef::zero(), &[42; BLOCK_SIZE])
            .unwrap();

        let address = reference.address().unwrap();

        fs.release_physical(reference).unwrap();

        assert!(!fs.allocator.is_allocated(&mut fs.device, address).unwrap());
    }

    #[test]
    fn does_not_share_pages_between_inodes() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let first = Inode::new(InodeKind::File);
        let second = Inode::new(InodeKind::File);

        let first = fs
            .store_physical(&first, BlockRef::zero(), &[42; BLOCK_SIZE])
            .unwrap();

        let second = fs
            .store_physical(&second, BlockRef::zero(), &[42; BLOCK_SIZE])
            .unwrap();

        assert_ne!(first.address(), second.address());
    }

    #[test]
    fn overwrites_packed_payload_without_changing_mapping() {
        let mut blocks = [[0; BLOCK_SIZE]; 4];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let mut inode = Inode::new(InodeKind::File);

        let first = fs
            .store_physical(&inode, BlockRef::zero(), &[1; BLOCK_SIZE])
            .unwrap();

        inode.set_reference(0, first).unwrap();

        let second = fs.store_physical(&inode, first, &[2; BLOCK_SIZE]).unwrap();

        assert_eq!(first, second);

        let mut output = [0; BLOCK_SIZE];

        fs.read_physical(second, &mut output).unwrap();

        assert_eq!(output, [2; BLOCK_SIZE]);
    }

    #[test]
    fn overwriting_packed_payload_preserves_neighbors() {
        let mut blocks = [[0; BLOCK_SIZE]; 4];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();

        let mut inode = Inode::new(InodeKind::File);

        let first = fs
            .store_physical(&inode, BlockRef::zero(), &[1; BLOCK_SIZE])
            .unwrap();

        inode.set_reference(0, first).unwrap();

        let second = fs
            .store_physical(&inode, BlockRef::zero(), &[2; BLOCK_SIZE])
            .unwrap();

        inode.set_reference(1, second).unwrap();

        let replacement = fs.store_physical(&inode, first, &[3; BLOCK_SIZE]).unwrap();

        assert_eq!(replacement, first);

        let mut output = [0; BLOCK_SIZE];

        fs.read_physical(replacement, &mut output).unwrap();
        assert_eq!(output, [3; BLOCK_SIZE]);

        fs.read_physical(second, &mut output).unwrap();
        assert_eq!(output, [2; BLOCK_SIZE]);
    }
}
