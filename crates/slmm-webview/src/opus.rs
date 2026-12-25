//! Ogg Opus (RFC 7845): symphonia внутри rodio умеет контейнер Ogg, но не сам
//! кодек Opus, поэтому пакеты разбираются здесь и декодируются `opus-pure`.

use crate::audio::{push_stereo, TrackAudio};
use opus_pure::{MAX_PACKET_SAMPLES, OpusMSDecoder};
use std::io::{Read, Seek, SeekFrom};

/// Opus всегда декодируется в 48 кГц, гранулы в Ogg считаются в той же частоте.
const OPUS_RATE: u32 = 48_000;
const PAGE_HEADER: usize = 27;
/// Максимальный размер страницы Ogg: заголовок, 255 сегментов по 255 байт.
const MAX_PAGE: usize = PAGE_HEADER + 255 + 255 * 255;
/// Страница без завершённых пакетов не несёт позиции.
const NO_GRANULE: u64 = u64::MAX;

struct Page<'a> {
    continued: bool,
    granule: u64,
    serial: u32,
    segments: &'a [u8],
    body: &'a [u8],
    len: usize,
}

impl<'a> Page<'a> {
    fn parse(bytes: &'a [u8]) -> Option<Self> {
        if bytes.len() < PAGE_HEADER || !bytes.starts_with(b"OggS") || bytes[4] != 0 {
            return None;
        }
        let body_start = PAGE_HEADER + bytes[26] as usize;
        let segments = bytes.get(PAGE_HEADER..body_start)?;
        let len = body_start + segments.iter().map(|&size| size as usize).sum::<usize>();
        Some(Self {
            continued: bytes[5] & 1 != 0,
            granule: u64::from_le_bytes(bytes[6..14].try_into().ok()?),
            serial: u32::from_le_bytes(bytes[14..18].try_into().ok()?),
            segments,
            body: bytes.get(body_start..len)?,
            len,
        })
    }
}

/// Следующая целая страница, начиная с `offset`; мусор между страницами пропускается.
fn next_page<'a>(bytes: &'a [u8], offset: &mut usize) -> Option<Page<'a>> {
    while *offset + PAGE_HEADER <= bytes.len() {
        if let Some(page) = Page::parse(&bytes[*offset..]) {
            *offset += page.len;
            return Some(page);
        }
        *offset += 1;
    }
    None
}

struct Head {
    channels: usize,
    pre_skip: u64,
    gain: f32,
    /// 0: моно или стерео, 1: объёмный звук.
    mapping_family: u8,
}

impl Head {
    fn parse(packet: &[u8]) -> Option<Self> {
        if packet.len() < 19 || !packet.starts_with(b"OpusHead") || packet[8] >> 4 != 0 {
            return None;
        }
        let channels = packet[9] as usize;
        let gain_db = f32::from(i16::from_le_bytes([packet[16], packet[17]])) / 256.0;
        Some(Self {
            channels,
            pre_skip: u64::from(u16::from_le_bytes([packet[10], packet[11]])),
            gain: 10.0_f32.powf(gain_db / 20.0),
            mapping_family: packet[18],
        })
    }
}

/// Поток Opus в начале файла: заголовок и номер логического потока.
fn find_head(bytes: &[u8]) -> Option<(Head, u32)> {
    let mut offset = 0;
    // Все начальные страницы (BOS) идут подряд, у Opus это первый же пакет.
    if !bytes.starts_with(b"OggS") {
        return None;
    }
    while let Some(page) = next_page(bytes, &mut offset) {
        if let Some(head) = Head::parse(page.body) {
            return Some((head, page.serial));
        }
        if page.granule != 0 {
            return None;
        }
    }
    None
}

pub fn is_opus(bytes: &[u8]) -> bool {
    find_head(&bytes[..bytes.len().min(MAX_PAGE)]).is_some()
}

