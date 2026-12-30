//! ScreenCaptureKit stays off the UI thread. Screen frames cross the boundary
//! as owned RGB buffers. Slow consumers cannot build up an unbounded queue.
use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::{
    AnyThread, DefinedClass, define_class, msg_send, rc::Retained, runtime::ProtocolObject,
};
use objc2_core_graphics::kCGColorSpaceSRGB;
use objc2_core_media::{CMSampleBuffer, CMTime};
use objc2_core_video::*;
use objc2_foundation::{
    NSArray, NSDictionary, NSError, NSNumber, NSObject, NSObjectProtocol, NSRect, NSString,
};
use objc2_screen_capture_kit::*;
use snaploom::{Image, Result};
use std::{
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, SyncSender},
    },
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
pub struct Region {
    pub display: u32,
    // ScreenCaptureKit's sourceRect is in points from the display's top left.
    pub rect: NSRect,
    pub scale: f64,
}

// Transfer one freshly initialized filter from the asynchronous completion
// to the capture worker. No other thread reads or mutates this filter.
struct Filter(Retained<SCContentFilter>);
unsafe impl Send for Filter {}

fn filter(display: u32, live: bool) -> Result<Filter> {
    let (tx, rx) = mpsc::channel();
    let callback = RcBlock::new(
        move |content: *mut SCShareableContent, error: *mut NSError| {
            // SAFETY: completion arguments are valid for this invocation. NSArray
            // retains its members, and the filter retains its selected content.
            let result = unsafe {
                if let Some(content) = content.as_ref() {
                    let chosen = content.displays().iter().find(|d| d.displayID() == display);
                    match chosen {
                        Some(d) if live => {
                            let apps: Vec<_> = content
                                .applications()
                                .iter()
                                .filter(|a| a.processID() == std::process::id() as i32)
                                .collect();
                            let excluded = NSArray::from_retained_slice(&apps);
                            let filter = SCContentFilter::initWithDisplay_excludingApplications_exceptingWindows(
                                SCContentFilter::alloc(), &d, &excluded, &NSArray::new());
                            Ok(Filter(filter))
                        }
                        Some(d) => Ok(Filter(SCContentFilter::initWithDisplay_excludingWindows(
                            SCContentFilter::alloc(),
                            &d,
                            &NSArray::new(),
                        ))),
                        None => Err("找不到选定的显示器".to_string()),
                    }
                } else {
                    Err(description(error))
                }
            };
            let _ = tx.send(result);
        },
    );
    unsafe { SCShareableContent::getShareableContentWithCompletionHandler(&callback) };
    rx.recv_timeout(Duration::from_secs(12))
        .map_err(|_| "读取屏幕信息超时".to_string())?
}

fn configuration(area: Region, gif: bool) -> Retained<SCStreamConfiguration> {
    let size = area.rect.size;
    let factor = if gif {
        area.scale.min(1280. / size.width.max(size.height))
    } else {
        area.scale
    };
    unsafe {
        let c = SCStreamConfiguration::new();
        c.setSourceRect(area.rect);
        c.setWidth((size.width * factor).round().max(1.) as usize);
        c.setHeight((size.height * factor).round().max(1.) as usize);
        c.setPixelFormat(kCVPixelFormatType_32BGRA);
        c.setColorSpaceName(kCGColorSpaceSRGB);
        c.setShowsCursor(gif);
        c.setCapturesAudio(false);
        c.setQueueDepth(3);
        // Only an active scroll needs the shorter interval. Idle samples are
        // discarded before pixel conversion; the live queue is still one frame.
        c.setMinimumFrameInterval(CMTime::new(1, if gif { 10 } else { 24 }));
        c
    }
}

fn description(error: *mut NSError) -> String {
    unsafe { error.as_ref() }
        .map(|e| e.localizedDescription().to_string())
        .unwrap_or_else(|| "屏幕采集失败，请检查录屏权限".into())
}

// A stream can deliver idle or suspended samples with no updated image.
// The attachment array contains CFDictionary objects bridged to NSDictionary.
fn usable(sample: &CMSampleBuffer) -> bool {
    unsafe {
        let Some(array) = sample.sample_attachments_array(false) else {
            return true;
        };
        if array.count() == 0 {
            return true;
        }
        let ptr = array
            .value_at_index(0)
            .cast::<NSDictionary<NSString, objc2::runtime::AnyObject>>();
        let Some(info) = ptr.as_ref() else {
            return true;
        };
        let Some(status) = info.objectForKey(SCStreamFrameInfoStatus) else {
            return true;
        };
        status.downcast_ref::<NSNumber>().is_none_or(|value| {
            matches!(
                SCFrameStatus(value.integerValue()),
                SCFrameStatus::Complete | SCFrameStatus::Started
            )
        })
    }
}

