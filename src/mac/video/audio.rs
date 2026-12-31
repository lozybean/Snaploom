//! Combine audio by presentation time, in units of one PCM frame. A short
//! delay tolerates the two capture devices delivering packets out of order.
use super::{RATE, time};
use objc2_core_audio_types::*;
use objc2_core_foundation::CFRetained;
use objc2_core_media::*;
use snaploom::Result;
use std::{
    collections::VecDeque,
    ptr::{self, NonNull},
};

pub type Stereo = [f32; 2];
pub const CHUNK: usize = 1024;
const MAX_PENDING: i64 = RATE as i64 * 2;

#[derive(Default)]
pub struct Mixer {
    pub written: i64,
    pending: VecDeque<Stereo>,
}

impl Mixer {
    pub fn add(&mut self, start: i64, data: &[Stereo], gain: f32) -> Result<()> {
        let offset = start - self.written;
        let end = offset + data.len() as i64;
        if end <= 0 {
            return Ok(());
        }
        if end > MAX_PENDING {
            return Err("音频时间戳异常或编码器持续繁忙。".into());
        }
        if end as usize > self.pending.len() {
            self.pending.resize(end as usize, [0.; 2]);
        }
        let input = data.iter().skip((-offset).max(0) as usize);
        let output = self.pending.iter_mut().skip(offset.max(0) as usize);
        for (frame, sample) in output.zip(input) {
            for i in 0..2 {
                frame[i] += sample[i] * gain;
            }
        }
        Ok(())
    }

    pub fn take(&mut self, until: i64) -> Vec<Stereo> {
        let count = (until - self.written).clamp(0, CHUNK as i64) as usize;
        self.written += count as i64;
        (0..count)
            .map(|_| {
                self.pending
                    .pop_front()
                    .unwrap_or_default()
                    .map(|x| x.clamp(-1., 1.))
            })
            .collect()
    }

    pub fn cut(&mut self) {
        self.pending.clear();
    }
}

// AudioBufferList ends with a variable-length array. Reserve both slots for
// the planar stereo layout emitted by ScreenCaptureKit.
#[repr(C)]
struct Buffers {
    count: u32,
    planes: [AudioBuffer; 2],
}

pub fn decode(sample: &CMSampleBuffer) -> Result<Vec<Stereo>> {
    unsafe {
        let format = sample.format_description().ok_or("缺少音频格式")?;
        let info = CMAudioFormatDescriptionGetStreamBasicDescription(&format)
            .as_ref()
            .ok_or("无效的音频格式")?;
        let channels = info.mChannelsPerFrame;
        let count = sample.num_samples();
        if info.mFormatID != kAudioFormatLinearPCM
            || info.mSampleRate != RATE as f64
            || info.mFormatFlags & kAudioFormatFlagIsFloat == 0
            || info.mFormatFlags & kAudioFormatFlagIsBigEndian != 0
            || info.mBitsPerChannel != 32
            || !(1..=2).contains(&channels)
            || !(1..=RATE as isize).contains(&count)
        {
            return Err("录音设备未提供 48 kHz 浮点 PCM。请检查音频输入设备。".into());
        }
        let n = count as usize;
        let planar = info.mFormatFlags & kAudioFormatFlagIsNonInterleaved != 0;
        let per_plane = if planar { 1 } else { channels };
        let mut data = vec![0f32; n * channels as usize];
        let mut list = Buffers {
            count: channels / per_plane,
            planes: [AudioBuffer {
                mNumberChannels: per_plane,
                mDataByteSize: n as u32 * per_plane * 4,
                mData: data.as_mut_ptr().cast(),
            }; 2],
        };
        if list.count == 2 {
            list.planes[1].mData = data.as_mut_ptr().add(n).cast();
        }
        // Both planes point into data for the duration of this synchronous copy.
        if sample.copy_pcm_data_into_audio_buffer_list(0, n as i32, NonNull::from(&mut list).cast())
            != 0
        {
            return Err("读取录音数据失败".into());
        }
        Ok((0..n)
            .map(|i| match (channels, planar) {
                (1, _) => [data[i]; 2],
                (_, true) => [data[i], data[n + i]],
                _ => [data[2 * i], data[2 * i + 1]],
            })
            .collect())
    }
}

