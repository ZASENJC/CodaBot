//! 将单音轨、无加密的 DASH AAC 分片整理为普通 M4A。只复制经过边界检查的样本，
//! 重新生成时间、大小和偏移表，避免把外部引用或任意附加数据交给来源上传。
use super::{maxBytes, maxSeconds};
use std::{collections::VecDeque, ops::Range};

const maxSamples: usize = 120_000;

fn word(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_be_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

fn take(bytes: &mut &[u8]) -> Option<u32> {
    let value = word(bytes, 0)?;
    *bytes = &bytes[4..];
    Some(value)
}

fn wide(bytes: &mut &[u8]) -> Option<u64> {
    Some(u64::from(take(bytes)?) << 32 | u64::from(take(bytes)?))
}

#[derive(Clone, Copy)]
struct Atom<'a> {
    kind: &'a [u8],
    body: &'a [u8],
    start: usize,
    payloadStart: usize,
}

fn atoms(mut bytes: &[u8]) -> Option<Vec<Atom<'_>>> {
    let mut result = Vec::new();
    let mut start = 0;
    while !bytes.is_empty() {
        let raw = bytes;
        let short = take(&mut bytes)?;
        let kind = bytes.get(..4)?;
        bytes = &bytes[4..];
        let size = match short {
            0 => raw.len(),
            1 => usize::try_from(wide(&mut bytes)?).ok()?,
            n => n as usize,
        };
        let body = raw.get(raw.len() - bytes.len()..size)?;
        if result.len() >= maxSamples {
            return None;
        }
        result.push(Atom {
            kind,
            body,
            start,
            payloadStart: start + size - body.len(),
        });
        start += size;
        bytes = &raw[size..];
    }
    Some(result)
}

fn one<'a>(items: &[Atom<'a>], kind: &[u8]) -> Option<&'a [u8]> {
    let mut entries = items.iter().filter(|a| a.kind == kind);
    let item = entries.next()?;
    entries.next().is_none().then_some(item.body)
}

fn descriptor<'a>(bytes: &'a [u8], tag: u8) -> Option<&'a [u8]> {
    if *bytes.first()? != tag {
        return None;
    }
    let mut size = 0;
    for pos in 1..=4 {
        let byte = *bytes.get(pos)?;
        size = size * 128 + usize::from(byte & 127);
        if byte & 128 == 0 {
            return bytes.get(pos + 1..pos + 1 + size);
        }
    }
    None
}

fn aacDescription(stsd: &[u8]) -> Option<()> {
    if word(stsd, 0)? != 0 || word(stsd, 4)? != 1 {
        return None;
    }
    let entries = atoms(stsd.get(8..)?)?;
    let audio = one(&entries, b"mp4a")?;
    if entries.len() != 1 || word(audio, 6)? != 0x00010000 {
        return None;
    }
    let config = atoms(audio.get(28..)?)?;
    if config.iter().any(|a| !matches!(a.kind, b"esds" | b"btrt")) {
        return None;
    }
    let esds = one(&config, b"esds")?;
    if word(esds, 0)? != 0 {
        return None;
    }
    let stream = descriptor(esds.get(4..)?, 3)?;
    let flags = *stream.get(2)?;
    let mut at = if flags & 128 != 0 { 5 } else { 3 };
    if flags & 64 != 0 {
        at += 1 + usize::from(*stream.get(at)?);
    }
    if flags & 32 != 0 {
        at += 2;
    }
    let decoder = descriptor(stream.get(at..)?, 4)?;
    if *decoder.first()? != 0x40 || decoder.get(1)? >> 2 != 5 {
        return None;
    }
    let audioConfig = descriptor(decoder.get(13..)?, 5)?;
    let bits = u16::from_be_bytes(audioConfig.get(..2)?.try_into().ok()?);
    (bits >> 11 == 2
        && (bits >> 7) & 15 <= 12
        && (1..=7).contains(&((bits >> 3) & 15))
        && bits & 7 == 0)
        .then_some(())
}

