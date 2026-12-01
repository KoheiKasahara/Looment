//! Opt-in, local face detection on the catalog's verified thumbnails. The
//! selector only sees a small preference score, never faces or coordinates.
use crate::core::png_dimensions;
use crate::protocol::Result;
use looment_catalog::{Catalog, CatalogError, ExactContent, RevisionId, SourceId};
use looment_projects::{CatalogItem, ProjectId, Revision};
use rusqlite::{OptionalExtension, Transaction, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::OnceLock;
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::FaceAnalysis::FaceDetector;
use windows::Storage::Streams::DataWriter;
use windows::Win32::System::Com::CoIncrementMTAUsage;

const PAGE: usize = 32;

fn score_version(thumbnail_version: &str) -> String {
    format!("windows-face-prominence-v1/{thumbnail_version}")
}

#[derive(Deserialize)]
pub struct PrepareArgs {
    pub project_id: ProjectId,
    pub expected_revision: Revision,
    pub after: Option<i64>,
}

pub struct Pending {
    pub source: SourceId,
    pub content: ExactContent,
    media_id: i64,
    revision: RevisionId,
}

pub fn pending(
    tx: &Transaction<'_>,
    sources: &[SourceId],
    after: Option<i64>,
    allow_unscanned: bool,
) -> Result<Vec<Pending>> {
    let thumbnail_version = Catalog::thumbnail_version();
    let version = score_version(&thumbnail_version);
    let mut query = tx.prepare_cached(
            "SELECT m.id,r.id,g.byte_length,g.sha256,g.byte_variant
             FROM locations l JOIN media m ON m.id=l.media_id
             JOIN revisions r ON r.id=m.current_revision JOIN content_groups g ON g.id=r.group_id
             JOIN sources s ON s.id=l.source_id
             WHERE (s.available=1 OR ?6) AND l.source_id=?1 AND l.media_id>?2 AND l.verified=1 AND l.missing=0 AND l.issue IS NULL
               AND EXISTS (SELECT 1 FROM cache WHERE revision_id=r.id AND version=?5)
               AND NOT EXISTS (SELECT 1 FROM desktop_people_scores WHERE revision_id=r.id AND version=?3)
             ORDER BY l.media_id LIMIT ?4",
        )?;
    let mut pending = Vec::new();
    for source in sources {
        let rows = query.query_map(
            params![
                source.0,
                after.unwrap_or(0),
                version,
                (PAGE + 1) as i64,
                thumbnail_version,
                allow_unscanned
            ],
            |r| {
                Ok(Pending {
                    source: source.clone(),
                    media_id: r.get(0)?,
                    revision: RevisionId(r.get(1)?),
                    content: ExactContent {
                        byte_length: r.get::<_, i64>(2)? as u64,
                        sha256: r.get(3)?,
                        byte_variant: r.get(4)?,
                    },
                })
            },
        )?;
        pending.extend(rows.collect::<rusqlite::Result<Vec<_>>>()?);
    }
    pending.sort_unstable_by_key(|row| row.media_id);
    pending.truncate(PAGE + 1);
    Ok(pending)
}

pub fn prepare(catalog: &mut Catalog, mut pending: Vec<Pending>) -> Result<Value> {
    let more = pending.len() > PAGE;
    pending.truncate(PAGE);
    let next = pending.last().filter(|_| more).map(|row| row.media_id);
    let mut thumbnails = Vec::new();
    for row in &pending {
        match catalog.thumbnail(row.revision) {
            Ok(Some(bytes)) => thumbnails.push((row.revision, bytes)),
            Ok(None) | Err(CatalogError::Storage(_) | CatalogError::Unavailable) => continue,
            Err(error) => return Err(error.into()),
        }
    }
    if thumbnails.is_empty() {
        return Ok(json!({"processed":0,"next_after":next,"available":true}));
    }
    let Some(scores) = detect_batch(thumbnails) else {
        return Ok(json!({"processed":0,"next_after":null,"available":false}));
    };
    catalog.project_transaction(|tx| store_scores(tx, &scores))?;
    Ok(json!({"processed":scores.len(),"next_after":next,"available":true}))
}

fn store_scores(tx: &Transaction<'_>, scores: &[(RevisionId, u16)]) -> Result<()> {
    let mut insert = tx.prepare_cached(
        "INSERT OR IGNORE INTO desktop_people_scores (revision_id,version,score) VALUES(?1,?2,?3)",
    )?;
    let version = score_version(&Catalog::thumbnail_version());
    for (revision, score) in scores {
        insert.execute(params![revision.0, version, score])?;
    }
    Ok(())
}

pub fn apply_scores(catalog: &mut Catalog, items: &mut [CatalogItem]) -> Result<()> {
    catalog.project_transaction(|tx| {
        let mut query = tx.prepare_cached(
            "SELECT score FROM desktop_people_scores WHERE revision_id=?1 AND version=?2",
        )?;
        let version = score_version(&Catalog::thumbnail_version());
        for item in items {
            item.people_score = query
                .query_row(params![item.key.revision_id, version], |row| row.get(0))
                .optional()?
                .unwrap_or(0);
        }
        Ok(())
    })
}

fn detector() -> Option<&'static FaceDetector> {
    static DETECTOR: OnceLock<Option<FaceDetector>> = OnceLock::new();
    DETECTOR
        .get_or_init(|| {
            // Windows-rs retains agile activation factories for the process lifetime.
            // Keep their MTA alive for that same lifetime across pages and projects.
            // The host activates this only on its first opt-in.
            let _process_cookie = unsafe { CoIncrementMTAUsage() }.ok()?;
            if !FaceDetector::IsSupported().ok()?
                || !FaceDetector::IsBitmapPixelFormatSupported(BitmapPixelFormat::Gray8).ok()?
            {
                return None;
            }
            FaceDetector::CreateAsync().ok()?.join().ok()
        })
        .as_ref()
}

