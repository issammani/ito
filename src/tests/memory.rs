use super::*;
use crate::block::BLOCK_SIZE;

#[test]
fn block_count() {
    let mut blocks = [[0; BLOCK_SIZE]; 4];
    let device = MemoryDevice::new(&mut blocks);

    assert_eq!(device.block_count(), 4);
}

#[test]
fn read_existing_block() {
    let mut blocks = [[42; BLOCK_SIZE]; 1];
    let mut device = MemoryDevice::new(&mut blocks);
    let mut output = [0; BLOCK_SIZE];

    device.read_block(0, &mut output).unwrap();

    assert_eq!(output, [42; BLOCK_SIZE]);
}

#[test]
fn write_and_read_block() {
    let mut blocks = [[0; BLOCK_SIZE]; 2];
    let mut device = MemoryDevice::new(&mut blocks);

    let input = [42; BLOCK_SIZE];
    let mut output = [0; BLOCK_SIZE];

    device.write_block(1, &input).unwrap();
    device.read_block(1, &mut output).unwrap();

    assert_eq!(input, output);
}

#[test]
fn writes_do_not_affect_other_blocks() {
    let mut blocks = [[0; BLOCK_SIZE]; 2];
    let mut device = MemoryDevice::new(&mut blocks);
    let mut output = [0; BLOCK_SIZE];

    device.write_block(1, &[42; BLOCK_SIZE]).unwrap();
    device.read_block(0, &mut output).unwrap();

    assert_eq!(output, [0; BLOCK_SIZE]);
}

#[test]
fn read_out_of_bounds() {
    let mut blocks = [[0; BLOCK_SIZE]; 1];
    let mut device = MemoryDevice::new(&mut blocks);
    let mut output = [0; BLOCK_SIZE];

    assert_eq!(
        device.read_block(1, &mut output),
        Err(MemoryError::OutOfBounds)
    );
}

#[test]
fn write_out_of_bounds() {
    let mut blocks = [[0; BLOCK_SIZE]; 1];
    let mut device = MemoryDevice::new(&mut blocks);

    assert_eq!(
        device.write_block(1, &[42; BLOCK_SIZE]),
        Err(MemoryError::OutOfBounds)
    );
}

#[test]
fn oversized_block_address() {
    let mut blocks = [[0; BLOCK_SIZE]; 1];
    let mut device = MemoryDevice::new(&mut blocks);
    let mut output = [0; BLOCK_SIZE];

    assert_eq!(
        device.read_block(u64::MAX, &mut output),
        Err(MemoryError::OutOfBounds)
    );
}

#[test]
fn empty_device() {
    let mut blocks = [];
    let mut device = MemoryDevice::new(&mut blocks);
    let mut output = [0; BLOCK_SIZE];

    assert_eq!(device.block_count(), 0);
    assert_eq!(
        device.read_block(0, &mut output),
        Err(MemoryError::OutOfBounds)
    );
}

#[test]
fn flush_succeeds() {
    let mut blocks = [[0; BLOCK_SIZE]; 1];
    let mut device = MemoryDevice::new(&mut blocks);

    assert_eq!(device.flush(), Ok(()));
}

#[test]
fn data_remains_in_backing_storage() {
    let mut blocks = [[0; BLOCK_SIZE]; 1];

    {
        let mut device = MemoryDevice::new(&mut blocks);
        device.write_block(0, &[42; BLOCK_SIZE]).unwrap();
    }

    assert_eq!(blocks[0], [42; BLOCK_SIZE]);
}