// 媒体区间和样本均按文件偏移递增，拒绝重叠、越界和指向容器头的引用。
struct Samples<'a> {
    input: &'a [u8],
    media: VecDeque<Range<usize>>,
    end: usize,
    payload: Vec<u8>,
    sizes: Vec<u32>,
    times: Vec<(u32, u32)>,
    duration: u64,
}

impl Samples<'_> {
    fn push(&mut self, start: usize, size: u32, duration: u32) -> Option<usize> {
        let end = start.checked_add(size as usize)?;
        while self.media.front()?.end <= start {
            self.media.pop_front();
        }
        let range = self.media.front()?;
        if start < self.end
            || start < range.start
            || end > range.end
            || size == 0
            || duration == 0
            || self.sizes.len() >= maxSamples
        {
            return None;
        }
        self.payload.extend_from_slice(self.input.get(start..end)?);
        self.sizes.push(size);
        if let Some((count, prev)) = self.times.last_mut()
            && *prev == duration
        {
            *count += 1;
        } else {
            self.times.push((1, duration));
        }
        self.duration += u64::from(duration);
        self.end = end;
        Some(end)
    }

    fn fragment(&mut self, fragment: Atom<'_>, track: u32, defaults: &[u8]) -> Option<()> {
        let traf = atoms(one(&atoms(fragment.body)?, b"traf")?)?;
        if traf
            .iter()
            .any(|a| matches!(a.kind, b"senc" | b"saiz" | b"saio" | b"sbgp" | b"sgpd"))
        {
            return None;
        }
        let mut header = one(&traf, b"tfhd")?;
        let flags = take(&mut header)?;
        if flags & !0x02003b != 0 || take(&mut header)? != track {
            return None;
        }
        let base = if flags & 1 != 0 {
            usize::try_from(wide(&mut header)?).ok()?
        } else {
            fragment.start
        };
        if flags & 2 != 0 && take(&mut header)? != 1 {
            return None;
        }
        let defaultDuration = if flags & 8 != 0 {
            take(&mut header)?
        } else {
            word(defaults, 12)?
        };
        let defaultSize = if flags & 16 != 0 {
            take(&mut header)?
        } else {
            word(defaults, 16)?
        };
        if flags & 32 != 0 {
            take(&mut header)?;
        }
        let mut time = one(&traf, b"tfdt")?;
        let clock = match take(&mut time)? {
            0 => u64::from(take(&mut time)?),
            0x01000000 => wide(&mut time)?,
            _ => return None,
        };
        if !header.is_empty() || !time.is_empty() || clock != self.duration {
            return None;
        }
        let mut cursor = base;
        for run in traf.iter().filter(|a| a.kind == b"trun") {
            let mut data = run.body;
            let fields = take(&mut data)?;
            let count = take(&mut data)? as usize;
            if fields & !0x01000f05 != 0 || count == 0 || count > maxSamples - self.sizes.len() {
                return None;
            }
            if fields & 1 != 0 {
                cursor = base.checked_add_signed(take(&mut data)? as i32 as isize)?;
            }
            if fields & 4 != 0 {
                take(&mut data)?;
            }
            for _ in 0..count {
                let duration = if fields & 0x100 != 0 {
                    take(&mut data)?
                } else {
                    defaultDuration
                };
                let size = if fields & 0x200 != 0 {
                    take(&mut data)?
                } else {
                    defaultSize
                };
                if fields & 0x400 != 0 {
                    take(&mut data)?;
                }
                if fields & 0x800 != 0 && take(&mut data)? != 0 {
                    return None;
                }
                cursor = self.push(cursor, size, duration)?;
            }
            if !data.is_empty() {
                return None;
            }
        }
        (self.duration > clock).then_some(())
    }

    fn flat(&mut self, table: &[Atom<'_>]) -> Option<()> {
        if table
            .iter()
            .any(|a| matches!(a.kind, b"senc" | b"saiz" | b"saio" | b"ctts" | b"stz2"))
        {
            return None;
        }
        let mut sizes = one(table, b"stsz")?;
        if take(&mut sizes)? != 0 {
            return None;
        }
        let fixed = take(&mut sizes)?;
        let count = take(&mut sizes)? as usize;
        if count == 0 || count > maxSamples {
            return None;
        }
        let mut times = one(table, b"stts")?;
        if take(&mut times)? != 0 {
            return None;
        }
        let mut durations = Vec::new();
        for _ in 0..take(&mut times)? {
            let number = take(&mut times)? as usize;
            if number == 0 || number > count - durations.len() {
                return None;
            }
            durations.resize(durations.len() + number, take(&mut times)?);
        }
        if !times.is_empty() || durations.len() != count {
            return None;
        }
        let mut mapping = one(table, b"stsc")?;
        if take(&mut mapping)? != 0 {
            return None;
        }
        let entries = take(&mut mapping)? as usize;
        if entries > count || mapping.len() != entries * 12 || word(mapping, 0)? != 1 {
            return None;
        }
        let mut offsets = table.iter().filter(|a| matches!(a.kind, b"stco" | b"co64"));
        let offsetBox = offsets.next()?;
        let mut data = offsetBox.body;
        if offsets.next().is_some() || take(&mut data)? != 0 {
            return None;
        }
        let chunks = take(&mut data)?;
        if chunks as usize > count {
            return None;
        }
        let mut length = 0;
        for index in 1..=chunks {
            if !mapping.is_empty() && word(mapping, 0)? == index {
                take(&mut mapping)?;
                length = take(&mut mapping)?;
                if length == 0 || take(&mut mapping)? != 1 {
                    return None;
                }
            }
            let mut cursor = if offsetBox.kind == b"co64" {
                usize::try_from(wide(&mut data)?).ok()?
            } else {
                take(&mut data)? as usize
            };
            for _ in 0..length {
                let size = if fixed == 0 { take(&mut sizes)? } else { fixed };
                cursor = self.push(cursor, size, *durations.get(self.sizes.len())?)?;
            }
        }
        (sizes.is_empty() && data.is_empty() && mapping.is_empty() && self.sizes.len() == count)
            .then_some(())
    }
}