pub fn format() -> Result<CFRetained<CMAudioFormatDescription>> {
    let mut asbd = AudioStreamBasicDescription {
        mSampleRate: RATE as f64,
        mFormatID: kAudioFormatLinearPCM,
        mFormatFlags: kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked,
        mBytesPerPacket: 8,
        mFramesPerPacket: 1,
        mBytesPerFrame: 8,
        mChannelsPerFrame: 2,
        mBitsPerChannel: 32,
        mReserved: 0,
    };
    let mut raw = ptr::null();
    unsafe {
        let status = CMAudioFormatDescriptionCreate(
            None,
            NonNull::from(&mut asbd),
            0,
            ptr::null(),
            0,
            ptr::null(),
            None,
            NonNull::from(&mut raw),
        );
        if status != 0 {
            return Err(format!("创建录音格式失败 ({status})"));
        }
        Ok(CFRetained::from_raw(
            NonNull::new(raw.cast_mut()).ok_or("缺少录音格式")?,
        ))
    }
}

pub fn buffer(
    format: &CMAudioFormatDescription,
    pts: i64,
    frames: &[Stereo],
) -> Result<CFRetained<CMSampleBuffer>> {
    let bytes = size_of_val(frames);
    let mut block = ptr::null_mut();
    let mut sample = ptr::null_mut();
    // Core Media owns the allocation. The writer may retain the sample after
    // this function returns, so never wrap the caller's short-lived slice.
    unsafe {
        let status = CMBlockBuffer::create_with_memory_block(
            None,
            ptr::null_mut(),
            bytes,
            None,
            ptr::null(),
            0,
            bytes,
            0,
            NonNull::from(&mut block),
        );
        if status != 0 {
            return Err(format!("分配录音缓冲区失败 ({status})"));
        }
        let block = CFRetained::from_raw(NonNull::new(block).ok_or("缺少录音缓冲区")?);
        if CMBlockBuffer::replace_data_bytes(NonNull::from(frames).cast(), &block, 0, bytes) != 0 {
            return Err("写入录音缓冲区失败".into());
        }
        let status = CMAudioSampleBufferCreateReadyWithPacketDescriptions(
            None,
            &block,
            format,
            frames.len() as isize,
            time(pts),
            ptr::null(),
            NonNull::from(&mut sample),
        );
        if status != 0 {
            return Err(format!("创建音频样本失败 ({status})"));
        }
        Ok(CFRetained::from_raw(
            NonNull::new(sample).ok_or("缺少音频样本")?,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn aligns_mixes_clips_and_discards_late_or_paused_samples() {
        let mut m = Mixer::default();
        m.add(2, &[[0.5, -0.5]; 3], 1.).unwrap();
        m.add(1, &[[0.8, -0.8]; 2], 1.).unwrap();
        assert_eq!(m.take(3), [[0., 0.], [0.8, -0.8], [1., -1.]]);
        m.cut();
        m.add(2, &[[0.1; 2], [0.2; 2]], 1.).unwrap();
        assert_eq!(m.take(5), [[0.2; 2], [0.; 2]]);
        assert!(m.add(i32::MAX as i64, &[[0.; 2]], 1.).is_err());
    }

    #[test]
    fn stereo_pcm_round_trip_preserves_samples_and_time() {
        let frames = [[0.5, -0.25], [0., 1.], [-0.5, 0.]];
        let sample = buffer(&format().unwrap(), 960, &frames).unwrap();
        assert_eq!(unsafe { sample.presentation_time_stamp() }, time(960));
        assert_eq!(decode(&sample).unwrap(), frames);
    }
}
