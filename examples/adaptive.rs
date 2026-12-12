//! Adaptive physical representations of logical blocks.

use std::collections::BTreeSet;

use ito::block::BLOCK_SIZE;
use ito::filesystem::Filesystem;
use ito::inode::InodeKind;
use ito::memory::MemoryDevice;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut blocks = [[0; BLOCK_SIZE]; 32];
    let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks))?;

    let id = fs.create_path("/data", InodeKind::File)?;

    let raw: [u8; BLOCK_SIZE] = core::array::from_fn(|index| index as u8);

    fs.write(id, 0, &[0; BLOCK_SIZE])?;
    fs.write(id, BLOCK_SIZE as u64, &[42; BLOCK_SIZE])?;
    fs.write(id, BLOCK_SIZE as u64 * 2, &[17; BLOCK_SIZE])?;
    fs.write(id, BLOCK_SIZE as u64 * 3, &raw)?;

    let inode = fs.inode(id)?;
    let logical_blocks = inode.size().div_ceil(BLOCK_SIZE as u64) as usize;

    let mut physical = BTreeSet::new();

    println!("Logical block representations:");
    println!();

    for index in 0..logical_blocks {
        let reference = inode.reference(index).unwrap();

        if let Some(address) = reference.address() {
            physical.insert(address);
        }

        println!(
            "Block {index}: {:?}, address: {:?}, payload: {} bytes",
            reference.encoding(),
            reference.address(),
            reference.length(),
        );
    }

    let logical_bytes = inode.size();
    let physical_bytes = physical.len() * BLOCK_SIZE;
    let savings = 1.0 - physical_bytes as f64 / logical_bytes as f64;

    println!();
    println!("Logical size: {logical_bytes} bytes");
    println!("Physical data size: {physical_bytes} bytes");
    println!("Storage savings: {:.2}%", savings * 100.0);

    Ok(())
}
