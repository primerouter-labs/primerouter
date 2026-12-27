//! Authoritative pure-Rust container header duration extraction for audio uploads.
//!
//! Only parses exact container/frame metadata (`WAV`, `FLAC`, `OGG` Opus/Vorbis,
//! `MP4`/`M4A` `mvhd`, `MP3` Xing/VBRI or verified CBR). Never fabricates or guesses
//! duration when metadata is absent, corrupt, or unsupported.

pub(crate) fn extract_audio_duration_millis(bytes: &[u8]) -> Option<u64> {
    if bytes.len() < 12 {
        return None;
    }
    if bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WAVE" {
        return wav_duration_millis(bytes);
    }
    if bytes.starts_with(b"fLaC") {
        return flac_duration_millis(bytes);
    }
    if bytes.starts_with(b"OggS") {
        return ogg_duration_millis(bytes);
    }
    if is_mp4_header(bytes) {
        return mp4_duration_millis(bytes);
    }
    mp3_duration_millis(bytes)
}

fn wav_duration_millis(bytes: &[u8]) -> Option<u64> {
    let mut offset = 12usize;
    let mut byte_rate: Option<u64> = None;
    let mut data_size: Option<u64> = None;
    while offset + 8 <= bytes.len() {
        let id = &bytes[offset..offset + 4];
        let chunk_size = u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().ok()?) as usize;
        let payload_start = offset + 8;
        let payload_end = payload_start.saturating_add(chunk_size).min(bytes.len());
        let payload = &bytes[payload_start..payload_end];
        if id == b"fmt " && payload.len() >= 16 {
            let channels = u16::from_le_bytes(payload[2..4].try_into().ok()?) as u64;
            let sample_rate = u32::from_le_bytes(payload[4..8].try_into().ok()?) as u64;
            let avg_bytes_per_sec = u32::from_le_bytes(payload[8..12].try_into().ok()?) as u64;
            let bits_per_sample = u16::from_le_bytes(payload[14..16].try_into().ok()?) as u64;
            let computed = if avg_bytes_per_sec > 0 {
                avg_bytes_per_sec
            } else {
                sample_rate
                    .saturating_mul(channels)
                    .saturating_mul(bits_per_sample)
                    / 8
            };
            if computed > 0 {
                byte_rate = Some(computed);
            }
        } else if id == b"data" {
            let actual_len = (chunk_size as u64).min((bytes.len() - payload_start) as u64);
            if actual_len > 0 {
                data_size = Some(actual_len);
            }
        }
        if let (Some(rate), Some(size)) = (byte_rate, data_size) {
            return millis_from_ratio(size as u128, rate as u128);
        }
        let padded = chunk_size.saturating_add(chunk_size & 1);
        offset = payload_start.checked_add(padded)?;
    }
    let (rate, size) = (byte_rate?, data_size?);
    millis_from_ratio(size as u128, rate as u128)
}

fn flac_duration_millis(bytes: &[u8]) -> Option<u64> {
    if bytes.len() < 42 {
        return None;
    }
    let block_header = bytes[4];
    let block_type = block_header & 0x7F;
    let block_len =
        ((bytes[5] as usize) << 16) | ((bytes[6] as usize) << 8) | (bytes[7] as usize);
    if block_type != 0 || block_len < 34 || bytes.len() < 8 + 34 {
        return None;
    }
    let streaminfo = &bytes[8..42];
    let packed = u64::from_be_bytes(streaminfo[10..18].try_into().ok()?);
    let sample_rate = (packed >> 44) & 0xFFFFF;
    let total_samples = packed & 0x000F_FFFF_FFFF;
    if sample_rate == 0 || total_samples == 0 {
        return None;
    }
    millis_from_ratio(total_samples as u128, sample_rate as u128)
}

