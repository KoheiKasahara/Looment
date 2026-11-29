use crate::protocol::{Fault, Result};
use base64::{Engine, engine::general_purpose::STANDARD};
use looment_catalog::{
    ANALYSIS_PREVIEW_PAGE, Catalog, LocalAnalysisApproval, LocationId, MediaWorker,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{ops::Range, sync::Mutex};

#[derive(Deserialize)]
pub(super) struct PageRequest {
    pub preview_offset: Option<usize>,
    #[serde(default)]
    pub preview_mask: u8,
}

#[derive(Default)]
pub(super) struct Gallery(Mutex<Page>);

#[derive(Default)]
struct Page {
    offset: usize,
    generation: u64,
    items: Vec<Tile>,
}

#[derive(Serialize)]
struct Tile {
    position: usize,
    location_id: i64,
    bytes: String,
}

impl Gallery {
    pub(super) fn page(&self, offset: usize, total: u32, mask: u8) -> Result<Value> {
        if !offset.is_multiple_of(ANALYSIS_PREVIEW_PAGE) || offset >= total as usize {
            return Err(Fault::new("invalid_request"));
        }
        let mut page = self.0.lock().expect("import gallery mutex");
        if page.offset != offset {
            page.generation += 1;
            page.offset = offset;
            page.items.clear();
        }
        let items: Vec<_> = page
            .items
            .iter()
            .filter(|item| mask & (1 << (item.position - offset)) == 0)
            .collect();
        Ok(json!({ "offset": offset, "total": total, "items": items }))
    }

    // Only the job thread decodes images. A page switch discards late results.
    // Retry unavailable embedded previews once the corresponding full analysis finishes.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn refresh(
        &self,
        catalog: &mut Catalog,
        worker: &MediaWorker,
        approval: &LocalAnalysisApproval,
        locations: &[LocationId],
        last_page: Option<u64>,
        finished: Range<usize>,
        cancelled: impl Fn() -> bool,
    ) -> u64 {
        let (generation, pending) = {
            let page = self.0.lock().expect("import gallery mutex");
            let pending: Vec<_> = locations
                .iter()
                .enumerate()
                .skip(page.offset)
                .take(ANALYSIS_PREVIEW_PAGE)
                .filter(|(pos, _)| {
                    (last_page != Some(page.generation) || finished.contains(pos))
                        && !page.items.iter().any(|item| item.position == *pos)
                })
                .map(|(pos, id)| (pos, *id))
                .collect();
            (page.generation, pending)
        };
        if !pending.is_empty() && !cancelled() {
            let ids: Vec<_> = pending.iter().map(|(_, id)| *id).collect();
            let _ = catalog.analysis_preview_page(
                worker,
                approval,
                &ids,
                || {
                    cancelled()
                        || self.0.lock().expect("import gallery mutex").generation != generation
                },
                |id, bytes| {
                    let mut page = self.0.lock().expect("import gallery mutex");
                    if page.generation == generation
                        && bytes.len() <= 80 * 1024
                        && crate::core::png_dimensions(&bytes).is_ok_and(|(w, h)| w.max(h) <= 160)
                        && let Some(&(position, _)) =
                            pending.iter().find(|(_, requested)| *requested == id)
                        && !page.items.iter().any(|item| item.position == position)
                    {
                        page.items.push(Tile {
                            position,
                            location_id: id.0,
                            bytes: STANDARD.encode(bytes),
                        });
                    }
                },
            );
        }
        generation
    }
}
