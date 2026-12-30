//! QR and text recognition share a serial queue and the selection's lifetime.
//! A cancelled selection cannot overwrite the clipboard or show a late result.
use super::*;
use crate::mac::{clipboard, dismiss, done};
use dispatch2::{DispatchQueue, DispatchRetained};
use objc2::rc::autoreleasepool;
use objc2_core_graphics::CGImage;
use objc2_vision::{
    VNImageRequestHandler, VNRecognizeTextRequest, VNRequest, VNRequestTextRecognitionLevel,
};
use snaploom::{
    ocr::{Fragment, reading_order},
    qr::scan_region,
};
use std::sync::{OnceLock, Weak};

pub(super) struct Input {
    image: Arc<Image>,
    region: [usize; 4],
}
enum Output {
    Text(String),
    Codes(Vec<String>),
}

pub(super) fn start(selection: &mut Selection, tool: Tool, image: Arc<Image>, region: [usize; 4]) {
    static QUEUE: OnceLock<DispatchRetained<DispatchQueue>> = OnceLock::new();
    let queue = QUEUE.get_or_init(|| DispatchQueue::new("local.snaploom.recognize", None));
    let input = Arc::new(Input { image, region });
    let job = Arc::downgrade(&input);
    selection.scanning = Some(input);
    selection.notice = Some(if tool == Tool::Ocr {
        "正在识别文字…"
    } else {
        "正在识别二维码…"
    });
    queue.exec_async(move || {
        let Some(input) = job.upgrade() else { return };
        let result = if tool == Tool::Ocr {
            autoreleasepool(|_| recognize_text(&input)).map(Output::Text)
        } else {
            Ok(Output::Codes(scan_region(&input.image, input.region)))
        };
        drop(input);
        DispatchQueue::main().exec_async(move || complete(job, result));
    });
}

fn complete(job: Weak<Input>, result: Result<Output>) {
    let panel = STATE.with_borrow(|s| s.overlay.clone());
    let Some(view) = panel.and_then(|p| p.contentView()) else {
        return;
    };
    let Some(canvas) = view.downcast_ref::<Canvas>() else {
        return;
    };
    let screen = {
        let mut selection = canvas.ivars().borrow_mut();
        if !selection
            .scanning
            .as_ref()
            .is_some_and(|i| Weak::ptr_eq(&Arc::downgrade(i), &job))
        {
            return;
        }
        selection.scanning = None;
        selection.notice = match &result {
            Ok(Output::Text(t)) if t.is_empty() => Some("未识别到文字，请调整选区后重试"),
            Ok(Output::Codes(codes)) if codes.is_empty() => {
                Some("未识别到二维码，请框选完整二维码后重试")
            }
            Err(_) => Some("文字识别失败，请重新框选后重试"),
            _ => None,
        };
        if selection.notice.is_some() {
            canvas.setNeedsDisplay(true);
            return;
        }
        selection.screen
    };
    drop(view);
    dismiss();
    match result {
        Ok(Output::Text(text)) => {
            let copied = clipboard::copy_text(&text);
            if copied.is_ok() {
                receipt::copied_text(screen);
            }
            done(copied);
        }
        Ok(Output::Codes(codes)) => done(qr::present(&codes)),
        Err(_) => unreachable!(),
    }
}

fn recognize_text(input: &Input) -> Result<String> {
    let [x, y, w, h] = input.region;
    let image = &input.image;
    if w == 0 || h == 0 || x >= image.width || y >= image.height {
        return Ok(String::new());
    }
    // CGImage cropping uses the same top-left physical pixels as PNG export.
    // Vision receives only the cropped image, without the toolbars or handles.
    let source = cg_image(image.clone())?;
    let crop =
        CGImage::with_image_in_rect(Some(&source), rect(x as f64, y as f64, w as f64, h as f64))
            .ok_or("无法读取选区")?;
    let request = VNRecognizeTextRequest::new();
    request.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
    request.setAutomaticallyDetectsLanguage(true);
    request.setMinimumTextHeight((8.0 / h as f32).min(0.03));
    // Prefer the user's likely languages only if the installed Vision revision supports them.
    if let Ok(supported) = unsafe { request.supportedRecognitionLanguagesAndReturnError() } {
        let languages: Vec<_> = [
            ns_string!("zh-Hans"),
            ns_string!("zh-Hant"),
            ns_string!("en-US"),
        ]
        .into_iter()
        .filter(|lang| supported.containsObject(lang))
        .collect();
        if !languages.is_empty() {
            request.setRecognitionLanguages(&NSArray::from_slice(&languages));
        }
    }
    let handler = unsafe {
        VNImageRequestHandler::initWithCGImage_options(
            VNImageRequestHandler::alloc(),
            &crop,
            &NSDictionary::new(),
        )
    };
    handler
        .performRequests_error(&NSArray::<VNRequest>::from_slice(&[&request]))
        .map_err(|error| error.localizedDescription().to_string())?;
    let mut parts = vec![];
    if let Some(results) = request.results() {
        for observation in results.iter() {
            if let Some(candidate) = observation.topCandidates(1).firstObject() {
                let bounds = unsafe { observation.boundingBox() };
                parts.push(Fragment {
                    text: candidate.string().to_string(),
                    left: bounds.origin.x,
                    center_y: bounds.mid().y,
                    height: bounds.size.height,
                });
            }
        }
    }
    Ok(reading_order(parts))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vision_only_reads_the_selected_rows() {
        let png = include_bytes!("../../../tests/fixtures/ocr.png");
        let mut reader = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .unwrap();
        let mut data = vec![0; reader.output_buffer_size().unwrap()];
        let frame = reader.next_frame(&mut data).unwrap();
        assert_eq!(frame.color_type, png::ColorType::Rgba);
        let image = Arc::new(Image {
            width: frame.width as usize,
            height: frame.height as usize,
            rgb: data
                .chunks_exact(4)
                .flat_map(|pixel| pixel[..3].iter().copied())
                .collect(),
        });
        let read = |y| {
            autoreleasepool(|_| {
                recognize_text(&Input {
                    image: image.clone(),
                    region: [0, y, image.width, image.height / 2],
                })
                .unwrap()
            })
        };
        assert_eq!(read(0).to_uppercase(), "HELLO WORLD");
        assert!(read(image.height / 2).is_empty());
    }
}
