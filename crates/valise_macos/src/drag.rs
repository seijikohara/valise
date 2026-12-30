//! A drag of files that do not exist yet.
//!
//! The app promises files with a name and a type. The Finder asks for a file after
//! the user dropped it into a folder, and the app writes it then.

use std::{
    cell::Cell,
    path::{Path, PathBuf},
    ptr,
    sync::Arc,
};

use block2::{DynBlock, RcBlock};
use objc2::{
    AnyThread as _, DefinedClass as _, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject},
};
use objc2_app_kit::{
    NSApplication, NSDragOperation, NSDraggingContext, NSDraggingItem, NSDraggingSession,
    NSDraggingSource, NSEvent, NSEventModifierFlags, NSEventType, NSFilePromiseProvider,
    NSFilePromiseProviderDelegate, NSView, NSWorkspace,
};
use objc2_foundation::{
    NSArray, NSCocoaErrorDomain, NSDictionary, NSError, NSLocalizedDescriptionKey, NSPoint,
    NSProcessInfo, NSRect, NSSize, NSString, NSURL, NSUserCancelledError,
};
use objc2_uniform_type_identifiers::{UTType, UTTypeData, UTTypeFolder};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

/// The size of the icon below the pointer in points.
const ICON_SIZE: f64 = 32.;
/// The distance between two icons. More icons than [`VISIBLE_ICONS`] have the same
/// position.
const ICON_STEP: f64 = 4.;
const VISIBLE_ICONS: usize = 4;
/// The code of an error that the app describes itself.
const ERROR_CODE: isize = 1;

/// A file or a folder that the app creates after the drop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromisedFile {
    /// The name with the extension.
    pub name: String,
    /// Whether the item is a folder.
    pub is_folder: bool,
}

/// The function that creates a file. The arguments are the position of the file in
/// the list, its path, and the answer. The call can come from another thread.
type Write = Arc<dyn Fn(usize, PathBuf, Reply) + Send + Sync>;

/// The answer to the app that received the drop.
///
/// Without a call of [`Self::succeed`] or [`Self::fail`], the answer is that the user
/// canceled the operation.
#[derive(Debug)]
pub struct Reply {
    handler: Option<Handler>,
}

/// The function of AppKit that gets the result.
struct Handler(RcBlock<dyn Fn(*mut NSError)>);

// SAFETY: AppKit allows the call of this block in every thread. `Reply` calls it only
// once, and the reference count of a block is atomic.
unsafe impl Send for Handler {}

impl std::fmt::Debug for Handler {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Handler")
    }
}

impl Reply {
    fn new(handler: &DynBlock<dyn Fn(*mut NSError)>) -> Self {
        Self {
            handler: Some(Handler(handler.copy())),
        }
    }

    /// Reports that the file is complete.
    pub fn succeed(mut self) {
        if let Some(handler) = self.handler.take() {
            handler.0.call((ptr::null_mut(),));
        }
    }

    /// Reports an error with an explanation for the user.
    pub fn fail(mut self, reason: &str) {
        let text: Retained<AnyObject> = NSString::from_str(reason).into();
        // SAFETY: The key is a constant of Foundation.
        let key = unsafe { NSLocalizedDescriptionKey };
        let details = NSDictionary::from_retained_objects(&[key], &[text]);
        let domain = NSString::from_str(env!("CARGO_PKG_NAME"));
        // SAFETY: The description is a string.
        let error =
            unsafe { NSError::errorWithDomain_code_userInfo(&domain, ERROR_CODE, Some(&details)) };
        self.send(&error);
    }

    fn send(&mut self, error: &NSError) {
        if let Some(handler) = self.handler.take() {
            handler.0.call((ptr::from_ref(error).cast_mut(),));
        }
    }
}

impl Drop for Reply {
    fn drop(&mut self) {
        if self.handler.is_some() {
            // SAFETY: The domain is a constant of Foundation, and the error has no details.
            let error = unsafe {
                NSError::errorWithDomain_code_userInfo(
                    NSCocoaErrorDomain,
                    NSUserCancelledError,
                    None,
                )
            };
            self.send(&error);
        }
    }
}

struct PromiseIvars {
    position: usize,
    name: String,
    write: Write,
}

define_class!(
    // SAFETY: `NSObject` has no requirements for its subclasses, and the class does not
    // implement `Drop`.
    #[unsafe(super = NSObject)]
    #[name = "ValisePromise"]
    #[ivars = PromiseIvars]
    struct Promise;

    // SAFETY: The protocol has no requirements.
    unsafe impl NSObjectProtocol for Promise {}

    // SAFETY: The methods have the types of the protocol.
    unsafe impl NSFilePromiseProviderDelegate for Promise {
        #[unsafe(method_id(filePromiseProvider:fileNameForType:))]
        fn file_name(&self, _: &NSFilePromiseProvider, _: &NSString) -> Retained<NSString> {
            NSString::from_str(&self.ivars().name)
        }

        #[unsafe(method(filePromiseProvider:writePromiseToURL:completionHandler:))]
        fn write(
            &self,
            _: &NSFilePromiseProvider,
            url: &NSURL,
            handler: &DynBlock<dyn Fn(*mut NSError)>,
        ) {
            let reply = Reply::new(handler);
            if let Some(file) = url.path() {
                let ivars = self.ivars();
                (ivars.write)(ivars.position, PathBuf::from(file.to_string()), reply);
            }
        }
    }
);

