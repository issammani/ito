//! Operations on persistent filesystem images.

use std::error::Error;
use std::io;
use std::path::Path;

use fuser::MountOption;

use ito::block::{BLOCK_SIZE, BlockDevice};
use ito::file::FileDevice;
use ito::filesystem::Filesystem;
use ito::transaction::StagedBlock;
use ito::volume::Volume;

use crate::adapter::Adapter;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const MIB: u64 = 1024 * 1024;
const JOURNAL_CAPACITY: usize = 256;
const MINIMUM_SIZE_MIB: u64 = 2;

pub fn format(path: &Path, size_mib: u64) -> Result<()> {
    let blocks = image_blocks(size_mib)?;

    let device = FileDevice::create(path, blocks)?;
    let mut slots = staging(JOURNAL_CAPACITY);

    let mut filesystem = Filesystem::format_journaled(device, JOURNAL_CAPACITY, &mut slots)?;

    filesystem.flush()?;

    println!("Created {}", path.display());
    println!("Image size:       {size_mib} MiB");
    println!("Block size:       {BLOCK_SIZE} bytes");
    println!("Total blocks:     {blocks}");
    println!("Journal capacity: {JOURNAL_CAPACITY} blocks");
    println!("Root inode:       {}", filesystem.root());

    Ok(())
}

pub fn info(path: &Path) -> Result<()> {
    let mut device = FileDevice::open(path)?;
    let volume = Volume::open(&mut device)?;

    let blocks = device.block_count();
    let filesystem_blocks = volume.filesystem_block_count();
    let journal_blocks = blocks - filesystem_blocks;

    println!("Ito filesystem");
    println!();
    println!("Image:             {}", path.display());
    println!(
        "Image size:        {}",
        human_bytes(blocks * BLOCK_SIZE as u64)
    );
    println!("Block size:        {BLOCK_SIZE} bytes");
    println!("Total blocks:      {blocks}");
    println!("Filesystem blocks: {filesystem_blocks}");
    println!("Journal blocks:    {journal_blocks}");
    println!("Journal capacity:  {}", volume.journal().capacity());

    Ok(())
}

pub fn stats(path: &Path) -> Result<()> {
    let mut device = FileDevice::open(path)?;
    let volume = Volume::open(&mut device)?;
    let mut slots = staging(volume.journal().capacity());

    let mut filesystem = Filesystem::open_journaled(device, &mut slots)?;

    let stats = filesystem.statistics()?;

    println!("Ito storage statistics");
    println!();
    println!("Image: {}", path.display());
    println!();

    println!("{:<18} {:>12} {:>14}", "Category", "Blocks", "Size");
    println!("{:-<46}", "");

    print_blocks("Total", stats.total_blocks());
    print_blocks("Used", stats.used_blocks());
    print_blocks("Free", stats.free_blocks());

    println!();
    print_blocks("Reserved", stats.reserved_blocks());
    print_blocks("Inodes", stats.inode_blocks());
    print_blocks("Raw data", stats.raw_blocks());
    print_blocks("Packed data", stats.packed_blocks());
    print_blocks("All data", stats.data_blocks());

    println!();
    println!(
        "Utilization: {:.2}%",
        utilization(stats.used_blocks(), stats.total_blocks())
    );

    Ok(())
}

pub fn mount(path: &Path, mountpoint: &Path) -> Result<()> {
    let mut device = FileDevice::open(path)?;
    let volume = Volume::open(&mut device)?;
    let mut slots = staging(volume.journal().capacity());

    let filesystem = Filesystem::open_journaled(device, &mut slots)?;

    let adapter = Adapter::new(filesystem);

    println!("Mounting {} at {}", path.display(), mountpoint.display());

    fuser::mount2(
        adapter,
        mountpoint,
        &[
            MountOption::RW,
            MountOption::FSName("ito".into()),
            MountOption::DefaultPermissions,
            MountOption::NoSuid,
            MountOption::NoDev,
        ],
    )?;

    Ok(())
}

fn staging(capacity: usize) -> Vec<StagedBlock> {
    (0..capacity).map(|_| StagedBlock::new()).collect()
}

fn image_blocks(size_mib: u64) -> io::Result<u64> {
    if size_mib < MINIMUM_SIZE_MIB {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("image size must be at least {MINIMUM_SIZE_MIB} MiB"),
        ));
    }

    let bytes = size_mib
        .checked_mul(MIB)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "image size is too large"))?;

    Ok(bytes / BLOCK_SIZE as u64)
}

fn utilization(used: u64, total: u64) -> f64 {
    if total == 0 {
        return 0.0;
    }

    used as f64 / total as f64 * 100.0
}

fn print_blocks(label: &str, blocks: u64) {
    println!(
        "{label:<18} {blocks:>12} {:>14}",
        human_bytes(blocks * BLOCK_SIZE as u64)
    );
}

fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];

    if bytes < 1024 {
        return format!("{bytes} B");
    }

    let mut value = bytes as f64;
    let mut unit = 0;

    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }

    format!("{value:.2} {}", UNITS[unit])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_image_size_to_blocks() {
        assert_eq!(image_blocks(64).unwrap(), 16_384);
    }

    #[test]
    fn accepts_minimum_image_size() {
        assert_eq!(image_blocks(2).unwrap(), 512);
    }

    #[test]
    fn rejects_small_images() {
        assert!(image_blocks(0).is_err());
        assert!(image_blocks(1).is_err());
    }

    #[test]
    fn rejects_overflowing_image_size() {
        assert!(image_blocks(u64::MAX).is_err());
    }

    #[test]
    fn allocates_journal_staging() {
        assert_eq!(staging(16).len(), 16);
        assert_eq!(staging(JOURNAL_CAPACITY).len(), JOURNAL_CAPACITY);
    }

    #[test]
    fn formats_bytes() {
        assert_eq!(human_bytes(0), "0 B");
        assert_eq!(human_bytes(512), "512 B");
        assert_eq!(human_bytes(1024), "1.00 KiB");
        assert_eq!(human_bytes(4096), "4.00 KiB");
        assert_eq!(human_bytes(MIB), "1.00 MiB");
        assert_eq!(human_bytes(64 * MIB), "64.00 MiB");
        assert_eq!(human_bytes(1024 * MIB), "1.00 GiB");
    }

    #[test]
    fn calculates_utilization() {
        assert_eq!(utilization(0, 100), 0.0);
        assert_eq!(utilization(25, 100), 25.0);
        assert_eq!(utilization(100, 100), 100.0);
        assert_eq!(utilization(0, 0), 0.0);
    }
}
