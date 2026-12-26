use super::{Decoder, SeekableDecoder, SoundStreamInfo, Substream, SubstreamTagReader};
use ruffle_common::buffer::Slice;
use std::io::{Cursor, Read};
use swf::SoundFormat;
use thiserror::Error;

const INDEX_TABLE: [&[i16]; 4] = [
    &[-1, 2],
    &[-1, -1, 2, 4],
    &[-1, -1, -1, -1, 2, 4, 6, 8],
    &[-1, -1, -1, -1, -1, -1, -1, -1, 1, 2, 4, 6, 8, 10, 13, 16],
];

const STEP_TABLE: [u16; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];

static DELTA_TABLE: [[[u16; 16]; STEP_TABLE.len()]; 4] = {
    let mut table = [[[0; 16]; STEP_TABLE.len()]; 4];
    let mut magnitude_bits = 1;
    while magnitude_bits <= 4 {
        let mut step_index = 0;
        while step_index < STEP_TABLE.len() {
            let step = STEP_TABLE[step_index];
            let mut magnitude = 0;
            while magnitude < 1 << magnitude_bits {
                let mut delta = step >> magnitude_bits;
                let mut bit = 0;
                while bit < magnitude_bits {
                    if magnitude & (1 << bit) != 0 {
                        delta += step >> (magnitude_bits - 1 - bit);
                    }
                    bit += 1;
                }
                table[magnitude_bits - 1][step_index][magnitude] = delta;
                magnitude += 1;
            }
            step_index += 1;
        }
        magnitude_bits += 1;
    }
    table
};

#[derive(Debug, Error)]
pub enum Error {
    #[error("Invalid ADPCM sound")]
    Invalid,
}

#[derive(Clone, Default)]
struct Channel {
    sample: i16,
    step_index: i16,
}

struct ChunkedBitReader<R> {
    inner: R,
    chunk: [u8; 64],
    chunk_pos: usize,
    chunk_len: usize,

    bits: u64,
    num_bits: u32,
}

impl<R: Read> ChunkedBitReader<R> {
    fn new(inner: R) -> Self {
        Self {
            inner,
            chunk: [0; 64],
            chunk_pos: 0,
            chunk_len: 0,
            bits: 0,
            num_bits: 0,
        }
    }

    fn into_inner(self) -> R {
        self.inner
    }

    #[inline]
    fn read(&mut self, count: u32) -> Option<u32> {
        if self.num_bits < count {
            self.refill();
            if self.num_bits < count {
                return None;
            }
        }
        let value = (self.bits >> (64 - count)) as u32;
        self.bits <<= count;
        self.num_bits -= count;
        Some(value)
    }

    #[cold]
    fn refill(&mut self) {
        while self.num_bits <= 56 {
            if self.chunk_pos == self.chunk_len {
                self.chunk_pos = 0;
                self.chunk_len = self.inner.read(&mut self.chunk).unwrap_or(0);
                if self.chunk_len == 0 {
                    return;
                }
            }
            self.bits |= u64::from(self.chunk[self.chunk_pos]) << (56 - self.num_bits);
            self.chunk_pos += 1;
            self.num_bits += 8;
        }
    }
}

pub struct AdpcmDecoder<R: Read> {
    inner: ChunkedBitReader<R>,
    sample_rate: u16,
    bits_per_sample: usize,
    sample_num: u16,
    channels: Vec<Channel>,
}

impl<R: Read> AdpcmDecoder<R> {
    pub fn new(inner: R, is_stereo: bool, sample_rate: u16) -> Result<Self, Error> {
        let mut reader = ChunkedBitReader::new(inner);
        let bits_per_sample = reader.read(2).ok_or(Error::Invalid)? as usize + 2;

        let num_channels = if is_stereo { 2 } else { 1 };

        Ok(Self {
            inner: reader,
            sample_rate,
            bits_per_sample,
            sample_num: 0,
            channels: vec![Default::default(); num_channels],
        })
    }
}

