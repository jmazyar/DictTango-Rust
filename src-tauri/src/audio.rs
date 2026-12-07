//! Converts Ogg/Speex (`.spx`) audio, common in MDict pronunciation files,
//! to WAV so that the web view can play it.

use oxideav_speex::{SpeexHeader, SpeexStreamDecoder};

/// Upper bound for decoded audio (about 10 minutes of 32 kHz stereo).
const MAX_SAMPLES: usize = 32_000 * 2 * 600;

pub fn is_speex(path: &str) -> bool {
    path.rsplit('.')
        .next()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("spx"))
}

/// Decodes an Ogg/Speex file and returns a 16-bit PCM WAV file.
pub fn speex_to_wav(data: &[u8]) -> Result<Vec<u8>, String> {
    // The decoder is pure Rust; still, never let a malformed file take down
    // the resource handler.
    std::panic::catch_unwind(|| decode(data))
        .unwrap_or_else(|_| Err("the Speex decoder failed on this file".into()))
}

fn decode(data: &[u8]) -> Result<Vec<u8>, String> {
    let packets = ogg_packets(data)?;
    let mut packets = packets.into_iter();
    let header_packet = packets.next().ok_or("empty Ogg stream")?;
    let header =
        SpeexHeader::parse(&header_packet).map_err(|e| format!("not a Speex stream: {e}"))?;
    let stereo = header.nb_channels == 2;
    let rate = header.mode_sampling_rate_hz().unwrap_or(header.rate);
    let mut decoder =
        SpeexStreamDecoder::for_header(&header).map_err(|e| format!("unsupported Speex stream: {e}"))?;

    // Packet 1 is the comment header, followed by `extra_headers` packets.
    let skip = 1 + header.extra_headers.min(16) as usize;
    let mut pcm: Vec<i16> = Vec::new();
    for packet in packets.skip(skip) {
        if packet.is_empty() {
            continue;
        }
        let samples = if stereo {
            decoder.decode_packet_stereo_i16(&packet)
        } else {
            decoder.decode_packet_pcm_i16(&packet)
        };
        match samples {
            Ok(samples) => pcm.extend(samples),
            // Keep what was decoded so far if the tail of a file is damaged.
            Err(e) if !pcm.is_empty() => {
                eprintln!("Speex: stopping at a damaged packet: {e}");
                break;
            }
            Err(e) => return Err(format!("cannot decode Speex audio: {e}")),
        }
        if pcm.len() > MAX_SAMPLES {
            return Err("Speex audio is too long".into());
        }
    }
    Ok(wav(&pcm, rate, if stereo { 2 } else { 1 }))
}

/// Splits the first logical stream of an Ogg file into packets.
fn ogg_packets(data: &[u8]) -> Result<Vec<Vec<u8>>, String> {
    let mut packets = Vec::new();
    let mut current = Vec::new();
    let mut serial = None;
    let mut pos = 0;
    while pos + 27 <= data.len() {
        if &data[pos..pos + 4] != b"OggS" {
            if packets.is_empty() && serial.is_none() {
                return Err("not an Ogg file".into());
            }
            break;
        }
        let page_serial = u32::from_le_bytes(data[pos + 14..pos + 18].try_into().unwrap());
        let segments = data[pos + 26] as usize;
        let lacing_start = pos + 27;
        let body_start = lacing_start + segments;
        let lacing = data
            .get(lacing_start..body_start)
            .ok_or("truncated Ogg page")?;
        let body_len: usize = lacing.iter().map(|&n| n as usize).sum();
        let body = data
            .get(body_start..body_start + body_len)
            .ok_or("truncated Ogg page")?;
        pos = body_start + body_len;

        if *serial.get_or_insert(page_serial) != page_serial {
            continue; // another multiplexed stream
        }
        let mut offset = 0;
        for &size in lacing {
            let size = size as usize;
            current.extend_from_slice(&body[offset..offset + size]);
            offset += size;
            if size < 255 {
                packets.push(std::mem::take(&mut current));
            }
        }
    }
    if packets.is_empty() {
        return Err("no audio packets found".into());
    }
    Ok(packets)
}

fn wav(samples: &[i16], rate: u32, channels: u16) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let block_align = channels * 2;
    let mut out = Vec::with_capacity(44 + samples.len() * 2);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * block_align as u32).to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for sample in samples {
        out.extend_from_slice(&sample.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxideav_speex::SpeexStreamEncoder;

    /// Wraps packets into Ogg pages, one packet per page (CRC left as 0).
    fn ogg(packets: &[Vec<u8>]) -> Vec<u8> {
        let mut out = Vec::new();
        for (sequence, packet) in packets.iter().enumerate() {
            let mut lacing = vec![255u8; packet.len() / 255];
            lacing.push((packet.len() % 255) as u8);
            out.extend_from_slice(b"OggS");
            out.push(0);
            out.push(if sequence == 0 { 2 } else { 0 });
            out.extend_from_slice(&0u64.to_le_bytes());
            out.extend_from_slice(&1234u32.to_le_bytes());
            out.extend_from_slice(&(sequence as u32).to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.push(lacing.len() as u8);
            out.extend_from_slice(&lacing);
            out.extend_from_slice(packet);
        }
        out
    }

    fn encode(rate: u32, frames: usize) -> Vec<u8> {
        let mut encoder = SpeexStreamEncoder::new(rate, 8).unwrap();
        let mut packets = vec![encoder.header().write_bytes().to_vec(), b"comment".to_vec()];
        let frame_samples = encoder.frame_samples();
        for f in 0..frames {
            let frame: Vec<i16> = (0..frame_samples)
                .map(|i| {
                    let t = (f * frame_samples + i) as f32 / rate as f32;
                    ((t * 440.0 * std::f32::consts::TAU).sin() * 8000.0) as i16
                })
                .collect();
            packets.push(encoder.encode_frame(&frame).unwrap());
        }
        ogg(&packets)
    }

    #[test]
    fn converts_narrowband_and_wideband_speex_to_wav() {
        for (rate, frame_samples) in [(8_000u32, 160usize), (16_000, 320), (32_000, 640)] {
            let wav = speex_to_wav(&encode(rate, 25)).unwrap();
            assert_eq!(&wav[..4], b"RIFF");
            assert_eq!(&wav[8..16], b"WAVEfmt ");
            assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), rate);
            let data_len = u32::from_le_bytes(wav[40..44].try_into().unwrap()) as usize;
            assert_eq!(data_len, 25 * frame_samples * 2);
            assert_eq!(wav.len(), 44 + data_len);
            // The tone should not decode to silence.
            let peak = wav[44..]
                .chunks_exact(2)
                .map(|s| i16::from_le_bytes([s[0], s[1]]).unsigned_abs())
                .max()
                .unwrap();
            assert!(peak > 1000, "decoded audio is silent at {rate} Hz");
        }
    }

    #[test]
    fn rejects_non_ogg_data() {
        assert!(speex_to_wav(b"ID3 not speex").is_err());
        assert!(speex_to_wav(b"").is_err());
    }
}
