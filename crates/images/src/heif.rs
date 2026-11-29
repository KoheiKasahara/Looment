//! Minimal, bounded HEIF (HEIC) container parsing: the primary image's size,
//! rotation and mirroring, its colour description, and the Exif item. Pixels
//! are decoded by the operating system (see `wic`), never here.

use std::ops::Range;

use crate::Skip;

const MAX_BOXES: usize = 4096;
const MAX_ITEMS: usize = 4096;
const MAX_ICC: usize = 1 << 20;

/// Colour description of the primary image.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum HeifColor {
    /// No colour box: treat as sRGB.
    Unspecified,
    /// `nclx` colour primaries (1 = BT.709/sRGB, 12 = Display P3, 9 = BT.2020).
    Primaries(u16),
    /// An embedded ICC profile, as a byte range of the file.
    Icc(Range<usize>),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct HeifInfo {
    pub width: u32,
    pub height: u32,
    /// Anticlockwise rotation in quarter turns (`irot`).
    pub rotation: u8,
    /// `imir` axis: 0 mirrors left-right, 1 mirrors top-bottom.
    pub mirror: Option<u8>,
    pub color: HeifColor,
    /// The TIFF data of the Exif item, ready for an Exif reader.
    pub exif: Option<Range<usize>>,
}

impl HeifInfo {
    /// The equivalent Exif orientation (1..=8) for the display transform.
    pub(crate) fn orientation(&self) -> u8 {
        match (self.rotation % 4, self.mirror) {
            (0, None) => 1,
            (0, Some(0)) => 2,
            (2, None) => 3,
            (0, Some(_)) => 4,
            // 90 degrees anticlockwise is Exif 8; 90 clockwise is Exif 6.
            (1, None) => 8,
            (1, Some(0)) => 7,
            (1, Some(_)) => 5,
            (3, None) => 6,
            (3, Some(0)) => 5,
            (3, Some(_)) => 7,
            (2, Some(0)) => 4,
            (2, Some(_)) => 2,
            _ => 1,
        }
    }
}

/// Whether the leading bytes look like a still HEIF image (not AVIF).
pub(crate) fn sniff(head: &[u8]) -> bool {
    if head.len() < 16 || &head[4..8] != b"ftyp" {
        return false;
    }
    let size = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
    let end = size.min(head.len());
    if end < 16 {
        return false;
    }
    let mut brands = vec![&head[8..12]];
    brands.extend(
        head[16..end]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|brand| brand.as_slice()),
    );
    brands.iter().any(|brand| {
        matches!(
            *brand,
            b"heic" | b"heix" | b"heim" | b"heis" | b"mif1" | b"MiHE"
        )
    }) && !brands.iter().any(|brand| *brand == b"avif")
}

struct Boxes<'a> {
    data: &'a [u8],
    base: usize,
    position: usize,
    count: usize,
}

struct Child<'a> {
    kind: [u8; 4],
    body: &'a [u8],
    /// Offset of `body` in the whole file.
    start: usize,
}

impl<'a> Boxes<'a> {
    fn new(data: &'a [u8], base: usize) -> Self {
        Self {
            data,
            base,
            position: 0,
            count: 0,
        }
    }

