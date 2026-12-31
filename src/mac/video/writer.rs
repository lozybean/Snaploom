//! All AVAssetWriter calls are serialized on the recording worker. No frames
//! are encoded on AppKit's thread or copied through the GIF RGB pipeline.
use super::{Options, RATE, audio, time};
use block2::RcBlock;
use objc2::{rc::Retained, runtime::AnyObject};
use objc2_av_foundation::*;
use objc2_avf_audio::*;
use objc2_core_audio_types::kAudioFormatMPEG4AAC;
use objc2_core_foundation::CFRetained;
use objc2_core_media::CMAudioFormatDescription;
use objc2_core_video::CVPixelBuffer;
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};
use snaploom::Result;
use std::{
    path::Path,
    sync::mpsc,
    time::{Duration, Instant},
};

type Settings = NSDictionary<NSString, AnyObject>;

struct Audio {
    input: Retained<AVAssetWriterInput>,
    format: CFRetained<CMAudioFormatDescription>,
    mixer: audio::Mixer,
}

pub struct Movie {
    writer: Retained<AVAssetWriter>,
    video: Retained<AVAssetWriterInput>,
    adaptor: Retained<AVAssetWriterInputPixelBufferAdaptor>,
    audio: Option<Audio>,
    last_frame: Option<CFRetained<CVPixelBuffer>>,
    last_pts: i64,
    interval: i64,
}

fn input(
    writer: &AVAssetWriter,
    media: &AVMediaType,
    settings: &Settings,
) -> Result<Retained<AVAssetWriterInput>> {
    unsafe {
        if !writer.canApplyOutputSettings_forMediaType(Some(settings), media) {
            return Err("不支持当前录屏参数，请调低分辨率或帧率。".into());
        }
        let input =
            AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings(media, Some(settings));
        input.setExpectsMediaDataInRealTime(true);
        if !writer.canAddInput(&input) {
            return Err("无法添加 MP4 媒体轨道。".into());
        }
        writer.addInput(&input);
        Ok(input)
    }
}

fn failure(writer: &AVAssetWriter) -> String {
    let detail = unsafe { writer.error() }
        .map(|e| e.localizedDescription().to_string())
        .unwrap_or_else(|| "请检查可用磁盘空间，或调低录屏分辨率。".into());
    format!("MP4 编码失败。{detail}")
}

impl Movie {
    pub fn new(path: &Path, (w, h): (usize, usize), options: Options) -> Result<Self> {
        let url = NSURL::from_file_path(path).ok_or("无效的录屏路径")?;
        let fps = options.fps;
        let bitrate = (w * h * fps as usize / 7).clamp(600_000, 80_000_000);
        // All keys and values below are AVFoundation's typed video/audio
        // settings. H.264 and AAC are both supported in an MPEG-4 container.
        unsafe {
            let writer =
                AVAssetWriter::assetWriterWithURL_fileType_error(&url, AVFileTypeMPEG4.unwrap())
                    .map_err(|e| e.localizedDescription().to_string())?;
            let compression = Settings::from_slices(
                &[
                    AVVideoAverageBitRateKey.unwrap(),
                    AVVideoExpectedSourceFrameRateKey.unwrap(),
                    AVVideoMaxKeyFrameIntervalKey.unwrap(),
                    AVVideoAllowFrameReorderingKey.unwrap(),
                ],
                &[
                    &NSNumber::new_usize(bitrate),
                    &NSNumber::new_i32(fps),
                    &NSNumber::new_i32(2 * fps),
                    &NSNumber::new_bool(false),
                ],
            );
            let settings = Settings::from_slices(
                &[
                    AVVideoCodecKey.unwrap(),
                    AVVideoWidthKey.unwrap(),
                    AVVideoHeightKey.unwrap(),
                    AVVideoCompressionPropertiesKey.unwrap(),
                ],
                &[
                    AVVideoCodecTypeH264.unwrap(),
                    &NSNumber::new_usize(w),
                    &NSNumber::new_usize(h),
                    &compression,
                ],
            );
            let video = input(&writer, AVMediaTypeVideo.unwrap(), &settings)?;
            video.setMediaTimeScale(RATE);
            let adaptor = AVAssetWriterInputPixelBufferAdaptor::assetWriterInputPixelBufferAdaptorWithAssetWriterInput_sourcePixelBufferAttributes(&video, None);
            let audio = if options.system_audio || options.microphone {
                let settings = Settings::from_slices(
                    &[
                        AVFormatIDKey.unwrap(),
                        AVSampleRateKey.unwrap(),
                        AVNumberOfChannelsKey.unwrap(),
                        AVEncoderBitRateKey.unwrap(),
                    ],
                    &[
                        &NSNumber::new_u32(kAudioFormatMPEG4AAC),
                        &NSNumber::new_i32(RATE),
                        &NSNumber::new_i32(2),
                        &NSNumber::new_i32(160_000),
                    ],
                );
                Some(Audio {
                    input: input(&writer, AVMediaTypeAudio.unwrap(), &settings)?,
                    format: audio::format()?,
                    mixer: audio::Mixer::default(),
                })
            } else {
                None
            };
            if !writer.startWriting() {
                return Err(failure(&writer));
            }
            writer.startSessionAtSourceTime(time(0));
            Ok(Self {
                writer,
                video,
                adaptor,
                audio,
                last_frame: None,
                last_pts: -1,
                interval: i64::from(RATE / fps),
            })
        }
    }

