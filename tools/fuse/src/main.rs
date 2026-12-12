//! FUSE adapter for Ito.

mod adapter;

use std::env;
use std::error::Error;
use std::io;
use std::path::PathBuf;

use fuser::MountOption;
use ito::file::FileDevice;
use ito::filesystem::Filesystem;
use ito::transaction::StagedBlock;
use ito::volume::Volume;

use adapter::Adapter;

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = env::args_os().skip(1);

    let image = args.next().map(PathBuf::from);
    let mountpoint = args.next().map(PathBuf::from);

    let (Some(image), Some(mountpoint)) = (image, mountpoint) else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "usage: ito-fuse <image> <mountpoint>",
        )
        .into());
    };

    if args.next().is_some() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "unexpected arguments").into());
    }

    let mut device = FileDevice::open(image)?;
    let volume = Volume::open(&mut device)?;
    let capacity = volume.journal().capacity();

    let mut slots: Vec<StagedBlock> = (0..capacity).map(|_| StagedBlock::new()).collect();

    let filesystem = Filesystem::open_journaled(device, &mut slots)?;

    let adapter = Adapter::new(filesystem);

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