fn pixels(sample: &CMSampleBuffer) -> Result<Option<Image>> {
    // SAFETY: the pixel buffer is retained and locked while its rows are
    // copied. SCStream may also deliver idle samples without an image.
    unsafe {
        if !sample.is_valid() || !sample.data_is_ready() {
            return Ok(None);
        }
        let Some(buf) = sample.image_buffer() else {
            return Ok(None);
        };
        if CVPixelBufferGetPixelFormatType(&buf) != kCVPixelFormatType_32BGRA {
            return Err("屏幕像素格式不受支持".into());
        }
        let flags = CVPixelBufferLockFlags::ReadOnly;
        if CVPixelBufferLockBaseAddress(&buf, flags) != 0 {
            return Err("无法读取屏幕像素".into());
        }
        let base = CVPixelBufferGetBaseAddress(&buf);
        let stride = CVPixelBufferGetBytesPerRow(&buf);
        let (w, h) = (CVPixelBufferGetWidth(&buf), CVPixelBufferGetHeight(&buf));
        let result = if base.is_null() || stride.saturating_mul(h) > CVPixelBufferGetDataSize(&buf)
        {
            Err("屏幕缓冲区无效".into())
        } else {
            Image::from_bgra(
                w,
                h,
                stride,
                std::slice::from_raw_parts(base.cast(), stride * h),
            )
            .map(Some)
        };
        CVPixelBufferUnlockBaseAddress(&buf, flags);
        result
    }
}

pub fn still(area: Region) -> Result<Image> {
    let filter = filter(area.display, false)?;
    let config = configuration(area, false);
    let (tx, rx) = mpsc::channel();
    let done = RcBlock::new(move |sample: *mut CMSampleBuffer, error: *mut NSError| {
        let result = match unsafe { sample.as_ref() } {
            Some(sample) => pixels(sample).and_then(|f| f.ok_or_else(|| "未能获取屏幕画面".into())),
            None => Err(description(error)),
        };
        let _ = tx.send(result);
    });
    unsafe {
        SCScreenshotManager::captureSampleBufferWithFilter_configuration_completionHandler(
            &filter.0,
            &config,
            Some(&done),
        )
    };
    rx.recv_timeout(Duration::from_secs(8))
        .map_err(|_| "获取屏幕画面超时".to_string())?
}

struct OutputState {
    tx: SyncSender<(Image, Instant)>,
    error: Arc<Mutex<Option<String>>>,
}

define_class!(
    #[unsafe(super = NSObject)]
    #[name = "SnaploomStreamOutput"]
    #[ivars = OutputState]
    struct Output;
    unsafe impl NSObjectProtocol for Output {}
    unsafe impl SCStreamOutput for Output {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        unsafe fn frame(
            &self,
            _stream: &SCStream,
            sample: &CMSampleBuffer,
            _kind: SCStreamOutputType,
        ) {
            if !usable(sample) {
                return;
            }
            let at = Instant::now();
            match pixels(sample) {
                Ok(Some(image)) => {
                    let _ = self.ivars().tx.try_send((image, at));
                }
                Ok(None) => {}
                Err(e) => *self.ivars().error.lock().unwrap() = Some(e),
            }
        }
    }
    unsafe impl SCStreamDelegate for Output {
        #[unsafe(method(stream:didStopWithError:))]
        unsafe fn stopped(&self, _stream: &SCStream, error: &NSError) {
            *self.ivars().error.lock().unwrap() = Some(error.localizedDescription().to_string());
        }
    }
);

pub struct Live {
    stream: Retained<SCStream>,
    _output: Retained<Output>,
    error: Arc<Mutex<Option<String>>>,
    pub frames: Receiver<(Image, Instant)>,
}

impl Live {
    pub fn start(area: Region, gif: bool) -> Result<Self> {
        let filter = filter(area.display, true)?;
        let config = configuration(area, gif);
        let (tx, frames) = mpsc::sync_channel(1);
        let error = Arc::new(Mutex::new(None));
        let output = Output::alloc().set_ivars(OutputState {
            tx,
            error: error.clone(),
        });
        // The stream retains the serial sample queue, and Live keeps its
        // delegate alive until stop. All callbacks use synchronized state.
        unsafe {
            let output: Retained<Output> = msg_send![super(output), init];
            let stream = SCStream::initWithFilter_configuration_delegate(
                SCStream::alloc(),
                &filter.0,
                &config,
                Some(ProtocolObject::from_ref(&*output)),
            );
            let queue = DispatchQueue::new("local.snaploom.samples", None);
            stream
                .addStreamOutput_type_sampleHandlerQueue_error(
                    ProtocolObject::from_ref(&*output),
                    SCStreamOutputType::Screen,
                    Some(&queue),
                )
                .map_err(|e| e.localizedDescription().to_string())?;
            let errors = error.clone();
            let done = RcBlock::new(move |e: *mut NSError| {
                if !e.is_null() {
                    *errors.lock().unwrap() = Some(description(e))
                }
            });
            stream.startCaptureWithCompletionHandler(Some(&done));
            Ok(Self {
                stream,
                _output: output,
                error,
                frames,
            })
        }
    }
    pub fn check(&self) -> Result<()> {
        match self.error.lock().unwrap().take() {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        unsafe { self.stream.stopCaptureWithCompletionHandler(None) }
    }
}