fn detect_batch(thumbnails: Vec<(RevisionId, Vec<u8>)>) -> Option<Vec<(RevisionId, u16)>> {
    let detector = detector()?;
    Some(
        thumbnails
            .into_iter()
            .filter_map(|(revision, bytes)| {
                score_thumbnail(detector, &bytes).map(|score| (revision, score))
            })
            .collect(),
    )
}

fn score_thumbnail(detector: &FaceDetector, bytes: &[u8]) -> Option<u16> {
    let (width, height) = png_dimensions(bytes).ok()?;
    let gray = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .ok()?
        .into_luma8();
    let writer = DataWriter::new().ok()?;
    writer.WriteBytes(gray.as_raw()).ok()?;
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
        &writer.DetachBuffer().ok()?,
        BitmapPixelFormat::Gray8,
        width as i32,
        height as i32,
    )
    .ok()?;
    let faces = detector.DetectFacesAsync(&bitmap).ok()?.join().ok()?;
    let mut largest = 0;
    let mut second = 0;
    for index in 0..faces.Size().ok()? {
        let bounds = faces.GetAt(index).ok()?.FaceBox().ok()?;
        let area = bounds.Width.min(width) * bounds.Height.min(height);
        if area >= largest {
            second = largest;
            largest = area;
        } else {
            second = second.max(area);
        }
    }
    Some(prominence(width * height, largest, second))
}