pub fn decode(bytes: &[u8]) -> Result<TrackAudio, String> {
    let (head, serial) = find_head(bytes).ok_or("Not an Ogg Opus file")?;
    let mut decoder = OpusMSDecoder::new(OPUS_RATE as i32, head.channels, head.mapping_family)
        .map_err(|error| error.to_string())?;

    let mut pcm = vec![0.0_f32; MAX_PACKET_SAMPLES * head.channels];
    let mut samples = Vec::new();
    let mut to_skip = head.pre_skip;
    let mut last_granule = None;
    let mut packet = Vec::new();
    // Первые два пакета потока: OpusHead и OpusTags.
    let mut headers_left = 2;
    let mut offset = 0;
    while let Some(page) = next_page(bytes, &mut offset) {
        if page.serial != serial {
            continue;
        }
        // Начало пакета потеряно: хвост с этой страницы декодировать нельзя.
        let mut broken = page.continued && packet.is_empty();
        if !page.continued {
            packet.clear();
        }
        let mut body = page.body;
        for &size in page.segments {
            let (segment, rest) = body.split_at(size as usize);
            body = rest;
            packet.extend_from_slice(segment);
            if size == 255 {
                continue;
            }
            if std::mem::take(&mut broken) || packet.is_empty() {
                packet.clear();
                continue;
            }
            if headers_left > 0 {
                headers_left -= 1;
                packet.clear();
                continue;
            }
            // Битый пакет пропускается, остальной трек играет дальше.
            let frames = decoder
                .decode(&packet, MAX_PACKET_SAMPLES, &mut pcm)
                .unwrap_or(0);
            packet.clear();
            let skip = to_skip.min(frames as u64) as usize;
            to_skip -= skip as u64;
            for frame in pcm[..frames * head.channels]
                .chunks_exact_mut(head.channels)
                .skip(skip)
            {
                for sample in frame.iter_mut() {
                    *sample *= head.gain;
                }
                push_stereo(&mut samples, frame);
            }
        }
        if page.granule != NO_GRANULE {
            last_granule = Some(page.granule);
        }
    }
    // Последняя гранула отрезает тишину, которой кодер добил последний пакет.
    if let Some(granule) = last_granule {
        let frames = granule.saturating_sub(head.pre_skip) as usize;
        if frames > 0 {
            samples.truncate(frames.saturating_mul(2));
        }
    }
    if samples.is_empty() {
        return Err("Audio file contains no samples".to_owned());
    }
    Ok(TrackAudio {
        samples,
        sample_rate: OPUS_RATE,
    })
}

/// Длительность по последней грануле: читаются только начало и конец файла.
pub fn probe_duration_ms(file: &mut (impl Read + Seek)) -> Option<u64> {
    let mut start = Vec::new();
    file.seek(SeekFrom::Start(0)).ok()?;
    file.by_ref()
        .take(MAX_PAGE as u64)
        .read_to_end(&mut start)
        .ok()?;
    let (head, serial) = find_head(&start)?;

    let len = file.seek(SeekFrom::End(0)).ok()?;
    file.seek(SeekFrom::Start(len.saturating_sub(2 * MAX_PAGE as u64)))
        .ok()?;
    let mut end = Vec::new();
    file.read_to_end(&mut end).ok()?;
    let mut offset = 0;
    let mut last = None;
    while let Some(page) = next_page(&end, &mut offset) {
        if page.serial == serial && page.granule != NO_GRANULE {
            last = Some(page.granule);
        }
    }
    let frames = last?.checked_sub(head.pre_skip)?;
    (frames > 0).then(|| (frames as f64 * 1000.0 / f64::from(OPUS_RATE)).round() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// 0,5 с стерео: слева синус 440 Гц, справа 880 Гц.
    const TONE: &[u8] = include_bytes!("../../../tests/data/audio/tone.opus");

    fn crossings(samples: &[f32], channel: usize) -> usize {
        let channel: Vec<f32> = samples.iter().skip(channel).step_by(2).copied().collect();
        channel
            .windows(2)
            .filter(|pair| pair[0] <= 0.0 && pair[1] > 0.0)
            .count()
    }

    #[test]
    fn decodes_both_channels_with_exact_length() {
        assert!(is_opus(TONE));
        let audio = decode(TONE).unwrap();
        assert_eq!(audio.sample_rate, OPUS_RATE);
        assert_eq!(audio.frames(), 24_000);
        assert!((218..=222).contains(&crossings(&audio.samples, 0)));
        assert!((438..=442).contains(&crossings(&audio.samples, 1)));
    }

    #[test]
    fn duration_comes_from_the_last_page() {
        assert_eq!(probe_duration_ms(&mut Cursor::new(TONE)), Some(500));
    }

    #[test]
    fn damaged_files_do_not_panic() {
        assert!(!is_opus(b"RIFF"));
        assert!(decode(b"OggS").is_err());
        for len in (0..TONE.len()).step_by(7) {
            let _ = decode(&TONE[..len]);
            let _ = probe_duration_ms(&mut Cursor::new(&TONE[..len]));
        }
        let mut noisy = TONE.to_vec();
        for index in (300..noisy.len()).step_by(97) {
            noisy[index] ^= 0x5a;
        }
        let _ = decode(&noisy);
    }
}
