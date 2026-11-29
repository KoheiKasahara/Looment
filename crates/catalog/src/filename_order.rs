use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::{FilenameOrder, MediaId};

/// A comparable counter at the end of a filename stem, e.g. IMG_2 and IMG_0010.
/// A single suffix is only a hint; it becomes a sequence when another file shares the prefix.
fn counter(path: &Path) -> Option<(String, u64)> {
    let stem = path.file_stem()?.to_str()?;
    let prefix = stem.trim_end_matches(|ch: char| ch.is_ascii_digit());
    let number = &stem[prefix.len()..];
    if number.is_empty() || number.len() > 12 || crate::storage::is_id(stem) {
        return None;
    }
    Some((prefix.to_lowercase(), number.parse().ok()?))
}

pub(crate) fn classify(
    files: impl IntoIterator<Item = (usize, MediaId, PathBuf)>,
) -> BTreeMap<MediaId, FilenameOrder> {
    let mut folders = BTreeMap::new();
    for (source, media, path) in files {
        let parent = path
            .parent()
            .unwrap_or(Path::new(""))
            .as_os_str()
            .to_ascii_lowercase();
        folders
            .entry((source, parent))
            .or_insert_with(Vec::new)
            .push((media, counter(&path)));
    }
    let mut result = BTreeMap::new();
    let mut series = 0;
    for (index, files) in folders.into_values().enumerate() {
        let folder = index as u32 + 1;
        let mut prefixes = BTreeMap::new();
        for (media, counter) in files {
            result.insert(
                media,
                FilenameOrder {
                    folder,
                    sequence: None,
                },
            );
            if let Some((prefix, number)) = counter {
                prefixes
                    .entry(prefix)
                    .or_insert_with(Vec::new)
                    .push((media, number));
            }
        }
        for members in prefixes.into_values() {
            if members.iter().all(|(_, n)| *n == members[0].1) {
                continue;
            }
            series += 1;
            for (media, number) in members {
                result.get_mut(&media).expect("registered file").sequence = Some((series, number));
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric_order_stays_within_its_folder_source_and_prefix() {
        let files = [
            (0, "a/IMG_10.HEIC"),
            (0, "a/img_002.jpg"),
            (0, "a/DSC_3.jpg"),
            (0, "b/IMG_5.jpg"),
            (1, "a/IMG_6.jpg"),
            (0, "a/postcard.jpg"),
            (0, "b/IMG_11.jpg"),
            (0, "a/89102abc-1234-4987-8345-aaaaaaaa1234.png"),
        ];
        let order = classify(
            files
                .iter()
                .enumerate()
                .map(|(i, (src, name))| (*src, MediaId(i as i64), PathBuf::from(name))),
        );
        let entry = |i| order[&MediaId(i)];
        let (series, n) = entry(0).sequence.unwrap();
        assert_eq!(n, 10);
        assert_eq!(entry(1).sequence, Some((series, 2)));
        assert_ne!(entry(3).sequence.unwrap().0, series);
        assert_ne!(entry(3).folder, entry(0).folder);
        assert_ne!(entry(4).folder, entry(0).folder);
        assert_eq!(entry(2).folder, entry(0).folder);
        for i in [2, 4, 5, 7] {
            assert_eq!(entry(i).sequence, None);
        }
        assert!(counter(Path::new(files[7].1)).is_none());
    }
}