define_class!(
    // SAFETY: `NSObject` has no requirements for its subclasses, and the class does not
    // implement `Drop`.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[name = "ValiseDragSource"]
    #[ivars = Cell<Option<Retained<DragSource>>>]
    struct DragSource;

    // SAFETY: The protocol has no requirements.
    unsafe impl NSObjectProtocol for DragSource {}

    // SAFETY: The methods have the types of the protocol.
    unsafe impl NSDraggingSource for DragSource {
        #[unsafe(method(draggingSession:sourceOperationMaskForDraggingContext:))]
        fn operations(&self, _: &NSDraggingSession, context: NSDraggingContext) -> NSDragOperation {
            match context {
                NSDraggingContext::OutsideApplication => NSDragOperation::Copy,
                // The app cannot receive its own promises.
                _ => NSDragOperation::None,
            }
        }

        #[unsafe(method(draggingSession:endedAtPoint:operation:))]
        fn ended(&self, _: &NSDraggingSession, _: NSPoint, _: NSDragOperation) {
            // The object is no longer necessary, but AppKit can still use it after this
            // call.
            if let Some(this) = self.ivars().take() {
                let _ = Retained::autorelease_ptr(this);
            }
        }
    }
);

impl Promise {
    fn new(position: usize, name: String, write: Write) -> Retained<Self> {
        let this = Self::alloc().set_ivars(PromiseIvars {
            position,
            name,
            write,
        });
        // SAFETY: `init` of `NSObject` has this signature.
        unsafe { msg_send![super(this), init] }
    }
}

impl DragSource {
    /// Creates the source. It keeps itself alive until the end of the drag.
    fn new(main_thread: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(main_thread).set_ivars(Cell::new(None));
        // SAFETY: `init` of `NSObject` has this signature.
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        this.ivars().set(Some(this.clone()));
        this
    }
}

/// Continues the drag of the user with promised files. Call this in the main thread,
/// while the user holds the left mouse button and moves the pointer.
///
/// Another app calls `write` for each file after the drop. Returns whether the drag
/// started.
pub fn drag_files(
    window: &impl HasWindowHandle,
    files: Vec<PromisedFile>,
    write: impl Fn(usize, PathBuf, Reply) + Send + Sync + 'static,
) -> bool {
    let handle = window.window_handle().ok().map(|handle| handle.as_raw());
    let (Some(main_thread), Some(RawWindowHandle::AppKit(handle))) =
        (MainThreadMarker::new(), handle)
    else {
        // A window of a test has no view of AppKit.
        return false;
    };
    // SAFETY: The handle contains a pointer to the view of an open window. This code runs
    // in the main thread, which owns the view.
    let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    let Some(event) = mouse_event(view, main_thread) else {
        return false;
    };
    let write: Write = Arc::new(write);
    let pointer = view.convertPoint_fromView(event.locationInWindow(), None);
    let items: Vec<_> = files
        .into_iter()
        .enumerate()
        .map(|(position, file)| dragging_item(position, file, write.clone(), pointer))
        .collect();
    if items.is_empty() {
        return false;
    }
    let source = DragSource::new(main_thread);
    view.beginDraggingSessionWithItems_event_source(
        &NSArray::from_retained_slice(&items),
        &event,
        ProtocolObject::from_ref(&*source),
    );
    true
}

/// Returns the event of the pointer. The framework can repeat the last event with a
/// timer, so the current event of the app can have another type.
fn mouse_event(view: &NSView, main_thread: MainThreadMarker) -> Option<Retained<NSEvent>> {
    let current = NSApplication::sharedApplication(main_thread).currentEvent();
    let is_drag = |event: &Retained<NSEvent>| event.r#type() == NSEventType::LeftMouseDragged;
    current.filter(is_drag).or_else(|| {
        let window = view.window()?;
        NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            NSEventType::LeftMouseDragged,
            window.mouseLocationOutsideOfEventStream(),
            NSEventModifierFlags::empty(),
            NSProcessInfo::processInfo().systemUptime(),
            window.windowNumber(),
            None,
            0,
            1,
            1.,
        )
    })
}