impl<R: Read> Iterator for AdpcmDecoder<R> {
    type Item = [i16; 2];

    fn next(&mut self) -> Option<Self::Item> {
        if self.sample_num == 0 {
            // The initial sample values are NOT byte-aligned.
            for channel in &mut self.channels {
                channel.sample = self.inner.read(16)? as i16;
                channel.step_index = self.inner.read(6)? as i16;
            }
        }

        self.sample_num = (self.sample_num + 1) % 4095;

        for channel in &mut self.channels {
            // `data` is sign-magnitude, NOT two's complement.
            let data = self.inner.read(self.bits_per_sample as u32)?;
            let sign_mask = 1 << (self.bits_per_sample - 1);
            let magnitude = data & !sign_mask;

            let delta = DELTA_TABLE[self.bits_per_sample - 2][channel.step_index as usize]
                [magnitude as usize];

            channel.sample = if (data & sign_mask) != 0 {
                (channel.sample as i32 - delta as i32).max(i16::MIN.into())
            } else {
                (channel.sample as i32 + delta as i32).min(i16::MAX.into())
            } as i16;

            channel.step_index += INDEX_TABLE[self.bits_per_sample - 2][magnitude as usize];
            channel.step_index = channel.step_index.clamp(0, STEP_TABLE.len() as i16 - 1);
        }

        let left = self.channels[0].sample;
        let right = self.channels.get(1).map_or(left, |c| c.sample);
        Some([left, right])
    }
}

impl<R: std::io::Read + Send + Sync> Decoder for AdpcmDecoder<R> {
    #[inline]
    fn num_channels(&self) -> u8 {
        self.channels.len() as u8
    }

    #[inline]
    fn sample_rate(&self) -> u16 {
        self.sample_rate
    }
}

impl<R: AsRef<[u8]> + Default + Send + Sync> SeekableDecoder for AdpcmDecoder<Cursor<R>> {
    #[inline]
    fn reset(&mut self) {
        // TODO: This is funky.
        // I want to reset the bit reader and `Cursor` to their initial positions,
        // but have to work around the borrowing rules of Rust.
        let bit_stream =
            std::mem::replace(&mut self.inner, ChunkedBitReader::new(Default::default()));
        let mut cursor = bit_stream.into_inner();
        cursor.set_position(0);
        *self = AdpcmDecoder::new(cursor, self.num_channels() == 2, self.sample_rate())
            .expect("Existing valid decoder should be valid when recreated");
    }
}

/// ADPCM substream decoder.
///
/// Stream sounds encoded with ADPCM have an ADPCM header in each `SoundStreamBlock` tag, unlike
/// other compression formats that remain the same as if they were a single sound clip.
/// Therefore, we must recreate the decoder with each `SoundStreamBlock` to parse the additional
/// headers.
pub struct AdpcmSubstreamDecoder {
    format: SoundFormat,
    tag_reader: SubstreamTagReader,
    decoder: AdpcmDecoder<Slice>,
}

impl AdpcmSubstreamDecoder {
    pub fn new(stream_info: &SoundStreamInfo, data_stream: Substream) -> Result<Self, Error> {
        let empty_buffer = data_stream.buffer().to_empty_slice();
        let mut tag_reader = SubstreamTagReader::new(stream_info, data_stream);
        let audio_data = tag_reader.next().unwrap_or(empty_buffer);
        let decoder = AdpcmDecoder::new(
            audio_data,
            stream_info.stream_format.is_stereo,
            stream_info.stream_format.sample_rate,
        )?;
        Ok(Self {
            format: stream_info.stream_format.clone(),
            tag_reader,
            decoder,
        })
    }
}

impl Decoder for AdpcmSubstreamDecoder {
    fn num_channels(&self) -> u8 {
        self.decoder.num_channels()
    }
    fn sample_rate(&self) -> u16 {
        self.decoder.sample_rate()
    }
}