fn pack(kind: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::from([0; 4]);
    out.extend_from_slice(kind);
    for part in parts {
        out.extend_from_slice(part);
    }
    let size = (out.len() as u32).to_be_bytes();
    out[..4].copy_from_slice(&size);
    out
}

fn table(kind: &[u8; 4], count: u32, fields: impl IntoIterator<Item = u32>) -> Vec<u8> {
    let data: Vec<u8> = fields.into_iter().flat_map(u32::to_be_bytes).collect();
    pack(kind, &[&[0; 4], &count.to_be_bytes(), &data])
}

fn headerValue(body: &[u8], len: usize) -> Option<u32> {
    let offset = match body.first()? {
        0 if body.len() == len => 12,
        1 if body.len() == len + 12 => 20,
        _ => return None,
    };
    word(body, offset).filter(|&v| v != 0)
}

fn withDuration(kind: &[u8; 4], body: &[u8], duration: u64) -> Option<Vec<u8>> {
    let mut output = body.to_vec();
    let offset = if kind == b"tkhd" { 20 } else { 16 };
    if body[0] == 0 {
        output
            .get_mut(offset..offset + 4)?
            .copy_from_slice(&u32::try_from(duration).ok()?.to_be_bytes());
    } else {
        output
            .get_mut(offset + 8..offset + 16)?
            .copy_from_slice(&duration.to_be_bytes());
    }
    Some(pack(kind, &[&output]))
}