fn ogg_duration_millis(bytes: &[u8]) -> Option<u64> {
    let mut offset = 0usize;
    let mut target_serial: Option<u32> = None;
    let mut sample_rate: Option<u64> = None;
    let mut pre_skip: u64 = 0;
    let mut last_granule: Option<u64> = None;

    while offset + 27 <= bytes.len() {
        if &bytes[offset..offset + 4] != b"OggS" {
            break;
        }
        let granule_raw = i64::from_le_bytes(bytes[offset + 6..offset + 14].try_into().ok()?);
        let serial = u32::from_le_bytes(bytes[offset + 14..offset + 18].try_into().ok()?);
        let segment_count = bytes[offset + 26] as usize;
        let table_start = offset + 27;
        let table_end = table_start.checked_add(segment_count)?;
        if table_end > bytes.len() {
            break;
        }
        let body_len: usize = bytes[table_start..table_end]
            .iter()
            .map(|&segment| segment as usize)
            .sum();
        let body_start = table_end;
        let body_end = body_start.checked_add(body_len)?;
        if body_end > bytes.len() {
            break;
        }
        let payload = &bytes[body_start..body_end];
        if sample_rate.is_none() {
            if payload.len() >= 19 && payload.starts_with(b"OpusHead") {
                target_serial = Some(serial);
                sample_rate = Some(48_000);
                pre_skip = u16::from_le_bytes(payload[10..12].try_into().ok()?) as u64;
            } else if payload.len() >= 16 && payload.starts_with(b"\x01vorbis") {
                let rate = u32::from_le_bytes(payload[12..16].try_into().ok()?) as u64;
                if rate > 0 {
                    target_serial = Some(serial);
                    sample_rate = Some(rate);
                }
            }
        }
        if target_serial == Some(serial) && granule_raw >= 0 {
            last_granule = Some(granule_raw as u64);
        }
        offset = body_end;
    }

    let rate = sample_rate?;
    let granule = last_granule?;
    let samples = granule.checked_sub(pre_skip)?;
    if samples == 0 {
        return None;
    }
    millis_from_ratio(samples as u128, rate as u128)
}

fn is_mp4_header(bytes: &[u8]) -> bool {
    bytes.len() >= 12 && &bytes[4..8] == b"ftyp"
}

fn mp4_duration_millis(bytes: &[u8]) -> Option<u64> {
    find_mp4_box_duration(bytes, 0)
}

fn find_mp4_box_duration(slice: &[u8], depth: usize) -> Option<u64> {
    if depth > 4 {
        return None;
    }
    let mut offset = 0usize;
    while offset + 8 <= slice.len() {
        let size32 = u32::from_be_bytes(slice[offset..offset + 4].try_into().ok()?) as u64;
        let box_type = &slice[offset + 4..offset + 8];
        let (header_len, box_size) = if size32 == 1 {
            if offset + 16 > slice.len() {
                break;
            }
            let size64 = u64::from_be_bytes(slice[offset + 8..offset + 16].try_into().ok()?);
            (16usize, size64)
        } else if size32 == 0 {
            (8usize, (slice.len() - offset) as u64)
        } else {
            (8usize, size32)
        };
        if box_size < header_len as u64 {
            break;
        }
        let box_end = offset
            .saturating_add(usize::try_from(box_size).ok()?)
            .min(slice.len());
        let payload = &slice[offset + header_len..box_end];
        if box_type == b"moov" {
            if let Some(duration) = find_mp4_box_duration(payload, depth + 1) {
                return Some(duration);
            }
        } else if box_type == b"mvhd" {
            return parse_mvhd_duration_millis(payload);
        }
        if box_end <= offset {
            break;
        }
        offset = box_end;
    }
    None
}

