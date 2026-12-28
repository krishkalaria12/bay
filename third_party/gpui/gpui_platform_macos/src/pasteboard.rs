use std::ffi::CStr;
use std::path::PathBuf;
use std::ptr;

use objc2::{
    AnyThread, MainThreadMarker, Message, class, msg_send, rc::Retained, runtime::AnyObject,
};
#[expect(
    deprecated,
    reason = "Preserve the existing file-copy pasteboard format"
)]
use objc2_app_kit::NSFilenamesPboardType;
use objc2_app_kit::{
    NSPasteboard, NSPasteboardNameFind, NSPasteboardTypeHTML, NSPasteboardTypePNG,
    NSPasteboardTypeRTF, NSPasteboardTypeRTFD, NSPasteboardTypeString, NSPasteboardTypeTIFF,
};
use objc2_foundation::{NSArray, NSAttributedString, NSData, NSString};
use smallvec::SmallVec;
use strum::IntoEnumIterator as _;

use gpui::{
    ClipboardEntry, ClipboardItem, ClipboardString, ExternalPaths, Image, ImageFormat, hash,
};

#[derive(Clone)]
pub struct Pasteboard {
    inner: Retained<NSPasteboard>,
    text_hash_type: Retained<NSString>,
    metadata_type: Retained<NSString>,
}

impl Pasteboard {
    pub fn general() -> Option<Self> {
        let pasteboard: Option<Retained<NSPasteboard>> =
            unsafe { msg_send![class!(NSPasteboard), generalPasteboard] };
        pasteboard.map(Self::new)
    }

    pub fn find() -> Option<Self> {
        let pasteboard: Option<Retained<NSPasteboard>> =
            unsafe { msg_send![class!(NSPasteboard), pasteboardWithName: NSPasteboardNameFind] };
        pasteboard.map(Self::new)
    }

    pub fn with_name(name: &str) -> Self {
        Self::new(NSPasteboard::pasteboardWithName(&NSString::from_str(name)))
    }

    fn new(inner: Retained<NSPasteboard>) -> Self {
        // These constructors return autoreleased objects, but a Pasteboard can
        // outlive the autorelease pool in which it was created.
        Self {
            inner,
            text_hash_type: NSString::from_str("zed-text-hash"),
            metadata_type: NSString::from_str("zed-metadata"),
        }
    }

    pub fn read(&self) -> Option<ClipboardItem> {
        unsafe {
            // Check for file paths first
            #[expect(
                deprecated,
                reason = "Preserve the existing file-copy pasteboard format"
            )]
            let filenames = self.inner.propertyListForType(NSFilenamesPboardType);
            if let Some(filenames) = filenames
                .as_ref()
                .and_then(|filenames| filenames.downcast_ref::<NSArray>())
            {
                let mut paths = SmallVec::new();
                for file in filenames {
                    if let Some(file) = file.downcast_ref::<NSString>() {
                        let path = file.UTF8String();
                        if path.is_null() {
                            continue;
                        }
                        let path = CStr::from_ptr(path).to_string_lossy().into_owned();
                        paths.push(PathBuf::from(path));
                    }
                }
                if !paths.is_empty() {
                    let mut entries = vec![ClipboardEntry::ExternalPaths(ExternalPaths(paths))];

                    // Also include the string representation so text editors can
                    // paste the path as text.
                    if let Some(string_item) = self.read_string_from_pasteboard() {
                        entries.push(string_item);
                    }

                    return Some(ClipboardItem { entries });
                }
            }

            // Next, check for a plain string.
            if let Some(string_entry) = self.read_string_from_pasteboard() {
                return Some(ClipboardItem {
                    entries: vec![string_entry],
                });
            }

            if let Some(string_entry) = self.read_plain_text_from_rich_text() {
                let mut entries = vec![string_entry];
                entries.extend(
                    ImageFormat::iter()
                        .find_map(|format| self.read_image(format))
                        .into_iter()
                        .flat_map(|item| item.entries),
                );
                return Some(ClipboardItem { entries });
            }

