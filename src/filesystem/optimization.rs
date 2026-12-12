//! Execution of adaptive file optimization.

use crate::block::{BLOCK_SIZE, BlockDevice};
use crate::classification::{ClassificationPolicy, Temperature};
use crate::encoding::{Adaptive, Encoding};
use crate::error::{AllocatorError, FilesystemError};
use crate::inode::{InodeId, InodeKind};
use crate::observer::AccessObserver;
use crate::optimization::{
    AccessHistory, OptimizationDecision, OptimizationPolicy, OptimizationReport,
    RepresentationEstimate,
};
use crate::tracking::BlockKey;

use super::{Filesystem, RelocationTarget};

impl<D: BlockDevice, T: AccessObserver + AccessHistory> Filesystem<D, T> {
    /// Optimizes the physical representations of a file's logical blocks.
    ///
    /// Blocks without access history are left unchanged.
    /// Candidates requiring unavailable storage are skipped.
    ///
    /// An error may leave a partially completed optimization pass.
    /// Optimization does not contribute to recorded access history.
    pub fn optimize_file(
        &mut self,
        id: InodeId,
        classification: &ClassificationPolicy,
        policy: &OptimizationPolicy,
    ) -> Result<OptimizationReport, FilesystemError<D::Error>> {
        let inode = self.inode(id)?;

        if inode.kind() != InodeKind::File {
            return Err(FilesystemError::NotAFile);
        }

        self.validate_references(id, &inode)?;

        let logical_blocks = inode.size().div_ceil(BLOCK_SIZE as u64) as usize;
        let mut report = OptimizationReport::new();
        let mut block = [0; BLOCK_SIZE];

        for index in 0..logical_blocks {
            let key = BlockKey::new(id, index);
            let temperature = self.observer.temperature(key, classification);

            if temperature == Temperature::Unobserved {
                report.record_unobserved();
                continue;
            }

            let reference = inode
                .reference(index)
                .ok_or(FilesystemError::InvalidReference)?;

            self.read_physical(reference, &mut block)?;

            let current = RepresentationEstimate::new(reference.encoding(), reference.length());

            let selected = Adaptive::select(&block);

            let adaptive = RepresentationEstimate::new(selected.encoding(), selected.size());

            let raw = RepresentationEstimate::new(Encoding::Raw, BLOCK_SIZE);

            let decision = best_decision(
                policy.evaluate(temperature, current, adaptive),
                policy.evaluate(temperature, current, raw),
            );

            let OptimizationDecision::Relocate { encoding, benefit } = decision else {
                report.record_unchanged();
                continue;
            };

            let target = match encoding {
                Encoding::Raw => RelocationTarget::Raw,
                Encoding::Zero | Encoding::Rle => RelocationTarget::Adaptive,
            };

            match self.relocate_block(id, index, target) {
                Ok(true) => report.record_relocated(benefit),
                Ok(false) => report.record_unchanged(),
                Err(FilesystemError::Allocator(AllocatorError::OutOfSpace)) => {
                    report.record_out_of_space();
                }
                Err(error) => return Err(error),
            }
        }

        Ok(report)
    }
}