    pub fn has_frame(&self) -> bool {
        self.last_frame.is_some()
    }

    pub fn push(&mut self, frame: CFRetained<CVPixelBuffer>, pts: i64) -> Result<()> {
        if pts <= self.last_pts {
            return Ok(());
        }
        unsafe {
            if self.writer.status() != AVAssetWriterStatus::Writing {
                return Err(failure(&self.writer));
            }
            // Drop a late frame under backpressure. Keep the true timestamps
            // of subsequent frames so the movie never speeds up.
            if !self.video.isReadyForMoreMediaData() {
                return Ok(());
            }
            if !self
                .adaptor
                .appendPixelBuffer_withPresentationTime(&frame, time(pts))
            {
                return Err(failure(&self.writer));
            }
        }
        self.last_frame = Some(frame);
        self.last_pts = pts;
        Ok(())
    }

    pub fn mix(&mut self, pts: i64, data: &[audio::Stereo], gain: f32) -> Result<()> {
        if let Some(audio) = &mut self.audio {
            audio.mixer.add(pts, data, gain)?;
        }
        Ok(())
    }

    // Static desktops can produce no new frames. Keep the movie clock
    // advancing, and leave time for both audio sources before mixing.
    pub fn advance(&mut self, now: i64, cut: bool) -> Result<()> {
        if unsafe { self.writer.status() } != AVAssetWriterStatus::Writing {
            return Err(failure(&self.writer));
        }
        let lag = i64::from(RATE) / 5;
        let until = if cut { now } else { now - lag };
        if let Some(frame) = &self.last_frame
            && until - self.last_pts
                >= if cut {
                    2 * self.interval
                } else {
                    i64::from(RATE) / 2
                }
        {
            self.push(frame.clone(), until - self.interval)?;
        }
        if let Some(audio) = &mut self.audio {
            let deadline = Instant::now() + Duration::from_secs(3);
            let batch = if cut { 1 } else { audio::CHUNK as i64 };
            while audio.mixer.written + batch <= until {
                if !unsafe { audio.input.isReadyForMoreMediaData() } {
                    if !cut {
                        break;
                    }
                    if Instant::now() >= deadline
                        || unsafe { self.writer.status() } != AVAssetWriterStatus::Writing
                    {
                        return Err(failure(&self.writer));
                    }
                    std::thread::sleep(Duration::from_millis(2));
                    continue;
                }
                let pts = audio.mixer.written;
                let data = audio.mixer.take(until);
                let sample = audio::buffer(&audio.format, pts, &data)?;
                if !unsafe { audio.input.appendSampleBuffer(&sample) } {
                    return Err(failure(&self.writer));
                }
            }
            if cut {
                audio.mixer.cut();
            }
        }
        Ok(())
    }

    pub fn finish(mut self, end: i64) -> Result<()> {
        if !self.has_frame() {
            return Err("还未采集到录屏画面。".into());
        }
        let end = end.max(self.last_pts + 1).max(self.interval);
        self.advance(end, true)?;
        let (tx, rx) = mpsc::channel();
        let done = RcBlock::new(move || {
            let _ = tx.send(());
        });
        unsafe {
            self.writer.endSessionAtSourceTime(time(end));
            self.writer.finishWritingWithCompletionHandler(&done);
        }
        rx.recv_timeout(Duration::from_secs(60))
            .map_err(|_| "等待 MP4 写入完成超时")?;
        if unsafe { self.writer.status() } != AVAssetWriterStatus::Completed {
            return Err(failure(&self.writer));
        }
        Ok(())
    }
}

