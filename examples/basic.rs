//! Basic filesystem operations using an in-memory device.

use ito::block::BLOCK_SIZE;
use ito::filesystem::Filesystem;
use ito::inode::InodeKind;
use ito::memory::MemoryDevice;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut blocks = [[0; BLOCK_SIZE]; 32];
    let device = MemoryDevice::new(&mut blocks);

    let mut fs = Filesystem::format(device)?;

    fs.create_path("/documents", InodeKind::Directory)?;

    let id = fs.create_path("/documents/hello.txt", InodeKind::File)?;

    fs.write(id, 0, b"Hello from Ito!")?;

    let id = fs.resolve("/documents/hello.txt")?;
    let mut output = [0; 64];

    let count = fs.read(id, 0, &mut output)?;

    println!("{}", std::str::from_utf8(&output[..count])?);

    fs.remove_path("/documents/hello.txt")?;
    fs.remove_path("/documents")?;

    Ok(())
}