fn best_decision(
    first: OptimizationDecision,
    second: OptimizationDecision,
) -> OptimizationDecision {
    match (first, second) {
        (OptimizationDecision::Keep, decision) | (decision, OptimizationDecision::Keep) => decision,
        (
            OptimizationDecision::Relocate { benefit: a, .. },
            OptimizationDecision::Relocate { benefit: b, .. },
        ) => {
            if a >= b {
                first
            } else {
                second
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access::AccessKind;
    use crate::cost::{CostModel, CostWeights};
    use crate::memory::MemoryDevice;
    use crate::tracking::{AccessEntry, AccessTracker};

    #[test]
    fn promotes_hot_compressed_blocks() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut entries = [AccessEntry::new(); 4];

        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks))
            .unwrap()
            .with_observer(AccessTracker::new(&mut entries));

        let id = fs.create(InodeKind::File).unwrap();
        let input = [42; BLOCK_SIZE];
        let mut output = [0; BLOCK_SIZE];

        fs.write(id, 0, &input).unwrap();

        for _ in 0..8 {
            fs.read(id, 0, &mut output).unwrap();
        }

        let report = fs
            .optimize_file(
                id,
                &ClassificationPolicy::default(),
                &OptimizationPolicy::default(),
            )
            .unwrap();

        assert_eq!(report.examined(), 1);
        assert_eq!(report.relocated(), 1);
        assert!(report.estimated_benefit() > 0);

        let reference = fs.inode(id).unwrap().reference(0).unwrap();

        assert_eq!(reference.encoding(), Encoding::Raw);

        fs.read(id, 0, &mut output).unwrap();

        assert_eq!(output, input);
    }

    #[test]
    fn preserves_unobserved_blocks() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let id = fs.create(InodeKind::File).unwrap();

        fs.write(id, 0, &[42; BLOCK_SIZE]).unwrap();

        let report = fs
            .optimize_file(
                id,
                &ClassificationPolicy::default(),
                &OptimizationPolicy::default(),
            )
            .unwrap();

        assert_eq!(report.examined(), 1);
        assert_eq!(report.unobserved(), 1);
        assert_eq!(report.relocated(), 0);
    }

    #[test]
    fn compresses_cold_blocks_under_storage_pressure() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut entries = [AccessEntry::new(); 4];

        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks))
            .unwrap()
            .with_observer(AccessTracker::new(&mut entries));

        let id = fs.create(InodeKind::File).unwrap();

        fs.write(id, 0, &[42; BLOCK_SIZE]).unwrap();
        fs.relocate_block(id, 0, RelocationTarget::Raw).unwrap();

        fs.observer_mut()
            .record(BlockKey::new(id, 1), AccessKind::Read);

        let classification = ClassificationPolicy::new(8, 0);

        let model = CostModel::new(CostWeights {
            storage: 4,
            ..CostWeights::default()
        });

        let policy = OptimizationPolicy::new(model, 1, 64, 4096);

        let report = fs.optimize_file(id, &classification, &policy).unwrap();

        assert_eq!(report.relocated(), 1);

        let reference = fs.inode(id).unwrap().reference(0).unwrap();

        assert_eq!(reference.encoding(), Encoding::Rle);
    }

    #[test]
    fn skips_relocation_when_device_is_full() {
        let mut blocks = [[0; BLOCK_SIZE]; 5];
        let mut entries = [AccessEntry::new(); 4];

        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks))
            .unwrap()
            .with_observer(AccessTracker::new(&mut entries));

        let id = fs.create(InodeKind::File).unwrap();
        let input = [42; BLOCK_SIZE];

        fs.write(id, 0, &input).unwrap();

        let classification = ClassificationPolicy::new(1, 128);

        let report = fs
            .optimize_file(id, &classification, &OptimizationPolicy::default())
            .unwrap();

        assert_eq!(report.examined(), 1);
        assert_eq!(report.out_of_space(), 1);
        assert_eq!(report.relocated(), 0);

        let mut output = [0; BLOCK_SIZE];

        fs.read(id, 0, &mut output).unwrap();

        assert_eq!(output, input);
    }

    #[test]
    fn optimization_preserves_access_history() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut entries = [AccessEntry::new(); 4];

        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks))
            .unwrap()
            .with_observer(AccessTracker::new(&mut entries));

        let id = fs.create(InodeKind::File).unwrap();
        let key = BlockKey::new(id, 0);

        fs.write(id, 0, &[42; BLOCK_SIZE]).unwrap();

        let previous = *fs.observer().get(key).unwrap();
        let tick = fs.observer().clock().now();

        let report = fs
            .optimize_file(
                id,
                &ClassificationPolicy::new(1, 128),
                &OptimizationPolicy::default(),
            )
            .unwrap();

        assert_eq!(report.relocated(), 1);
        assert_eq!(fs.observer().get(key), Some(&previous));
        assert_eq!(fs.observer().clock().now(), tick);
    }

    #[test]
    fn repeated_optimization_preserves_selected_representation() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut entries = [AccessEntry::new(); 4];

        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks))
            .unwrap()
            .with_observer(AccessTracker::new(&mut entries));

        let id = fs.create(InodeKind::File).unwrap();

        fs.write(id, 0, &[42; BLOCK_SIZE]).unwrap();

        let classification = ClassificationPolicy::new(1, 128);
        let policy = OptimizationPolicy::default();

        let first = fs.optimize_file(id, &classification, &policy).unwrap();
        let second = fs.optimize_file(id, &classification, &policy).unwrap();

        assert_eq!(first.relocated(), 1);
        assert_eq!(second.relocated(), 0);
        assert_eq!(second.unchanged(), 1);
    }

    #[test]
    fn handles_empty_files() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let id = fs.create(InodeKind::File).unwrap();

        let report = fs
            .optimize_file(
                id,
                &ClassificationPolicy::default(),
                &OptimizationPolicy::default(),
            )
            .unwrap();

        assert_eq!(report, OptimizationReport::new());
    }

    #[test]
    fn rejects_directory_optimization() {
        let mut blocks = [[0; BLOCK_SIZE]; 8];
        let mut fs = Filesystem::format(MemoryDevice::new(&mut blocks)).unwrap();
        let root = fs.root();

        assert_eq!(
            fs.optimize_file(
                root,
                &ClassificationPolicy::default(),
                &OptimizationPolicy::default(),
            ),
            Err(FilesystemError::NotAFile),
        );
    }

    #[test]
    fn selects_candidate_with_greatest_benefit() {
        let first = OptimizationDecision::Relocate {
            encoding: Encoding::Raw,
            benefit: 100,
        };

        let second = OptimizationDecision::Relocate {
            encoding: Encoding::Rle,
            benefit: 200,
        };

        assert_eq!(best_decision(first, second), second);
        assert_eq!(best_decision(second, first), second);
        assert_eq!(best_decision(OptimizationDecision::Keep, first), first,);
    }
}
