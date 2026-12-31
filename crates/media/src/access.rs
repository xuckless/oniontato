//! Asks the system whether a device may be used. Only macOS asks a person, about the microphone and the camera. It is
//! asked here, before libwebrtc or nokhwa open anything: libwebrtc's audio calls run on the one thread that all
//! signalling goes through, so a question left open inside one holds up the whole call.

use crate::DeviceKind;

/// Blocks until the person has answered. False: refused.
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
pub(crate) fn ask(kind: DeviceKind) -> bool {
    use block2::RcBlock;
    use objc2::runtime::Bool;
    use objc2::{class, msg_send};
    use objc2_foundation::ns_string;

    #[link(name = "AVFoundation", kind = "framework")]
    unsafe extern "C" {}

    // `AVMediaTypeAudio` and `AVMediaTypeVideo`.
    let media = match kind {
        DeviceKind::Microphone => ns_string!("soun"),
        DeviceKind::Camera => ns_string!("vide"),
        DeviceKind::Speaker | DeviceKind::Screen => return true,
    };
    let (answer, answered) = std::sync::mpsc::channel();
    let done = RcBlock::new(move |granted: Bool| {
        // Nobody waits any more once the call is over.
        let _ = answer.send(granted.as_bool());
    });
    // SAFETY: a class method of AVFoundation with these two arguments. It copies the block and calls it once, on a
    // queue of its own.
    unsafe {
        let () = msg_send![
            class!(AVCaptureDevice),
            requestAccessForMediaType: media,
            completionHandler: &*done
        ];
    }
    answered.recv().unwrap_or(false)
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn ask(_: DeviceKind) -> bool {
    true
}
