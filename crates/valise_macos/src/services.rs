//! The commands of the app in the menu "Services" of the Finder.
//!
//! The key `NSServices` in `Info.plist` contains the names of the commands and of
//! their methods in this module.

use std::path::PathBuf;

use objc2::{
    AnyThread as _, ClassType as _, DefinedClass as _, MainThreadMarker, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, NSObject},
};
use objc2_app_kit::{NSApplication, NSPasteboard, NSPasteboardURLReadingFileURLsOnlyKey};
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString, NSURL};

/// A command in the menu "Services".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Service {
    /// Extracts the selected archives.
    Extract,
    /// Creates an archive with the selected files.
    Compress,
}

type Handler = Box<dyn Fn(Service, Vec<PathBuf>)>;

struct Ivars {
    handler: Handler,
}

define_class!(
    // SAFETY: `NSObject` has no requirements for its subclasses, and the class does not
    // implement `Drop`.
    #[unsafe(super = NSObject)]
    #[name = "ValiseServices"]
    #[ivars = Ivars]
    struct Provider;

    impl Provider {
        // SAFETY: macOS calls the method of a service with these arguments. The last one
        // points to an optional string.
        #[unsafe(method(extractFiles:userData:error:))]
        fn extract_files(
            &self,
            pasteboard: &NSPasteboard,
            _data: Option<&NSString>,
            _error: *mut *mut NSString,
        ) {
            self.perform(Service::Extract, pasteboard);
        }

        // SAFETY: The arguments are the same as those of the method above.
        #[unsafe(method(compressFiles:userData:error:))]
        fn compress_files(
            &self,
            pasteboard: &NSPasteboard,
            _data: Option<&NSString>,
            _error: *mut *mut NSString,
        ) {
            self.perform(Service::Compress, pasteboard);
        }
    }
);

impl Provider {
    fn new(handler: Handler) -> Retained<Self> {
        let this = Self::alloc().set_ivars(Ivars { handler });
        // SAFETY: `init` of `NSObject` has this signature.
        unsafe { msg_send![super(this), init] }
    }

    fn perform(&self, service: Service, pasteboard: &NSPasteboard) {
        let files = files(pasteboard);
        if !files.is_empty() {
            (self.ivars().handler)(service, files);
        }
    }
}

/// Performs the services of the app with a function. Call this once in the main
/// thread, after the start of the app.
pub fn provide_services(handler: impl Fn(Service, Vec<PathBuf>) + 'static) {
    let Some(main_thread) = MainThreadMarker::new() else {
        log::error!("Only the main thread can provide services");
        return;
    };
    let provider = Provider::new(Box::new(handler));
    // SAFETY: The object has the methods of all services in `Info.plist`.
    unsafe {
        NSApplication::sharedApplication(main_thread).setServicesProvider(Some(&provider));
    }
    // macOS uses the object until the end of the app.
    std::mem::forget(provider);
}

/// Returns the paths of the files on a pasteboard.
fn files(pasteboard: &NSPasteboard) -> Vec<PathBuf> {
    let classes = NSArray::from_slice(&[NSURL::class()]);
    let value: Retained<AnyObject> = NSNumber::new_bool(true).into();
    // SAFETY: The key is a constant of AppKit.
    let key = unsafe { NSPasteboardURLReadingFileURLsOnlyKey };
    let options = NSDictionary::from_retained_objects(&[key], &[value]);
    // SAFETY: `NSURL` can read a pasteboard, and the option accepts a Boolean number.
    let objects = unsafe { pasteboard.readObjectsForClasses_options(&classes, Some(&options)) };
    objects
        .iter()
        .flatten()
        .filter_map(|object| object.downcast::<NSURL>().ok())
        // The Finder can describe a file by its number instead of its path.
        .filter_map(|url| url.filePathURL()?.path())
        .map(|path| PathBuf::from(path.to_string()))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use objc2::runtime::ProtocolObject;

    use super::*;
    use crate::files::file_url;

    #[test]
    fn a_service_gets_the_files_of_the_pasteboard() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("旅行 1.zip");
        std::fs::write(&file, "").unwrap();
        let calls: Rc<RefCell<Vec<_>>> = Rc::default();
        let provider = Provider::new({
            let calls = calls.clone();
            Box::new(move |service, files| calls.borrow_mut().push((service, files)))
        });
        // Only this test knows the pasteboard. The user keeps the copied content.
        let pasteboard = NSPasteboard::pasteboardWithUniqueName();
        let error = std::ptr::null_mut::<*mut NSString>();
        let call = |provider: &Provider| {
            // SAFETY: The methods have these arguments.
            unsafe {
                let _: () = msg_send![
                    provider, extractFiles: &*pasteboard, userData: None::<&NSString>, error: error
                ];
                let _: () = msg_send![
                    provider, compressFiles: &*pasteboard, userData: None::<&NSString>, error: error
                ];
            }
        };
        call(&provider);
        assert!(calls.borrow().is_empty());
        pasteboard.clearContents();
        let url = ProtocolObject::from_retained(file_url(&file));
        assert!(pasteboard.writeObjects(&NSArray::from_retained_slice(&[url])));
        call(&provider);
        assert_eq!(
            *calls.borrow(),
            [
                (Service::Extract, vec![file.clone()]),
                (Service::Compress, vec![file])
            ]
        );
    }

    #[test]
    fn the_bundle_declares_the_services() {
        let declared = include_str!("../../../resources/Info.plist");
        for method in ["extractFiles", "compressFiles"] {
            assert!(declared.contains(&format!("<string>{method}</string>")));
        }
    }
}