            // Finally, try the various supported image types.
            for format in ImageFormat::iter() {
                if let Some(item) = self.read_image(format) {
                    return Some(item);
                }
            }
        }

        None
    }

    fn read_image(&self, format: ImageFormat) -> Option<ClipboardItem> {
        let ut_type = UTType::from(format);

        let types = self.inner.types()?;
        if types.containsObject(ut_type.inner()) {
            self.data_for_type(ut_type.inner()).map(|bytes| {
                let id = hash(&bytes);

                ClipboardItem {
                    entries: vec![ClipboardEntry::Image(Image { format, bytes, id })],
                }
            })
        } else {
            None
        }
    }

    fn read_string_from_pasteboard(&self) -> Option<ClipboardEntry> {
        let pasteboard_types = self.inner.types()?;
        let string_type = NSString::from_str("public.utf8-plain-text");

        if !pasteboard_types.containsObject(&string_type) {
            return None;
        }

        let text_bytes = self.data_for_type(&string_type)?;

        let text = String::from_utf8_lossy(&text_bytes).to_string();
        let metadata = self
            .data_for_type(&self.text_hash_type)
            .and_then(|hash_bytes| {
                let hash_bytes = hash_bytes.as_slice().try_into().ok()?;
                let hash = u64::from_be_bytes(hash_bytes);
                let metadata = self.data_for_type(&self.metadata_type)?;

                if hash == ClipboardString::text_hash(&text) {
                    String::from_utf8(metadata).ok()
                } else {
                    None
                }
            });

        Some(ClipboardEntry::String(ClipboardString { text, metadata }))
    }

    /// Converts RTFD, RTF or HTML on the pasteboard to plain text, in that order of preference: the first that
    /// converts and has text, since one may hold only attachments, or data that can't be read.
    ///
    /// HTML goes through AppKit's WebKit-based importer, which must run on the main thread, can
    /// take a while and spins the run loop while it works. It is skipped off the main thread.
    fn read_plain_text_from_rich_text(&self) -> Option<ClipboardEntry> {
        let types = self.inner.types()?;
        let on_main_thread = MainThreadMarker::new().is_some();
        [RichText::Rtfd, RichText::Rtf, RichText::Html]
            .into_iter()
            .filter(|kind| on_main_thread || *kind != RichText::Html)
            .filter(|kind| types.containsObject(kind.pasteboard_type()))
            .find_map(|kind| {
                let data = self.inner.dataForType(kind.pasteboard_type())?;
                kind.plain_text(&data)
            })
            .map(|text| ClipboardEntry::String(ClipboardString::new(text)))
    }

    fn data_for_type(&self, kind: &NSString) -> Option<Vec<u8>> {
        self.inner.dataForType(kind).map(|data| data.to_vec())
    }

    pub fn write(&self, item: ClipboardItem) {
        match item.entries.as_slice() {
            [] => {
                // Writing an empty list of entries just clears the clipboard.
                self.inner.clearContents();
            }
            [ClipboardEntry::String(string)] => {
                self.write_plaintext(string);
            }
            [ClipboardEntry::Image(image)] => {
                self.write_image(image);
            }
            [ClipboardEntry::ExternalPaths(_)] => {}
            _ => {
                // Agus NB: We're currently only writing string entries to the clipboard when we have more than one.
                //
                // This was the existing behavior before I refactored the outer clipboard code:
                // https://github.com/zed-industries/zed/blob/65f7412a0265552b06ce122655369d6cc7381dd6/crates/gpui/src/platform/mac/platform.rs#L1060-L1110
                //
                // Note how `any_images` is always `false`. We should fix that, but that's orthogonal to the refactor.

                let mut combined = ClipboardString {
                    text: String::new(),
                    metadata: None,
                };

                for entry in item.entries {
                    match entry {
                        ClipboardEntry::String(text) => {
                            combined.text.push_str(&text.text());
                            if combined.metadata.is_none() {
                                combined.metadata = text.metadata;
                            }
                        }
                        _ => {}
                    }
                }

                self.write_plaintext(&combined);
            }
        }
    }

    fn write_plaintext(&self, string: &ClipboardString) {
        unsafe {
            self.inner.clearContents();

            let text_bytes = NSData::with_bytes(string.text.as_bytes());
            self.inner
                .setData_forType(Some(&text_bytes), NSPasteboardTypeString);

            if let Some(metadata) = string.metadata.as_ref() {
                let hash_bytes = ClipboardString::text_hash(&string.text).to_be_bytes();
                let hash_bytes = NSData::with_bytes(&hash_bytes);
                self.inner
                    .setData_forType(Some(&hash_bytes), &self.text_hash_type);

                let metadata_bytes = NSData::with_bytes(metadata.as_bytes());
                self.inner
                    .setData_forType(Some(&metadata_bytes), &self.metadata_type);
            }
        }
    }

    fn write_image(&self, image: &Image) {
        self.inner.clearContents();

        let bytes = NSData::with_bytes(&image.bytes);

        self.inner
            .setData_forType(Some(&bytes), UTType::from(image.format).inner());
    }
}

const ATTACHMENT_CHARACTER: char = '\u{fffc}';

#[derive(Clone, Copy, PartialEq)]
enum RichText {
    Rtfd,
    Rtf,
    Html,
}