impl Iterator for AdpcmSubstreamDecoder {
    type Item = [i16; 2];

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        if let Some(sample_frame) = self.decoder.next() {
            // Return sample frames until the decoder has exhausted
            // the SoundStreamBlock tag.
            Some(sample_frame)
        } else if let Some(audio_data) = self.tag_reader.next() {
            // We've reached the end of the sound stream block tag, so
            // read the next one and recreate the decoder.
            // `AdpcmDecoder` read the ADPCM header when it is created.
            self.decoder =
                AdpcmDecoder::new(audio_data, self.format.is_stereo, self.format.sample_rate)
                    .ok()?;
            self.decoder.next()
        } else {
            // No more SoundStreamBlock tags.
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dribble<'a>(&'a [u8], usize);

    impl Read for Dribble<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.1 = self.1 % 5 + 1;
            let max = self.1.min(buf.len());
            self.0.read(&mut buf[..max])
        }
    }

    fn noise(len: usize, bits_per_sample: u8) -> Vec<u8> {
        let mut state = 0x2545_f491_u32;
        let mut data: Vec<u8> = (0..len)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                (state >> 11) as u8
            })
            .collect();
        data[0] = data[0] & 0x3f | (bits_per_sample - 2) << 6;
        data
    }

    fn take_bits(data: &[u8], pos: &mut usize, count: usize) -> Option<i32> {
        if *pos + count > data.len() * 8 {
            return None;
        }
        let mut value = 0;
        for i in *pos..*pos + count {
            value = value << 1 | i32::from(data[i / 8] >> (7 - i % 8) & 1);
        }
        *pos += count;
        Some(value)
    }

    fn reference_frame(
        data: &[u8],
        pos: &mut usize,
        bits: usize,
        first: bool,
        state: &mut [(i32, i32)],
    ) -> Option<[i16; 2]> {
        if first {
            for (sample, index) in state.iter_mut() {
                *sample = i32::from(take_bits(data, pos, 16)? as i16);
                *index = take_bits(data, pos, 6)?;
            }
        }
        for (sample, index) in state.iter_mut() {
            let code = take_bits(data, pos, bits)?;
            let magnitude = code & ((1 << (bits - 1)) - 1);
            let step = i32::from(STEP_TABLE[*index as usize]);
            let mut delta = step >> (bits - 1);
            for bit in 0..bits - 1 {
                if magnitude >> bit & 1 != 0 {
                    delta += step >> (bits - 2 - bit);
                }
            }
            if code >> (bits - 1) != 0 {
                delta = -delta;
            }
            *sample = (*sample + delta).clamp(i16::MIN.into(), i16::MAX.into());
            *index = (*index + i32::from(INDEX_TABLE[bits - 2][magnitude as usize])).clamp(0, 88);
        }
        Some([state[0].0 as i16, state[state.len() - 1].0 as i16])
    }

    fn reference(data: &[u8], bits: usize, channels: usize) -> Vec<[i16; 2]> {
        let mut pos = 2;
        let mut state = vec![(0, 0); channels];
        let mut frames = Vec::new();
        while let Some(frame) =
            reference_frame(data, &mut pos, bits, frames.len() % 4095 == 0, &mut state)
        {
            frames.push(frame);
        }
        frames
    }

    #[test]
    fn matches_reference() {
        for bits in 2..=5 {
            for is_stereo in [false, true] {
                for len in [1, 4, 63, 64, 65, 7001] {
                    let data = noise(len, bits);
                    let expected = reference(&data, bits.into(), 1 + usize::from(is_stereo));

                    let mut decoder =
                        AdpcmDecoder::new(Cursor::new(&data[..]), is_stereo, 22050).unwrap();
                    assert_eq!(decoder.by_ref().collect::<Vec<_>>(), expected);
                    decoder.reset();
                    assert_eq!(decoder.collect::<Vec<_>>(), expected);

                    let dribble = AdpcmDecoder::new(Dribble(&data, 0), is_stereo, 22050).unwrap();
                    assert_eq!(dribble.collect::<Vec<_>>(), expected);
                }
            }
        }
    }
}