fn parse_mvhd_duration_millis(payload: &[u8]) -> Option<u64> {
    let version = *payload.first()?;
    let (timescale, duration): (u64, u64) = match version {
        0 => {
            if payload.len() < 20 {
                return None;
            }
            let timescale = u32::from_be_bytes(payload[12..16].try_into().ok()?) as u64;
            let duration = u32::from_be_bytes(payload[16..20].try_into().ok()?) as u64;
            (timescale, duration)
        }
        1 => {
            if payload.len() < 32 {
                return None;
            }
            let timescale = u32::from_be_bytes(payload[20..24].try_into().ok()?) as u64;
            let duration = u64::from_be_bytes(payload[24..32].try_into().ok()?);
            (timescale, duration)
        }
        _ => return None,
    };
    if timescale == 0 || duration == 0 || duration == u64::MAX {
        return None;
    }
    millis_from_ratio(duration as u128, timescale as u128)
}

#[derive(Clone, Copy)]
struct Mp3FrameHeader {
    mpeg1: bool,
    layer: u8,
    bitrate_kbps: u64,
    sample_rate: u64,
    samples_per_frame: u64,
    frame_len: usize,
    mono: bool,
}

fn mp3_duration_millis(bytes: &[u8]) -> Option<u64> {
    let mut start = 0usize;
    if bytes.len() >= 10 && &bytes[0..3] == b"ID3" {
        let flags = bytes[5];
        let tag_size = (((bytes[6] & 0x7F) as usize) << 21)
            | (((bytes[7] & 0x7F) as usize) << 14)
            | (((bytes[8] & 0x7F) as usize) << 7)
            | ((bytes[9] & 0x7F) as usize);
        let footer = if (flags & 0x10) != 0 { 10 } else { 0 };
        start = 10usize.saturating_add(tag_size).saturating_add(footer);
    }
    if start + 4 > bytes.len() {
        return None;
    }
    let search_limit = bytes.len().min(start.saturating_add(16 * 1024));
    let mut frame_offset = None;
    let mut first_header = None;
    let mut cursor = start;
    while cursor + 4 <= search_limit {
        if let Some(header) = parse_mp3_frame_header(&bytes[cursor..cursor + 4]) {
            let next = cursor.saturating_add(header.frame_len);
            if next <= bytes.len() {
                frame_offset = Some(cursor);
                first_header = Some(header);
                break;
            }
        }
        cursor += 1;
    }
    let offset = frame_offset?;
    let header = first_header?;
    let frame = &bytes[offset..offset + header.frame_len];

    // Check Xing / Info VBR header.
    let side_info = match (header.mpeg1, header.mono) {
        (true, true) => 17,
        (true, false) => 32,
        (false, true) => 9,
        (false, false) => 17,
    };
    let xing_pos = 4 + side_info;
    if xing_pos + 12 <= frame.len()
        && (&frame[xing_pos..xing_pos + 4] == b"Xing"
            || &frame[xing_pos..xing_pos + 4] == b"Info")
    {
        let flags = u32::from_be_bytes(frame[xing_pos + 4..xing_pos + 8].try_into().ok()?);
        if (flags & 0x01) != 0 {
            let total_frames =
                u32::from_be_bytes(frame[xing_pos + 8..xing_pos + 12].try_into().ok()?) as u128;
            if total_frames > 0 {
                let total_samples = total_frames.saturating_mul(header.samples_per_frame as u128);
                return millis_from_ratio(total_samples, header.sample_rate as u128);
            }
        }
    }

    // Check Fraunhofer VBRI VBR header.
    let vbri_pos = 4 + 32;
    if vbri_pos + 18 <= frame.len() && &frame[vbri_pos..vbri_pos + 4] == b"VBRI" {
        let total_frames =
            u32::from_be_bytes(frame[vbri_pos + 14..vbri_pos + 18].try_into().ok()?) as u128;
        if total_frames > 0 {
            let total_samples = total_frames.saturating_mul(header.samples_per_frame as u128);
            return millis_from_ratio(total_samples, header.sample_rate as u128);
        }
    }

    // Verified CBR fallback: confirm a second valid MPEG frame immediately follows.
    let second_offset = offset + header.frame_len;
    if second_offset + 4 <= bytes.len() {
        let second = parse_mp3_frame_header(&bytes[second_offset..second_offset + 4])?;
        if second.layer != header.layer || second.sample_rate != header.sample_rate {
            return None;
        }
    } else {
        // Single-frame MP3 file.
        return millis_from_ratio(header.samples_per_frame as u128, header.sample_rate as u128);
    }

    let mut audio_end = bytes.len();
    if audio_end >= offset + 128 && &bytes[audio_end - 128..audio_end - 125] == b"TAG" {
        audio_end -= 128;
    }
    let audio_bytes = audio_end.saturating_sub(offset) as u128;
    if audio_bytes == 0 {
        return None;
    }
    // bits / (bitrate_kbps * 1000) * 1000 ms == (audio_bytes * 8) / bitrate_kbps
    let millis = audio_bytes.saturating_mul(8) / (header.bitrate_kbps as u128);
    u64::try_from(millis).ok().filter(|&ms| ms > 0)
}