pub(super) fn remux(input: &[u8]) -> Option<Vec<u8>> {
    let top = atoms(input)?;
    let brand = one(&top, b"ftyp")?;
    if brand.len() < 8 || brand.len() % 4 != 0 {
        return None;
    }
    let movie = atoms(one(&top, b"moov")?)?;
    let track = atoms(one(&movie, b"trak")?)?;
    if track.iter().any(|a| a.kind == b"edts") {
        return None;
    }
    let media = atoms(one(&track, b"mdia")?)?;
    let info = atoms(one(&media, b"minf")?)?;
    let sampleTable = atoms(one(&info, b"stbl")?)?;
    let mvhd = one(&movie, b"mvhd")?;
    let tkhd = one(&track, b"tkhd")?;
    let mdhd = one(&media, b"mdhd")?;
    let hdlr = one(&media, b"hdlr")?;
    let smhd = one(&info, b"smhd")?;
    let movieScale = u64::from(headerValue(mvhd, 100)?);
    let trackId = headerValue(tkhd, 84)?;
    let scale = u64::from(headerValue(mdhd, 24)?);
    if (word(mvhd, 0)? | word(mdhd, 0)?) & 0xffffff != 0
        || word(tkhd, 0)? & 0xfffff0 != 0
        || word(hdlr, 0)? != 0
    {
        return None;
    }
    if hdlr.len() < 24 || hdlr.get(8..12)? != b"soun" || smhd.len() != 8 || word(smhd, 0)? != 0 {
        return None;
    }
    let stsd = one(&sampleTable, b"stsd")?;
    aacDescription(stsd)?;
    let refs = one(&atoms(one(&info, b"dinf")?)?, b"dref")?;
    // 唯一的数据引用必须是文件内部，不得引用其他文件或 URL。
    if word(refs, 0)? != 0 || word(refs, 4)? != 1 {
        return None;
    }
    let locations = atoms(refs.get(8..)?)?;
    if locations.len() != 1 || one(&locations, b"url ")? != 1u32.to_be_bytes() {
        return None;
    }
    let mut samples = Samples {
        input,
        media: top
            .iter()
            .filter(|a| a.kind == b"mdat")
            .map(|a| a.payloadStart..a.payloadStart + a.body.len())
            .collect(),
        end: 0,
        payload: Vec::new(),
        sizes: Vec::new(),
        times: Vec::new(),
        duration: 0,
    };
    if top.iter().any(|a| a.kind == b"moof") {
        let defaults = one(&atoms(one(&movie, b"mvex")?)?, b"trex")?;
        if defaults.len() != 24
            || word(defaults, 0)? != 0
            || word(defaults, 4)? != trackId
            || word(defaults, 8)? != 1
        {
            return None;
        }
        for fragment in top.iter().filter(|a| a.kind == b"moof") {
            samples.fragment(*fragment, trackId, defaults)?;
        }
    } else {
        if movie.iter().any(|a| a.kind == b"mvex") {
            return None;
        }
        samples.flat(&sampleTable)?;
    }
    if samples.duration == 0 || samples.duration > maxSeconds * scale {
        return None;
    }
    let duration = samples.duration.checked_mul(movieScale)?.div_ceil(scale);
    let ftyp = pack(b"ftyp", &[b"M4A \0\0\0\0M4A isommp42"]);
    let count = samples.sizes.len() as u32;
    let stts = table(
        b"stts",
        samples.times.len() as u32,
        samples.times.into_iter().flat_map(|(n, d)| [n, d]),
    );
    let stsc = table(b"stsc", 1, [1, count, 1]);
    let stco = table(b"stco", 1, [ftyp.len() as u32 + 8]);
    let stsz = table(b"stsz", 0, std::iter::once(count).chain(samples.sizes));
    let stbl = pack(
        b"stbl",
        &[&pack(b"stsd", &[stsd]), &stts, &stsc, &stsz, &stco],
    );
    let minf = pack(
        b"minf",
        &[
            &pack(b"smhd", &[smhd]),
            &pack(b"dinf", &[&pack(b"dref", &[refs])]),
            &stbl,
        ],
    );
    let mdia = pack(
        b"mdia",
        &[
            &withDuration(b"mdhd", mdhd, samples.duration)?,
            &pack(b"hdlr", &[hdlr]),
            &minf,
        ],
    );
    let trak = pack(b"trak", &[&withDuration(b"tkhd", tkhd, duration)?, &mdia]);
    let moov = pack(b"moov", &[&withDuration(b"mvhd", mvhd, duration)?, &trak]);
    let mut out = ftyp;
    out.extend(pack(b"mdat", &[&samples.payload]));
    out.extend(moov);
    (out.len() <= maxBytes).then_some(out)
}