impl RichText {
    fn pasteboard_type(self) -> &'static NSString {
        unsafe {
            match self {
                Self::Rtfd => NSPasteboardTypeRTFD,
                Self::Rtf => NSPasteboardTypeRTF,
                Self::Html => NSPasteboardTypeHTML,
            }
        }
    }

    fn plain_text(self, data: &NSData) -> Option<String> {
        let attributed: Option<Retained<NSAttributedString>> = unsafe {
            let no_attributes = ptr::null_mut::<*mut AnyObject>();
            match self {
                Self::Rtfd => msg_send![
                    NSAttributedString::alloc(),
                    initWithRTFD: data,
                    documentAttributes: no_attributes
                ],
                Self::Rtf => msg_send![
                    NSAttributedString::alloc(),
                    initWithRTF: data,
                    documentAttributes: no_attributes
                ],
                Self::Html => msg_send![
                    NSAttributedString::alloc(),
                    initWithHTML: data,
                    documentAttributes: no_attributes
                ],
            }
        };
        let text: String = attributed?
            .string()
            .to_string()
            .chars()
            .filter(|character| *character != ATTACHMENT_CHARACTER)
            .collect();
        (!text.is_empty()).then_some(text)
    }
}

impl From<ImageFormat> for UTType {
    fn from(value: ImageFormat) -> Self {
        match value {
            ImageFormat::Png => Self::png(),
            ImageFormat::Jpeg => Self::jpeg(),
            ImageFormat::Tiff => Self::tiff(),
            ImageFormat::Webp => Self::webp(),
            ImageFormat::Gif => Self::gif(),
            ImageFormat::Bmp => Self::bmp(),
            ImageFormat::Svg => Self::svg(),
            ImageFormat::Ico => Self::ico(),
            ImageFormat::Pnm => Self::pnm(),
        }
    }
}

// See https://developer.apple.com/documentation/uniformtypeidentifiers/uttype-swift.struct/
pub struct UTType(Retained<NSString>);

impl UTType {
    pub fn png() -> Self {
        // https://developer.apple.com/documentation/uniformtypeidentifiers/uttype-swift.struct/png
        Self(unsafe { NSPasteboardTypePNG }.retain()) // This is a rare case where there's a built-in NSPasteboardType
    }

    pub fn jpeg() -> Self {
        // https://developer.apple.com/documentation/uniformtypeidentifiers/uttype-swift.struct/jpeg
        Self(NSString::from_str("public.jpeg"))
    }

    pub fn gif() -> Self {
        // https://developer.apple.com/documentation/uniformtypeidentifiers/uttype-swift.struct/gif
        Self(NSString::from_str("com.compuserve.gif"))
    }

    pub fn webp() -> Self {
        // https://developer.apple.com/documentation/uniformtypeidentifiers/uttype-swift.struct/webp
        Self(NSString::from_str("org.webmproject.webp"))
    }

    pub fn bmp() -> Self {
        // https://developer.apple.com/documentation/uniformtypeidentifiers/uttype-swift.struct/bmp
        Self(NSString::from_str("com.microsoft.bmp"))
    }

    pub fn svg() -> Self {
        // https://developer.apple.com/documentation/uniformtypeidentifiers/uttype-swift.struct/svg
        Self(NSString::from_str("public.svg-image"))
    }

    pub fn ico() -> Self {
        // https://developer.apple.com/documentation/uniformtypeidentifiers/uttype-swift.struct/ico
        Self(NSString::from_str("com.microsoft.ico"))
    }

    pub fn tiff() -> Self {
        // https://developer.apple.com/documentation/uniformtypeidentifiers/uttype-swift.struct/tiff
        Self(unsafe { NSPasteboardTypeTIFF }.retain()) // This is a rare case where there's a built-in NSPasteboardType
    }

    pub fn pnm() -> Self {
        //https://en.wikipedia.org/w/index.php?title=Netpbm&oldid=1336679433 under Uniform Type Identifier
        Self(NSString::from_str("public.pbm"))
    }

    fn inner(&self) -> &NSString {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RTF: &[u8] = br"{\rtf1\ansi Hello}";

    fn pasteboard(types: &[(RichText, &[u8])]) -> Pasteboard {
        let pasteboard = Pasteboard::new(NSPasteboard::pasteboardWithUniqueName());
        pasteboard.inner.clearContents();
        for (kind, data) in types {
            pasteboard
                .inner
                .setData_forType(Some(&NSData::with_bytes(data)), kind.pasteboard_type());
        }
        pasteboard
    }

    #[test]
    fn rich_text_moves_on_from_a_format_with_no_text() {
        for unusable in [&b"not rich text"[..], br"{\rtf1\ansi }"] {
            let pasteboard = pasteboard(&[(RichText::Rtfd, unusable), (RichText::Rtf, RTF)]);
            // Not through `read`: the system may offer a plain string made from the RTF.
            let entry = pasteboard.read_plain_text_from_rich_text();
            let _: () = unsafe { msg_send![&*pasteboard.inner, releaseGlobally] };
            let Some(ClipboardEntry::String(text)) = entry else {
                panic!("no text");
            };
            assert_eq!(text.text(), "Hello");
        }
    }
}