fn parse_mp3_frame_header(hdr: &[u8]) -> Option<Mp3FrameHeader> {
    if hdr.len() < 4 || hdr[0] != 0xFF || (hdr[1] & 0xE0) != 0xE0 {
        return None;
    }
    let version_bits = (hdr[1] >> 3) & 0x03;
    let layer_bits = (hdr[1] >> 1) & 0x03;
    let bitrate_idx = ((hdr[2] >> 4) & 0x0F) as usize;
    let sample_rate_idx = ((hdr[2] >> 2) & 0x03) as usize;
    let padding = ((hdr[2] >> 1) & 0x01) as usize;
    let channel_mode = (hdr[3] >> 6) & 0x03;

    if version_bits == 1 || layer_bits == 0 || bitrate_idx == 0 || bitrate_idx == 15 || sample_rate_idx == 3 {
        return None;
    }
    let mpeg1 = version_bits == 3;
    let layer = match layer_bits {
        3 => 1,
        2 => 2,
        1 => 3,
        _ => return None,
    };

    const V1_L1: [u64; 16] = [0, 32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448, 0];
    const V1_L2: [u64; 16] = [0, 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 0];
    const V1_L3: [u64; 16] = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 0];
    const V2_L1: [u64; 16] = [0, 32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256, 0];
    const V2_L23: [u64; 16] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160, 0];

    let bitrate_kbps = match (mpeg1, layer) {
        (true, 1) => V1_L1[bitrate_idx],
        (true, 2) => V1_L2[bitrate_idx],
        (true, 3) => V1_L3[bitrate_idx],
        (false, 1) => V2_L1[bitrate_idx],
        (false, 2 | 3) => V2_L23[bitrate_idx],
        _ => 0,
    };
    if bitrate_kbps == 0 {
        return None;
    }

    let sample_rate: u64 = match version_bits {
        3 => [44_100, 48_000, 32_000][sample_rate_idx],
        2 => [22_050, 24_000, 16_000][sample_rate_idx],
        0 => [11_025, 12_000, 8_000][sample_rate_idx],
        _ => return None,
    };
    let samples_per_frame: u64 = match (mpeg1, layer) {
        (_, 1) => 384,
        (true, 2 | 3) => 1152,
        (false, 2) => 1152,
        (false, 3) => 576,
        _ => return None,
    };
    let frame_len = if layer == 1 {
        ((12 * (bitrate_kbps * 1000) / sample_rate) as usize + padding) * 4
    } else {
        let coef = if mpeg1 || layer == 2 { 144 } else { 72 };
        (coef * (bitrate_kbps * 1000) / sample_rate) as usize + padding
    };
    if frame_len < 4 {
        return None;
    }

    Some(Mp3FrameHeader {
        mpeg1,
        layer,
        bitrate_kbps,
        sample_rate,
        samples_per_frame,
        frame_len,
        mono: channel_mode == 3,
    })
}

fn millis_from_ratio(numerator: u128, denominator: u128) -> Option<u64> {
    if numerator == 0 || denominator == 0 {
        return None;
    }
    let millis = numerator.checked_mul(1000)? / denominator;
    u64::try_from(millis).ok().filter(|&ms| ms > 0)
}