fn dragging_item(
    position: usize,
    file: PromisedFile,
    write: Write,
    pointer: NSPoint,
) -> Retained<NSDraggingItem> {
    let file_type = file_type(&file);
    let provider = provider(position, file, &file_type, write);
    let item = NSDraggingItem::initWithPasteboardWriter(
        NSDraggingItem::alloc(),
        ProtocolObject::from_ref(&*provider),
    );
    #[expect(clippy::cast_precision_loss, reason = "the number is small")]
    let offset = position.min(VISIBLE_ICONS) as f64 * ICON_STEP - ICON_SIZE / 2.;
    let frame = NSRect::new(
        NSPoint::new(pointer.x + offset, pointer.y + offset),
        NSSize::new(ICON_SIZE, ICON_SIZE),
    );
    let icon = NSWorkspace::sharedWorkspace().iconForContentType(&file_type);
    // SAFETY: An image is a valid content.
    unsafe { item.setDraggingFrame_contents(frame, Some(&icon)) };
    item
}

/// Returns the object that promises a file to other apps.
fn provider(
    position: usize,
    file: PromisedFile,
    file_type: &UTType,
    write: Write,
) -> Retained<NSFilePromiseProvider> {
    let promise = Promise::new(position, file.name, write);
    let provider = NSFilePromiseProvider::initWithFileType_delegate(
        NSFilePromiseProvider::alloc(),
        &file_type.identifier(),
        ProtocolObject::from_ref(&*promise),
    );
    // The provider does not hold its delegate.
    // SAFETY: The property accepts every object.
    unsafe { provider.setUserInfo(Some(&promise)) };
    provider
}

fn file_type(file: &PromisedFile) -> Retained<UTType> {
    // SAFETY: The constants of the framework exist on all supported versions of macOS.
    let (folder, data) = unsafe { (UTTypeFolder, UTTypeData) };
    if file.is_folder {
        return folder.into();
    }
    Path::new(&file.name)
        .extension()
        .and_then(|extension| extension.to_str())
        .and_then(|extension| UTType::typeWithFilenameExtension(&NSString::from_str(extension)))
        .unwrap_or_else(|| data.into())
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    /// Asks a promise for its file, as the Finder does. Returns the description of the
    /// error, or an empty text.
    fn receive(provider: &NSFilePromiseProvider, target: &Path) -> Arc<Mutex<Option<String>>> {
        let result = Arc::new(Mutex::new(None));
        let handler = RcBlock::new({
            let result = result.clone();
            move |error: *mut NSError| {
                // SAFETY: The reply sends no error, or a valid one.
                let error = unsafe { error.as_ref() };
                let text = error.map_or_else(String::new, |error| {
                    format!("{} {}", error.code(), error.localizedDescription())
                });
                assert!(result.lock().unwrap().replace(text).is_none());
            }
        });
        let delegate = provider.delegate().unwrap();
        delegate.filePromiseProvider_writePromiseToURL_completionHandler(
            provider,
            &crate::files::file_url(target),
            &handler,
        );
        result
    }

    fn promise(
        name: &str,
        write: impl Fn(usize, PathBuf, Reply) + Send + Sync + 'static,
    ) -> Retained<NSFilePromiseProvider> {
        let file = PromisedFile {
            name: name.to_owned(),
            is_folder: false,
        };
        let file_type = file_type(&file);
        provider(3, file, &file_type, Arc::new(write))
    }

    #[test]
    fn a_promise_writes_its_file_after_the_drop() {
        let folder = tempfile::tempdir().unwrap();
        let target = folder.path().join("旅程.txt");
        let provider = promise("旅程.txt", |position, path, reply| {
            // The answer can come from another thread.
            std::thread::spawn(move || {
                std::fs::write(path, position.to_string()).unwrap();
                reply.succeed();
            })
            .join()
            .unwrap();
        });
        assert_eq!(provider.fileType().to_string(), "public.plain-text");
        let result = receive(&provider, &target);
        assert_eq!(result.lock().unwrap().as_deref(), Some(""));
        assert_eq!(std::fs::read(target).unwrap(), b"3");
    }

    #[test]
    fn each_promise_gets_one_answer() {
        let failing = promise("a", |_, _, reply| reply.fail("The disk is full"));
        let result = receive(&failing, Path::new("/a"));
        assert_eq!(
            result.lock().unwrap().as_deref(),
            Some("1 The disk is full")
        );
        // A lost answer means that the user canceled the operation.
        let lost = promise("a", |_, _, _| {});
        let result = receive(&lost, Path::new("/a"));
        let text = result.lock().unwrap().clone().unwrap();
        assert!(
            text.starts_with(&NSUserCancelledError.to_string()),
            "{text}"
        );
    }

    #[test]
    fn a_folder_has_the_type_of_a_folder() {
        let file = |name: &str, is_folder| PromisedFile {
            name: name.to_owned(),
            is_folder,
        };
        let identifier = |file| file_type(&file).identifier().to_string();
        assert_eq!(identifier(file("Trip.txt", true)), "public.folder");
        assert_eq!(identifier(file("README", false)), "public.data");
    }
}