    fn next(&mut self) -> Result<Option<Child<'a>>, Skip> {
        if self.position >= self.data.len() {
            return Ok(None);
        }
        self.count += 1;
        if self.count > MAX_BOXES {
            return Err(Skip::MetadataLimit);
        }
        let rest = &self.data[self.position..];
        if rest.len() < 8 {
            return Err(Skip::Malformed);
        }
        let mut size = u32::from_be_bytes(rest[0..4].try_into().unwrap()) as u64;
        let kind: [u8; 4] = rest[4..8].try_into().unwrap();
        let mut header = 8;
        if size == 1 {
            if rest.len() < 16 {
                return Err(Skip::Malformed);
            }
            size = u64::from_be_bytes(rest[8..16].try_into().unwrap());
            header = 16;
        } else if size == 0 {
            size = rest.len() as u64;
        }
        if size < header as u64 || size > rest.len() as u64 {
            return Err(Skip::Malformed);
        }
        let size = size as usize;
        let start = self.base + self.position + header;
        let body = &rest[header..size];
        self.position += size;
        Ok(Some(Child { kind, body, start }))
    }
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn bytes(&mut self, count: usize) -> Result<&[u8], Skip> {
        let end = self.at.checked_add(count).ok_or(Skip::Malformed)?;
        let slice = self.data.get(self.at..end).ok_or(Skip::Malformed)?;
        self.at = end;
        Ok(slice)
    }

    fn uint(&mut self, size: usize) -> Result<u64, Skip> {
        if size > 8 {
            return Err(Skip::Malformed);
        }
        Ok(self
            .bytes(size)?
            .iter()
            .fold(0_u64, |value, &byte| (value << 8) | u64::from(byte)))
    }

    fn u8(&mut self) -> Result<u8, Skip> {
        Ok(self.uint(1)? as u8)
    }

    fn u16(&mut self) -> Result<u16, Skip> {
        Ok(self.uint(2)? as u16)
    }

    fn u32(&mut self) -> Result<u32, Skip> {
        Ok(self.uint(4)? as u32)
    }

    /// FullBox version and flags.
    fn full(&mut self) -> Result<(u8, u32), Skip> {
        let word = self.u32()?;
        Ok(((word >> 24) as u8, word & 0x00ff_ffff))
    }
}

struct Extent {
    offset: u64,
    length: u64,
}

struct Location {
    construction: u16,
    extents: Vec<Extent>,
}

/// Parse a complete HEIF file held in memory.
pub(crate) fn parse(file: &[u8]) -> Result<HeifInfo, Skip> {
    parse_item(file, false)
}

/// Properties of the unique embedded thumbnail referencing the primary item.
/// This optional lookup is separate from normal analysis: a broken thumbnail
/// must not make an otherwise readable photo unavailable.
#[cfg(any(windows, test))]
pub(crate) fn embedded_thumbnail(file: &[u8]) -> Result<HeifInfo, Skip> {
    parse_item(file, true)
}

fn thumbnail_id(references: &Child<'_>, primary: u32) -> Result<u32, Skip> {
    let mut header = Reader {
        data: references.body,
        at: 0,
    };
    let (version, _) = header.full()?;
    if version > 1 {
        return Err(Skip::UnsupportedFormat);
    }
    let id_length = if version == 0 { 2 } else { 4 };
    let mut children = Boxes::new(&references.body[header.at..], references.start + header.at);
    let mut thumbnail = None;
    while let Some(link) = children.next()? {
        if &link.kind != b"thmb" {
            continue;
        }
        let mut data = Reader {
            data: link.body,
            at: 0,
        };
        let from = data.uint(id_length)? as u32;
        let count = usize::from(data.u16()?);
        if count > MAX_ITEMS || data.data.len() - data.at != count * id_length {
            return Err(Skip::Malformed);
        }
        for _ in 0..count {
            if data.uint(id_length)? as u32 == primary {
                if from == primary || thumbnail.is_some() {
                    return Err(Skip::Malformed);
                }
                thumbnail = Some(from);
            }
        }
    }
    thumbnail.ok_or(Skip::UnsupportedFormat)
}

