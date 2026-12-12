//! Persistent filesystem storage using a disk image.

use std::env;
use std::io;

use ito::file::FileDevice;
use ito::filesystem::Filesystem;
use ito::inode::InodeKind;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = env::args_os().nth(1).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "Usage: persistent <image-path>",
        )
    })?;

    {
        let device = FileDevice::create(&path, 256)?;
        let mut fs = Filesystem::format(device)?;

        let id = fs.create_path("/hello.txt", InodeKind::File)?;

        fs.write(id, 0, b"Hello from persistent storage!")?;
        fs.flush()?;
    }

    {
        let device = FileDevice::open(&path)?;
        let mut fs = Filesystem::open(device)?;

        let id = fs.resolve("/hello.txt")?;
        let mut output = [0; 64];

        let count = fs.read(id, 0, &mut output)?;

        println!("{}", std::str::from_utf8(&output[..count])?);
    }

    Ok(())
}