impl Drop for Movie {
    fn drop(&mut self) {
        unsafe {
            if self.writer.status() == AVAssetWriterStatus::Writing {
                self.writer.cancelWriting();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mac::video::Resolution;
    use objc2::rc::autoreleasepool;
    use objc2_core_video::*;
    use std::{
        fs,
        ptr::{self, NonNull},
    };

    fn frame() -> CFRetained<CVPixelBuffer> {
        unsafe {
            let mut raw = ptr::null_mut();
            assert_eq!(
                CVPixelBufferCreate(
                    None,
                    320,
                    180,
                    kCVPixelFormatType_32BGRA,
                    None,
                    NonNull::from(&mut raw)
                ),
                0
            );
            let pixels = CFRetained::from_raw(NonNull::new(raw).unwrap());
            let flags = CVPixelBufferLockFlags::empty();
            assert_eq!(CVPixelBufferLockBaseAddress(&pixels, flags), 0);
            CVPixelBufferGetBaseAddress(&pixels)
                .write_bytes(0x88, CVPixelBufferGetBytesPerRow(&pixels) * 180);
            assert_eq!(CVPixelBufferUnlockBaseAddress(&pixels, flags), 0);
            pixels
        }
    }

    // Synchronous metadata reads are confined to the test's worker thread.
    #[allow(deprecated)]
    #[test]
    fn actual_mp4_has_expected_tracks_and_duration_with_static_tail() {
        autoreleasepool(|_| {
            for sound in [true, false] {
                let options = Options {
                    resolution: Resolution::FullHd,
                    fps: 60,
                    system_audio: sound,
                    microphone: false,
                    cursor: false,
                };
                let stamp = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
                let path = std::env::temp_dir().join(format!(".snaploom-{stamp}.part.mp4"));
                let mut writer = Movie::new(&path, (320, 180), options).unwrap();
                assert!(path.exists());
                let image = frame();
                for i in 0..30 {
                    let pts = i * 800;
                    writer.push(image.clone(), pts).unwrap();
                    let mut pulse = [[0.; 2]; 800];
                    pulse[0] = [0.8, -0.4];
                    writer.mix(pts, &pulse, 1.).unwrap();
                    writer.advance(pts, false).unwrap();
                    std::thread::sleep(Duration::from_millis(4));
                }
                writer.advance(24_000, true).unwrap();
                writer.push(image, 24_000).unwrap();
                writer.advance(48_000, false).unwrap();
                writer.finish(72_000).unwrap();
                let bytes = fs::read(&path).unwrap();
                assert!(bytes.windows(4).any(|s| s == b"avc1"));
                assert_eq!(bytes.windows(4).any(|s| s == b"mp4a"), sound);
                unsafe {
                    let asset = AVAsset::assetWithURL(&NSURL::from_file_path(&path).unwrap());
                    let video = asset.tracksWithMediaType(AVMediaTypeVideo.unwrap());
                    let audio = asset.tracksWithMediaType(AVMediaTypeAudio.unwrap());
                    assert_eq!(video.count(), 1);
                    assert_eq!(audio.count(), usize::from(sound));
                    for track in video.iter().chain(audio.iter()) {
                        let duration = track.timeRange().duration.seconds();
                        assert!((duration - 1.5).abs() < 0.05, "track lasted {duration}s");
                        assert!(track.isDecodable());
                    }
                    if let Some(track) = audio.firstObject() {
                        // Ask the decoder for the planar layout used by
                        // ScreenCaptureKit and check the pulses survived AAC.
                        let settings = Settings::from_slices(
                            &[
                                AVFormatIDKey.unwrap(),
                                AVLinearPCMBitDepthKey.unwrap(),
                                AVLinearPCMIsFloatKey.unwrap(),
                                AVLinearPCMIsBigEndianKey.unwrap(),
                                AVLinearPCMIsNonInterleaved.unwrap(),
                            ],
                            &[
                                &NSNumber::new_u32(objc2_core_audio_types::kAudioFormatLinearPCM),
                                &NSNumber::new_i32(32),
                                &NSNumber::new_bool(true),
                                &NSNumber::new_bool(false),
                                &NSNumber::new_bool(true),
                            ],
                        );
                        let reader = AVAssetReader::assetReaderWithAsset_error(&asset).unwrap();
                        let out = AVAssetReaderTrackOutput::assetReaderTrackOutputWithTrack_outputSettings(&track, Some(&settings));
                        reader.addOutput(&out);
                        assert!(reader.startReading());
                        let mut decoded = Vec::new();
                        while let Some(sample) = out.copyNextSampleBuffer() {
                            decoded.extend(audio::decode(&sample).unwrap());
                        }
                        assert!(decoded.len() >= 70_000);
                        assert!(
                            decoded[..24_000]
                                .iter()
                                .any(|[l, r]| l.abs() > 0.1 && r.abs() > 0.05)
                        );
                        assert!(
                            decoded[30_000..]
                                .iter()
                                .all(|[l, r]| l.abs() + r.abs() < 0.01)
                        );
                    }
                }
                fs::remove_file(path).unwrap();
            }
        });
    }
}