fn parse_item(file: &[u8], thumbnail: bool) -> Result<HeifInfo, Skip> {
    if !sniff(file) {
        return Err(Skip::UnsupportedFormat);
    }
    let mut top = Boxes::new(file, 0);
    let mut meta = None;
    while let Some(child) = top.next()? {
        if &child.kind == b"meta" {
            if meta.is_some() {
                return Err(Skip::Malformed);
            }
            meta = Some(child);
        }
    }
    let meta = meta.ok_or(Skip::Malformed)?;
    if meta.body.len() < 4 {
        return Err(Skip::Malformed);
    }
    let mut primary = None;
    let mut references = None;
    let mut types: Vec<(u32, [u8; 4])> = Vec::new();
    let mut locations: Vec<(u32, Location)> = Vec::new();
    let mut properties: Vec<Child<'_>> = Vec::new();
    let mut associations: Vec<(u32, Vec<u16>)> = Vec::new();
    let mut children = Boxes::new(&meta.body[4..], meta.start + 4);
    while let Some(child) = children.next()? {
        let mut reader = Reader {
            data: child.body,
            at: 0,
        };
        match &child.kind {
            b"iref" if thumbnail => {
                if references.replace(child).is_some() {
                    return Err(Skip::Malformed);
                }
            }
            b"pitm" => {
                let (version, _) = reader.full()?;
                primary = Some(if version == 0 {
                    u32::from(reader.u16()?)
                } else {
                    reader.u32()?
                });
            }
            b"iinf" => {
                let (version, _) = reader.full()?;
                let _count = if version == 0 {
                    u32::from(reader.u16()?)
                } else {
                    reader.u32()?
                };
                let mut entries = Boxes::new(&child.body[reader.at..], child.start + reader.at);
                while let Some(entry) = entries.next()? {
                    if &entry.kind != b"infe" {
                        continue;
                    }
                    let mut infe = Reader {
                        data: entry.body,
                        at: 0,
                    };
                    let (version, _) = infe.full()?;
                    if version < 2 {
                        continue;
                    }
                    let id = if version == 2 {
                        u32::from(infe.u16()?)
                    } else {
                        infe.u32()?
                    };
                    let _protection = infe.u16()?;
                    let kind: [u8; 4] = infe.bytes(4)?.try_into().map_err(|_| Skip::Malformed)?;
                    types.push((id, kind));
                    if types.len() > MAX_ITEMS {
                        return Err(Skip::MetadataLimit);
                    }
                }
            }
            b"iloc" if !thumbnail => locations = parse_iloc(&mut reader)?,
            b"iprp" => {
                let mut inner = Boxes::new(child.body, child.start);
                while let Some(part) = inner.next()? {
                    match &part.kind {
                        b"ipco" => {
                            let mut items = Boxes::new(part.body, part.start);
                            while let Some(property) = items.next()? {
                                properties.push(property);
                            }
                        }
                        b"ipma" => {
                            let mut ipma = Reader {
                                data: part.body,
                                at: 0,
                            };
                            let (version, flags) = ipma.full()?;
                            let count = ipma.u32()? as usize;
                            if count > MAX_ITEMS {
                                return Err(Skip::MetadataLimit);
                            }
                            for _ in 0..count {
                                let id = if version < 1 {
                                    u32::from(ipma.u16()?)
                                } else {
                                    ipma.u32()?
                                };
                                let links = ipma.u8()?;
                                let mut indices = Vec::with_capacity(links as usize);
                                for _ in 0..links {
                                    let index = if flags & 1 == 1 {
                                        ipma.u16()? & 0x7fff
                                    } else {
                                        u16::from(ipma.u8()? & 0x7f)
                                    };
                                    indices.push(index);
                                }
                                associations.push((id, indices));
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    let primary = primary.ok_or(Skip::Malformed)?;
    let selected = if thumbnail {
        let id = thumbnail_id(&references.ok_or(Skip::UnsupportedFormat)?, primary)?;
        if !types
            .iter()
            .any(|(candidate, kind)| *candidate == id && matches!(kind, b"hvc1" | b"jpeg"))
        {
            return Err(Skip::UnsupportedFormat);
        }
        id
    } else {
        primary
    };
    let mut info = HeifInfo {
        width: 0,
        height: 0,
        rotation: 0,
        mirror: None,
        color: HeifColor::Unspecified,
        exif: None,
    };
    let linked = associations
        .iter()
        .find(|(id, _)| *id == selected)
        .map(|(_, indices)| indices.as_slice())
        .unwrap_or_default();
    for &index in linked {
        // Property indices are 1-based; 0 means "none".
        let Some(property) = (index as usize)
            .checked_sub(1)
            .and_then(|index| properties.get(index))
        else {
            continue;
        };
        let mut reader = Reader {
            data: property.body,
            at: 0,
        };
        match &property.kind {
            b"ispe" => {
                reader.full()?;
                info.width = reader.u32()?;
                info.height = reader.u32()?;
            }
            b"irot" => info.rotation = reader.u8()? & 0b11,
            b"imir" => info.mirror = Some(reader.u8()? & 1),
            b"colr" if info.color == HeifColor::Unspecified => {
                let kind = reader.bytes(4)?;
                match kind {
                    b"nclx" => info.color = HeifColor::Primaries(reader.u16()?),
                    b"prof" | b"rICC" => {
                        let start = property.start + 4;
                        let end = property.start + property.body.len();
                        if end - start > MAX_ICC {
                            return Err(Skip::MetadataLimit);
                        }
                        info.color = HeifColor::Icc(start..end);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    if info.width == 0 || info.height == 0 {
        return Err(Skip::Malformed);
    }

    if !thumbnail
        && let Some((exif_id, _)) = types.iter().find(|(_, kind)| kind == b"Exif")
        && let Some((_, location)) = locations.iter().find(|(id, _)| id == exif_id)
        && location.construction == 0
        && let [extent] = location.extents.as_slice()
    {
        let start = usize::try_from(extent.offset).map_err(|_| Skip::Malformed)?;
        let length = usize::try_from(extent.length).map_err(|_| Skip::Malformed)?;
        let end = start.checked_add(length).ok_or(Skip::Malformed)?;
        if end <= file.len() && length >= 4 {
            let skip = u32::from_be_bytes(file[start..start + 4].try_into().unwrap()) as usize;
            let tiff = start
                .checked_add(4)
                .and_then(|value| value.checked_add(skip))
                .ok_or(Skip::Malformed)?;
            if tiff < end {
                info.exif = Some(tiff..end);
            }
        }
    }
    Ok(info)
}

fn parse_iloc(reader: &mut Reader<'_>) -> Result<Vec<(u32, Location)>, Skip> {
    let (version, _) = reader.full()?;
    if version > 2 {
        return Err(Skip::Malformed);
    }
    let sizes = reader.u16()?;
    let offset_size = (sizes >> 12) as usize;
    let length_size = ((sizes >> 8) & 0xf) as usize;
    let base_size = ((sizes >> 4) & 0xf) as usize;
    let index_size = if version >= 1 {
        (sizes & 0xf) as usize
    } else {
        0
    };
    let count = if version < 2 {
        u32::from(reader.u16()?)
    } else {
        reader.u32()?
    } as usize;
    if count > MAX_ITEMS {
        return Err(Skip::MetadataLimit);
    }
    let mut items = Vec::with_capacity(count);
    for _ in 0..count {
        let id = if version < 2 {
            u32::from(reader.u16()?)
        } else {
            reader.u32()?
        };
        let construction = if version >= 1 { reader.u16()? & 0xf } else { 0 };
        let _reference = reader.u16()?;
        let base = reader.uint(base_size)?;
        let extents = reader.u16()? as usize;
        if extents > 1024 {
            return Err(Skip::MetadataLimit);
        }
        let mut list = Vec::with_capacity(extents);
        for _ in 0..extents {
            if index_size > 0 {
                reader.uint(index_size)?;
            }
            let offset = reader.uint(offset_size)?;
            let length = reader.uint(length_size)?;
            list.push(Extent {
                offset: base.checked_add(offset).ok_or(Skip::Malformed)?,
                length,
            });
        }
        items.push((
            id,
            Location {
                construction,
                extents: list,
            },
        ));
    }
    Ok(items)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn boxed(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(body);
        out
    }

    fn full(kind: &[u8; 4], version: u8, flags: u32, body: &[u8]) -> Vec<u8> {
        let mut data = (((version as u32) << 24) | flags).to_be_bytes().to_vec();
        data.extend_from_slice(body);
        boxed(kind, &data)
    }

    /// A tiny synthetic HEIC: primary item 1 (hvc1, 4032x3024, rotated 90
    /// degrees clockwise, Display P3) and an Exif item 2 stored in `mdat`.
    pub(crate) fn synthetic(exif_tiff: &[u8], rotation: u8) -> Vec<u8> {
        let mut ftyp = b"heic".to_vec();
        ftyp.extend_from_slice(&0_u32.to_be_bytes());
        ftyp.extend_from_slice(b"mif1heic");
        let ftyp = boxed(b"ftyp", &ftyp);

        let pitm = full(b"pitm", 0, 0, &1_u16.to_be_bytes());
        let mut infe1 = 1_u16.to_be_bytes().to_vec();
        infe1.extend_from_slice(&0_u16.to_be_bytes());
        infe1.extend_from_slice(b"hvc1\0");
        let mut infe2 = 2_u16.to_be_bytes().to_vec();
        infe2.extend_from_slice(&0_u16.to_be_bytes());
        infe2.extend_from_slice(b"Exif\0");
        let mut iinf = 2_u16.to_be_bytes().to_vec();
        iinf.extend(full(b"infe", 2, 0, &infe1));
        iinf.extend(full(b"infe", 2, 0, &infe2));
        let iinf = full(b"iinf", 0, 0, &iinf);

        let mut ispe = 4032_u32.to_be_bytes().to_vec();
        ispe.extend_from_slice(&3024_u32.to_be_bytes());
        let mut colr = b"nclx".to_vec();
        colr.extend_from_slice(&12_u16.to_be_bytes());
        colr.extend_from_slice(&[0, 13, 0, 1, 0, 1, 0x80]);
        let mut ipco = full(b"ispe", 0, 0, &ispe);
        ipco.extend(boxed(b"irot", &[rotation]));
        ipco.extend(boxed(b"colr", &colr));
        let ipco = boxed(b"ipco", &ipco);
        let mut ipma = 1_u32.to_be_bytes().to_vec();
        ipma.extend_from_slice(&1_u16.to_be_bytes());
        ipma.extend_from_slice(&[3, 0x81, 0x02, 0x83]);
        let ipma = full(b"ipma", 0, 0, &ipma);
        let mut iprp = ipco;
        iprp.extend(ipma);
        let iprp = boxed(b"iprp", &iprp);

        // The Exif payload: a 4-byte offset to the TIFF header, "Exif\0\0", TIFF.
        let mut payload = 6_u32.to_be_bytes().to_vec();
        payload.extend_from_slice(b"Exif\0\0");
        payload.extend_from_slice(exif_tiff);

        let build = |offset: u32| {
            // iloc v0: offset 4, length 4, base 0; one item with one extent.
            let mut iloc = 0x4400_u16.to_be_bytes().to_vec();
            iloc.extend_from_slice(&1_u16.to_be_bytes());
            iloc.extend_from_slice(&2_u16.to_be_bytes());
            iloc.extend_from_slice(&0_u16.to_be_bytes());
            iloc.extend_from_slice(&1_u16.to_be_bytes());
            iloc.extend_from_slice(&offset.to_be_bytes());
            iloc.extend_from_slice(&(payload.len() as u32).to_be_bytes());
            let mut meta = full(b"hdlr", 0, 0, b"\0\0\0\0pict\0\0\0\0\0\0\0\0\0\0\0\0\0");
            meta.extend(pitm.clone());
            meta.extend(iinf.clone());
            meta.extend(full(b"iloc", 0, 0, &iloc));
            meta.extend(iprp.clone());
            let meta = full(b"meta", 0, 0, &meta);
            let mut file = ftyp.clone();
            file.extend(meta);
            file
        };
        let head = build(0);
        let offset = (head.len() + 8) as u32;
        let mut file = build(offset);
        file.extend(boxed(b"mdat", &payload));
        file
    }

    #[test]
    fn reads_primary_size_rotation_colour_and_exif() {
        let tiff = b"MM\0*\0\0\0\x08\0\0";
        let file = synthetic(tiff, 3);
        let info = parse(&file).unwrap();
        assert_eq!((info.width, info.height), (4032, 3024));
        assert_eq!(info.rotation, 3);
        assert_eq!(info.orientation(), 6);
        assert_eq!(info.color, HeifColor::Primaries(12));
        assert_eq!(&file[info.exif.unwrap()], tiff);
        assert_eq!(embedded_thumbnail(&file), Err(Skip::UnsupportedFormat));
    }

    #[test]
    fn reads_only_thumbnail_properties_linked_to_the_primary_item() {
        // Use full-width item IDs and put an unrelated image reference first.
        let primary = 70000_u32;
        let thumbnail = 70001_u32;
        let mut infe = thumbnail.to_be_bytes().to_vec();
        infe.extend_from_slice(b"\0\0hvc1\0");
        let mut iinf = 1_u16.to_be_bytes().to_vec();
        iinf.extend(full(b"infe", 3, 0, &infe));
        let ispe =
            |w: u32, h: u32| full(b"ispe", 0, 0, &[w.to_be_bytes(), h.to_be_bytes()].concat());
        let properties = [ispe(4032, 3024), ispe(320, 240), boxed(b"irot", &[3])].concat();
        let mut ipma = 2_u32.to_be_bytes().to_vec();
        ipma.extend_from_slice(&primary.to_be_bytes());
        ipma.extend_from_slice(&[1, 1]);
        ipma.extend_from_slice(&thumbnail.to_be_bytes());
        ipma.extend_from_slice(&[2, 2, 3]);
        let iprp = [boxed(b"ipco", &properties), full(b"ipma", 1, 0, &ipma)].concat();
        let link = |from: u32, to: u32| {
            let mut data = from.to_be_bytes().to_vec();
            data.extend_from_slice(&1_u16.to_be_bytes());
            data.extend_from_slice(&to.to_be_bytes());
            boxed(b"thmb", &data)
        };
        let file = |links: &[Vec<u8>]| {
            let children = [
                full(b"pitm", 1, 0, &primary.to_be_bytes()),
                full(b"iinf", 0, 0, &iinf),
                boxed(b"iprp", &iprp),
                full(b"iref", 1, 0, &links.concat()),
            ]
            .concat();
            [
                boxed(b"ftyp", b"heic\0\0\0\0mif1"),
                full(b"meta", 0, 0, &children),
            ]
            .concat()
        };
        let valid = file(&[link(5, 6), link(thumbnail, primary)]);
        let small = embedded_thumbnail(&valid).unwrap();
        assert_eq!(
            (small.width, small.height, small.orientation()),
            (320, 240, 6)
        );
        let main = parse(&valid).unwrap();
        assert_eq!(
            (main.width, main.height, main.orientation()),
            (4032, 3024, 1)
        );
        assert_eq!(
            embedded_thumbnail(&file(&[link(primary, thumbnail)])),
            Err(Skip::UnsupportedFormat)
        );
        let ambiguous = file(&[link(thumbnail, primary), link(6, primary)]);
        assert_eq!(embedded_thumbnail(&ambiguous), Err(Skip::Malformed));
        assert_eq!(parse(&ambiguous), Ok(main));
    }

    #[test]
    fn sniffs_heic_but_not_avif_or_mp4() {
        let file = synthetic(b"MM\0*\0\0\0\x08\0\0", 0);
        assert!(sniff(&file[..32]));
        let mut avif = boxed(b"ftyp", b"avif\0\0\0\0mif1avif");
        avif.extend_from_slice(&[0; 8]);
        assert!(!sniff(&avif));
        let mp4 = boxed(b"ftyp", b"isom\0\0\x02\0isomiso2mp41");
        assert!(!sniff(&mp4));
    }

    #[test]
    fn rejects_truncated_boxes() {
        let file = synthetic(b"MM\0*\0\0\0\x08\0\0", 0);
        assert!(parse(&file[..file.len() / 2]).is_err());
    }

    #[test]
    fn orientation_matches_exif_codes() {
        let info = |rotation, mirror| HeifInfo {
            width: 1,
            height: 1,
            rotation,
            mirror,
            color: HeifColor::Unspecified,
            exif: None,
        };
        assert_eq!(info(0, None).orientation(), 1);
        assert_eq!(info(1, None).orientation(), 8);
        assert_eq!(info(2, None).orientation(), 3);
        assert_eq!(info(3, None).orientation(), 6);
        assert_eq!(info(0, Some(0)).orientation(), 2);
        assert_eq!(info(0, Some(1)).orientation(), 4);
    }
}
