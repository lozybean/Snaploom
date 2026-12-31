//! AVCaptureAudioDataOutput supplies the default input on all supported Macs,
//! including macOS 14. Request 48 kHz float PCM so both sources can be mixed.
use super::{RATE, Sample, Track};
use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::{
    AnyThread, DefinedClass, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, Bool, ProtocolObject},
};
use objc2_av_foundation::*;
use objc2_avf_audio::*;
use objc2_core_audio_types::kAudioFormatLinearPCM;
use objc2_core_media::{CMClock, CMSampleBuffer, CMSyncConvertTime, CMTime};
use objc2_foundation::{
    NSBundle, NSDictionary, NSNumber, NSObject, NSObjectProtocol, NSString, ns_string,
};
use snaploom::Result;
use std::sync::mpsc::{self, Receiver, SyncSender};

pub fn authorize() -> Result<Receiver<bool>> {
    // Don't trigger TCC from a bare development executable without the
    // privacy usage string. macOS would terminate the process.
    if NSBundle::mainBundle()
        .objectForInfoDictionaryKey(ns_string!("NSMicrophoneUsageDescription"))
        .is_none()
    {
        return Err("录制麦克风请从 Snaploom.app 启动，或关闭麦克风后重试。".into());
    }
    let (tx, rx) = mpsc::channel();
    unsafe {
        let media = AVMediaTypeAudio.unwrap();
        match AVCaptureDevice::authorizationStatusForMediaType(media) {
            AVAuthorizationStatus::NotDetermined => {
                let callback = RcBlock::new(move |granted: Bool| {
                    let _ = tx.send(granted.as_bool());
                });
                AVCaptureDevice::requestAccessForMediaType_completionHandler(media, &callback);
            }
            status => {
                let _ = tx.send(status == AVAuthorizationStatus::Authorized);
            }
        }
    }
    Ok(rx)
}

define_class!(
    #[unsafe(super = NSObject)]
    #[name = "SnaploomMicrophoneOutput"]
    #[ivars = SyncSender<Sample>]
    struct Delegate;
    unsafe impl NSObjectProtocol for Delegate {}
    unsafe impl AVCaptureAudioDataOutputSampleBufferDelegate for Delegate {
        #[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
        unsafe fn capture(
            &self,
            _output: &AVCaptureOutput,
            sample: &CMSampleBuffer,
            _connection: &AVCaptureConnection,
        ) {
            Sample::offer(self.ivars(), Track::Mic, sample);
        }
    }
);

pub struct Microphone {
    session: Retained<AVCaptureSession>,
    _delegate: Retained<Delegate>,
}

impl Microphone {
    pub fn start(tx: SyncSender<Sample>) -> Result<Self> {
        unsafe {
            let device = AVCaptureDevice::defaultDeviceWithMediaType(AVMediaTypeAudio.unwrap())
                .ok_or("未找到麦克风，请连接输入设备或关闭麦克风。")?;
            let input = AVCaptureDeviceInput::deviceInputWithDevice_error(&device)
                .map_err(|e| e.localizedDescription().to_string())?;
            let session = AVCaptureSession::new();
            if !session.canAddInput(&input) {
                return Err("无法打开麦克风，请检查默认输入设备。".into());
            }
            session.addInput(&input);
            let audio = AVCaptureAudioDataOutput::new();
            let settings = NSDictionary::<NSString, AnyObject>::from_slices(
                &[
                    AVFormatIDKey.unwrap(),
                    AVSampleRateKey.unwrap(),
                    AVNumberOfChannelsKey.unwrap(),
                    AVLinearPCMBitDepthKey.unwrap(),
                    AVLinearPCMIsFloatKey.unwrap(),
                    AVLinearPCMIsBigEndianKey.unwrap(),
                    AVLinearPCMIsNonInterleaved.unwrap(),
                ],
                &[
                    &NSNumber::new_u32(kAudioFormatLinearPCM),
                    &NSNumber::new_i32(RATE),
                    &NSNumber::new_i32(1),
                    &NSNumber::new_i32(32),
                    &NSNumber::new_bool(true),
                    &NSNumber::new_bool(false),
                    &NSNumber::new_bool(false),
                ],
            );
            audio.setAudioSettings(Some(&settings));
            if !session.canAddOutput(&audio) {
                return Err("无法配置麦克风音频格式。".into());
            }
            session.addOutput(&audio);
            let delegate = Delegate::alloc().set_ivars(tx);
            let delegate: Retained<Delegate> = msg_send![super(delegate), init];
            let queue = DispatchQueue::new("local.snaploom.microphone", None);
            audio.setSampleBufferDelegate_queue(
                Some(ProtocolObject::from_ref(&*delegate)),
                Some(&queue),
            );
            session.startRunning();
            if !session.isRunning() {
                return Err("无法启动麦克风，请检查麦克风权限和输入设备。".into());
            }
            Ok(Self {
                session,
                _delegate: delegate,
            })
        }
    }

    pub fn host_time(&self, pts: CMTime, host: &CMClock) -> Result<CMTime> {
        unsafe {
            let clock = self.session.synchronizationClock().ok_or("麦克风已断开")?;
            Ok(CMSyncConvertTime(pts, &clock, host))
        }
    }
}

impl Drop for Microphone {
    fn drop(&mut self) {
        unsafe { self.session.stopRunning() }
    }
}