fn prominence(image_area: u32, largest: u32, second: u32) -> u16 {
    // Two prominent faces support a photo together. A passer-by under 1%
    // of the frame, or much smaller than the foreground face, adds no weight.
    if second * 100 < image_area || second * 9 < largest {
        return 0;
    }
    (second * 20_000 / image_area).min(1000) as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn favors_two_prominent_faces_over_a_crowd_in_the_distance() {
        assert_eq!(prominence(65_536, 10_000, 0), 0);
        assert_eq!(prominence(65_536, 30_000, 1000), 0);
        assert_eq!(prominence(65_536, 300, 300), 0);
        assert!(prominence(65_536, 7_000, 4_000) > prominence(65_536, 7_000, 1_200));
    }

    #[test]
    fn preparation_seeks_only_current_uncached_revisions_in_the_requested_sources() -> Result<()> {
        let mut db = rusqlite::Connection::open_in_memory()?;
        let tx = db.transaction()?;
        tx.execute_batch(include_str!("../../catalog/src/catalog.sql"))?;
        tx.execute_batch(include_str!("host.sql"))?;
        tx.execute_batch("INSERT INTO sources(id,kind,root,available) VALUES('active',3,X'01',1),('other',3,X'02',1)")?;
        let version = Catalog::thumbnail_version();
        for id in 1..=36 {
            let source = if id == 36 { "other" } else { "active" };
            let key = format!("test-{id}");
            tx.execute("INSERT INTO media(id) VALUES(?1)", [id])?;
            tx.execute("INSERT INTO content_groups(id,byte_length,sha256,byte_variant) VALUES(?1,10,zeroblob(32),?1)", [id])?;
            tx.execute(
                "INSERT INTO revisions(id,media_id,group_id,analysis_ok) VALUES(?1,?1,?1,1)",
                [id],
            )?;
            tx.execute("UPDATE media SET current_revision=?1 WHERE id=?1", [id])?;
            tx.execute("INSERT INTO locations(source_id,media_id,relative,identity,byte_size,mtime,format,seen,verified,pending) VALUES(?1,?2,?3,zeroblob(24),10,0,'png',1,1,0)", params![source,id,key.as_bytes()])?;
            tx.execute("INSERT INTO cache(revision_id,version,key,bytes,sha256,last_used) VALUES(?1,?2,?3,10,zeroblob(32),1)", params![id,version,key])?;
        }
        let sources = [SourceId("active".into())];
        let first = pending(&tx, &sources, None, false)?;
        assert_eq!(first.len(), PAGE + 1);
        let analyzed: Vec<_> = first[..PAGE].iter().map(|row| (row.revision, 0)).collect();
        store_scores(&tx, &analyzed)?;
        let tail = pending(&tx, &sources, Some(first[PAGE - 1].media_id), false)?;
        assert_eq!(
            tail.iter().map(|row| row.media_id).collect::<Vec<_>>(),
            [33, 34, 35]
        );
        assert_eq!(pending(&tx, &sources, None, false)?.len(), 3); // Zero scores also survive retry.
        tx.execute(
            "UPDATE desktop_people_scores SET version='old' WHERE revision_id=1",
            [],
        )?;
        tx.execute("UPDATE sources SET available=0 WHERE id='other'", [])?;
        assert_eq!(pending(&tx, &sources, None, false)?[0].media_id, 1);
        let offline = [SourceId("other".into())];
        assert!(pending(&tx, &offline, None, false)?.is_empty());
        let cached = pending(&tx, &offline, None, true)?;
        assert_eq!(
            cached.iter().map(|row| row.media_id).collect::<Vec<_>>(),
            [36]
        );
        Ok(())
    }

    #[test]
    fn native_detector_accepts_a_generated_thumbnail_and_skips_invalid_input() {
        if detector().is_none() {
            assert!(
                !FaceDetector::IsSupported().unwrap_or(false)
                    || !FaceDetector::IsBitmapPixelFormatSupported(BitmapPixelFormat::Gray8)
                        .unwrap_or(false)
            );
            eprintln!("Windows FaceDetector/Gray8 is unavailable on this installation");
            return;
        }
        let frame = image::DynamicImage::new_luma8(63, 47);
        let mut png = std::io::Cursor::new(Vec::new());
        frame.write_to(&mut png, image::ImageFormat::Png).unwrap();
        for _ in 0..2 {
            let scores = detect_batch(vec![
                (RevisionId(1), png.get_ref().clone()),
                (RevisionId(2), vec![]),
            ])
            .expect("supported detector should initialize");
            assert_eq!(scores, [(RevisionId(1), 0)]);
        }
    }
}
