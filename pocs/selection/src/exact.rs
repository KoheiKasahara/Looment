use std::collections::BTreeMap;
use std::io::{self, Read, Seek, SeekFrom};

use sha2::{Digest, Sha256};

use crate::{ExactContent, ItemKey};

const EDGE: usize = 4096;
const CHUNK: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ExactCandidate {
    pub key: ItemKey,
    pub byte_length: u64,
}

#[derive(Debug)]
pub struct ExactGroup {
    pub content: ExactContent,
    pub members: Vec<ItemKey>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IoStage {
    Partial,
    Full,
    Verification,
}

#[derive(Debug, Default)]
pub struct ReadStats {
    pub same_size_inputs: usize,
    pub partial_inputs: usize,
    pub full_inputs: usize,
    pub verified_pairs: usize,
    pub partial_bytes: u64,
    pub full_bytes: u64,
    pub verification_bytes: u64,
}

#[derive(Debug, Default)]
pub struct ExactReport {
    pub groups: Vec<ExactGroup>,
    pub skipped: Vec<(ItemKey, IoStage)>,
    pub reads: ReadStats,
}

/// Each open must return a read-only stream for the same immutable revision. The
/// caller supplies materialized handles or snapshots, including on verification retry.
pub fn find_exact<R: Read + Seek>(
    entries: &[ExactCandidate],
    verify_bytes: bool,
    mut open: impl FnMut(ItemKey) -> io::Result<R>,
) -> ExactReport {
    let mut report = ExactReport::default();
    let mut sizes: BTreeMap<u64, Vec<ItemKey>> = BTreeMap::new();
    for entry in entries {
        sizes.entry(entry.byte_length).or_default().push(entry.key);
    }
    for (length, mut keys) in sizes {
        keys.sort_unstable();
        keys.dedup();
        if keys.len() < 2 {
            continue;
        }
        report.reads.same_size_inputs += keys.len();
        let mut partial: BTreeMap<[u8; 32], Vec<ItemKey>> = BTreeMap::new();
        for key in keys {
            let result = open(key).and_then(|mut file| edges(&mut file, length, &mut report.reads));
            match result {
                Ok(digest) => partial.entry(digest).or_default().push(key),
                Err(_) => report.skipped.push((key, IoStage::Partial)),
            }
        }
        for candidates in partial.into_values().filter(|keys| keys.len() > 1) {
            let mut full: BTreeMap<[u8; 32], Vec<ItemKey>> = BTreeMap::new();
            for key in candidates {
                let result =
                    open(key).and_then(|mut file| digest(&mut file, length, &mut report.reads));
                match result {
                    Ok(hash) => full.entry(hash).or_default().push(key),
                    Err(_) => report.skipped.push((key, IoStage::Full)),
                }
            }
            for (sha256, group) in full.into_iter().filter(|(_, keys)| keys.len() > 1) {
                let variants = if verify_bytes {
                    verify(group, length, &mut open, &mut report)
                } else {
                    vec![group]
                };
                for (variant, members) in variants.into_iter().enumerate() {
                    if members.len() > 1 {
                        report.groups.push(ExactGroup {
                            content: ExactContent {
                                byte_length: length,
                                sha256,
                                byte_variant: variant as u32,
                            },
                            members,
                        });
                    }
                }
            }
        }
    }
    report.groups.sort_unstable_by_key(|group| group.content);
    report
}

fn checked_start(file: &mut impl Seek, length: u64) -> io::Result<()> {
    if file.seek(SeekFrom::End(0))? != length {
        return Err(io::ErrorKind::InvalidData.into());
    }
    file.seek(SeekFrom::Start(0))?;
    Ok(())
}

fn edges(
    file: &mut (impl Read + Seek),
    length: u64,
    stats: &mut ReadStats,
) -> io::Result<[u8; 32]> {
    checked_start(file, length)?;
    let mut buffer = [0; EDGE];
    let head = length.min(EDGE as u64) as usize;
    file.read_exact(&mut buffer[..head])?;
    stats.partial_bytes += head as u64;
    let mut hash = Sha256::new();
    hash.update(&buffer[..head]);
    let tail = (length - head as u64).min(EDGE as u64) as usize;
    if tail != 0 {
        file.seek(SeekFrom::Start(length - tail as u64))?;
        file.read_exact(&mut buffer[..tail])?;
        stats.partial_bytes += tail as u64;
        hash.update(&buffer[..tail]);
    }
    stats.partial_inputs += 1;
    Ok(hash.finalize().into())
}

fn digest(
    file: &mut (impl Read + Seek),
    length: u64,
    stats: &mut ReadStats,
) -> io::Result<[u8; 32]> {
    checked_start(file, length)?;
    let mut buffer = [0; CHUNK];
    let mut remaining = length;
    let mut hash = Sha256::new();
    while remaining > 0 {
        let size = remaining.min(CHUNK as u64) as usize;
        file.read_exact(&mut buffer[..size])?;
        stats.full_bytes += size as u64;
        hash.update(&buffer[..size]);
        remaining -= size as u64;
    }
    stats.full_inputs += 1;
    Ok(hash.finalize().into())
}

fn verify<R: Read + Seek>(
    keys: Vec<ItemKey>,
    length: u64,
    open: &mut impl FnMut(ItemKey) -> io::Result<R>,
    report: &mut ExactReport,
) -> Vec<Vec<ItemKey>> {
    let mut variants: Vec<Vec<ItemKey>> = Vec::new();
    'next_key: for key in keys {
        for variant in &mut variants {
            let result =
                (|| equal_bytes(open(variant[0])?, open(key)?, length, &mut report.reads))();
            match result {
                Ok(true) => {
                    variant.push(key);
                    continue 'next_key;
                }
                Ok(false) => {}
                Err(_) => {
                    report.skipped.push((key, IoStage::Verification));
                    continue 'next_key;
                }
            }
        }
        variants.push(vec![key]);
    }
    variants
}

fn equal_bytes(
    mut first: impl Read + Seek,
    mut second: impl Read + Seek,
    length: u64,
    stats: &mut ReadStats,
) -> io::Result<bool> {
    checked_start(&mut first, length)?;
    checked_start(&mut second, length)?;
    let mut left = [0; CHUNK];
    let mut right = [0; CHUNK];
    let mut remaining = length;
    while remaining > 0 {
        let size = remaining.min(CHUNK as u64) as usize;
        first.read_exact(&mut left[..size])?;
        stats.verification_bytes += size as u64;
        second.read_exact(&mut right[..size])?;
        stats.verification_bytes += size as u64;
        remaining -= size as u64;
        if left[..size] != right[..size] {
            stats.verified_pairs += 1;
            return Ok(false);
        }
    }
    stats.verified_pairs += 1;
    Ok(true)
}
