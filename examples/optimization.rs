//! Access-driven optimization of physical block representations.

use ito::block::BLOCK_SIZE;
use ito::classification::ClassificationPolicy;
use ito::filesystem::Filesystem;
use ito::inode::InodeKind;
use ito::locality::{LocalityEntry, LocalityTracker};
use ito::memory::MemoryDevice;
use ito::observer::CombinedObserver;
use ito::optimization::OptimizationPolicy;
use ito::tracking::{AccessEntry, AccessTracker, BlockKey};

const LOGICAL_BLOCKS: usize = 4;
const TRAINING_ROUNDS: usize = 8;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut blocks = [[0; BLOCK_SIZE]; 32];
    let mut access_entries = [AccessEntry::new(); 16];
    let mut locality_entries = [LocalityEntry::new(); 16];

    let observer = CombinedObserver::new(
        AccessTracker::new(&mut access_entries),
        LocalityTracker::new(&mut locality_entries),
    );

    let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks))?.with_observer(observer);

    let id = fs.create_path("/data", InodeKind::File)?;

    for index in 0..LOGICAL_BLOCKS {
        let input = [(index + 1) as u8; BLOCK_SIZE];

        fs.write(id, (index * BLOCK_SIZE) as u64, &input)?;
    }

    let mut output = [0; BLOCK_SIZE];

    // Repeatedly access the first two logical blocks.
    for _ in 0..TRAINING_ROUNDS {
        fs.read(id, 0, &mut output)?;
        fs.read(id, BLOCK_SIZE as u64, &mut output)?;
    }

    let classification = ClassificationPolicy::default();
    let policy = OptimizationPolicy::default();

    let before = fs.inode(id)?;

    println!("Before optimization:");
    println!();

    for index in 0..LOGICAL_BLOCKS {
        let key = BlockKey::new(id, index);
        let tracker = fs.observer().first();

        let temperature = classification.classify(tracker.get(key), tracker.clock());

        let reference = before.reference(index).unwrap();

        println!(
            "Block {index}: {:?}, {:?}",
            reference.encoding(),
            temperature,
        );
    }

    let report = fs.optimize_file(id, &classification, &policy)?;

    let after = fs.inode(id)?;

    println!();
    println!("After optimization:");
    println!();

    for index in 0..LOGICAL_BLOCKS {
        let reference = after.reference(index).unwrap();

        println!(
            "Block {index}: {:?}, address: {:?}",
            reference.encoding(),
            reference.address(),
        );
    }

    println!();
    println!("Optimization report:");
    println!("  Examined: {}", report.examined());
    println!("  Unobserved: {}", report.unobserved());
    println!("  Unchanged: {}", report.unchanged());
    println!("  Relocated: {}", report.relocated());
    println!("  Out of space: {}", report.out_of_space());
    println!("  Estimated benefit: {}", report.estimated_benefit());

    println!();
    println!("Observed block locality:");

    for entry in fs.observer().second().entries() {
        if let Some(pair) = entry.pair() {
            println!(
                "  Blocks {} and {}: {} consecutive accesses",
                pair.first().index(),
                pair.second().index(),
                entry.count(),
            );
        }
    }

    // Verify that optimization preserved all logical contents.
    for index in 0..LOGICAL_BLOCKS {
        let expected = [(index + 1) as u8; BLOCK_SIZE];

        fs.read(id, (index * BLOCK_SIZE) as u64, &mut output)?;

        assert_eq!(output, expected);
    }

    fs.flush()?;

    Ok(())
}
