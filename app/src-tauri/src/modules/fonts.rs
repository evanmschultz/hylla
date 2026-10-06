//! An installed font's own file, for the terminal to register as a web font.
//!
//! WKWebView draws on a canvas that is not in the page with bundled and web
//! fonts only, never with one the user installed. xterm's WebGL glyph atlas is
//! such a canvas, so a terminal set to an installed font draws its glyphs in
//! the next font of the stack while its cells are sized for the installed one.
//! The same bytes registered as a web font are drawn everywhere.

use std::fmt;
use std::path::{Path, PathBuf};

use serde::Serialize;

/// Why an installed face could not be handed to the page. The page branches on
/// `kind`; the other fields are what it says to the person.
#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FontFaceError {
    /// No installed font carries this family name.
    NotInstalled { family: String },
    /// The face sits inside a font collection, and a web font is one face.
    Collection { family: String, path: String },
    /// The font file is there but could not be read.
    Read { path: String, error: String },
    /// This platform has no lookup from a family name to its file.
    Unsupported,
}

impl fmt::Display for FontFaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotInstalled { family } => write!(f, "no installed font is named \"{family}\""),
            Self::Collection { family, path } => write!(
                f,
                "\"{family}\" is installed as a font collection ({path}), which the terminal cannot load as one face"
            ),
            Self::Read { path, error } => write!(f, "could not read the font file {path}: {error}"),
            Self::Unsupported => write!(f, "installed fonts cannot be looked up on this platform"),
        }
    }
}

impl std::error::Error for FontFaceError {}

/// The bytes of `family`'s upright face nearest to the CSS `weight`, raw.
#[tauri::command]
pub async fn installed_font_face(
    family: String,
    weight: u16,
) -> Result<tauri::ipc::Response, FontFaceError> {
    // A face is a file of several megabytes: read off the async workers.
    tauri::async_runtime::spawn_blocking(move || face_bytes(&family, weight))
        .await
        .map_err(|e| FontFaceError::Read {
            path: String::new(),
            error: e.to_string(),
        })?
        .map(tauri::ipc::Response::new)
}

fn face_bytes(family: &str, weight: u16) -> Result<Vec<u8>, FontFaceError> {
    let path = face_path(family, weight)?;
    read_single_face(family, &path)
}

fn read_single_face(family: &str, path: &Path) -> Result<Vec<u8>, FontFaceError> {
    let bytes = std::fs::read(path).map_err(|e| FontFaceError::Read {
        path: path.display().to_string(),
        error: e.to_string(),
    })?;
    if bytes.starts_with(b"ttcf") {
        return Err(FontFaceError::Collection {
            family: family.to_owned(),
            path: path.display().to_string(),
        });
    }
    Ok(bytes)
}

#[cfg(not(target_os = "macos"))]
fn face_path(_family: &str, _weight: u16) -> Result<PathBuf, FontFaceError> {
    Err(FontFaceError::Unsupported)
}

#[cfg(target_os = "macos")]
fn face_path(family: &str, weight: u16) -> Result<PathBuf, FontFaceError> {
    let target = core_text_weight(weight);
    let mut best: Option<(f64, PathBuf)> = None;
    for face in mac::upright_faces(family) {
        let distance = (face.weight - target).abs();
        if best.as_ref().is_none_or(|(d, _)| distance < *d) {
            best = Some((distance, face.path));
        }
    }
    best.map(|(_, path)| path)
        .ok_or_else(|| FontFaceError::NotInstalled {
            family: family.to_owned(),
        })
}

/// A CSS weight on Core Text's -1..1 scale, through the points AppKit names
/// (`NSFontWeightUltraLight` at 100 to `NSFontWeightBlack` at 900).
#[cfg(target_os = "macos")]
fn core_text_weight(css: u16) -> f64 {
    const POINTS: [(f64, f64); 9] = [
        (100.0, -0.8),
        (200.0, -0.6),
        (300.0, -0.4),
        (400.0, 0.0),
        (500.0, 0.23),
        (600.0, 0.3),
        (700.0, 0.4),
        (800.0, 0.56),
        (900.0, 0.62),
    ];
    let css = f64::from(css);
    let (first, last) = (POINTS[0], POINTS[POINTS.len() - 1]);
    if css <= first.0 {
        return first.1;
    }
    if css >= last.0 {
        return last.1;
    }
    for pair in POINTS.windows(2) {
        let ((x0, y0), (x1, y1)) = (pair[0], pair[1]);
        if css <= x1 {
            return y0 + (y1 - y0) * (css - x0) / (x1 - x0);
        }
    }
    last.1
}

/// Core Text through its C interface: the two calls this needs are not worth a
/// binding crate in the manifest.
#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::c_void;
    use std::os::unix::ffi::OsStrExt;
    use std::path::PathBuf;

    use objc2_foundation::NSString;

    type CFTypeRef = *const c_void;
    type CFIndex = isize;

    const CF_NUMBER_SINT64: CFIndex = 4;
    const CF_NUMBER_FLOAT64: CFIndex = 6;
    const CT_FONT_ITALIC_TRAIT: i64 = 1 << 0;

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        static kCFTypeDictionaryKeyCallBacks: c_void;
        static kCFTypeDictionaryValueCallBacks: c_void;
        fn CFDictionaryCreate(
            allocator: CFTypeRef,
            keys: *const CFTypeRef,
            values: *const CFTypeRef,
            count: CFIndex,
            key_callbacks: *const c_void,
            value_callbacks: *const c_void,
        ) -> CFTypeRef;
        fn CFDictionaryGetValue(dict: CFTypeRef, key: CFTypeRef) -> CFTypeRef;
        fn CFArrayGetCount(array: CFTypeRef) -> CFIndex;
        fn CFArrayGetValueAtIndex(array: CFTypeRef, index: CFIndex) -> CFTypeRef;
        fn CFNumberGetValue(number: CFTypeRef, kind: CFIndex, out: *mut c_void) -> u8;
        fn CFURLGetFileSystemRepresentation(
            url: CFTypeRef,
            resolve_against_base: u8,
            buffer: *mut u8,
            max_len: CFIndex,
        ) -> u8;
        fn CFRelease(cf: CFTypeRef);
    }

    #[link(name = "CoreText", kind = "framework")]
    extern "C" {
        static kCTFontFamilyNameAttribute: CFTypeRef;
        static kCTFontURLAttribute: CFTypeRef;
        static kCTFontTraitsAttribute: CFTypeRef;
        static kCTFontWeightTrait: CFTypeRef;
        static kCTFontSymbolicTrait: CFTypeRef;
        fn CTFontDescriptorCreateWithAttributes(attributes: CFTypeRef) -> CFTypeRef;
        fn CTFontDescriptorCreateMatchingFontDescriptors(
            descriptor: CFTypeRef,
            mandatory: CFTypeRef,
        ) -> CFTypeRef;
        fn CTFontDescriptorCopyAttribute(descriptor: CFTypeRef, attribute: CFTypeRef) -> CFTypeRef;
    }

    /// An owned Core Foundation reference, released once.
    struct Owned(CFTypeRef);

    impl Owned {
        fn new(cf: CFTypeRef) -> Option<Self> {
            // Never `then_some(Self(cf))`: that builds, then drops, an `Owned`
            // around null, and CFRelease(NULL) traps.
            if cf.is_null() {
                None
            } else {
                Some(Self(cf))
            }
        }
    }

    impl Drop for Owned {
        fn drop(&mut self) {
            // SAFETY: `Owned` holds a +1 reference from a Create or Copy call.
            unsafe { CFRelease(self.0) }
        }
    }

    pub(super) struct Face {
        pub weight: f64,
        pub path: PathBuf,
    }

    /// Every installed upright face of `family`, with its weight and file.
    pub(super) fn upright_faces(family: &str) -> Vec<Face> {
        let name = NSString::from_str(family);
        // SAFETY: every pointer passed is a live CF object or a CoreText
        // constant; every Create/Copy result is wrapped in `Owned` and every
        // Get result is used only while its owner lives. NSString is
        // toll-free bridged to CFString.
        unsafe {
            let keys = [kCTFontFamilyNameAttribute];
            let values = [objc2::rc::Retained::as_ptr(&name).cast::<c_void>()];
            let Some(attrs) = Owned::new(CFDictionaryCreate(
                std::ptr::null(),
                keys.as_ptr(),
                values.as_ptr(),
                1,
                std::ptr::addr_of!(kCFTypeDictionaryKeyCallBacks),
                std::ptr::addr_of!(kCFTypeDictionaryValueCallBacks),
            )) else {
                return Vec::new();
            };
            let Some(wanted) = Owned::new(CTFontDescriptorCreateWithAttributes(attrs.0)) else {
                return Vec::new();
            };
            let Some(matches) = Owned::new(CTFontDescriptorCreateMatchingFontDescriptors(
                wanted.0,
                std::ptr::null(),
            )) else {
                return Vec::new();
            };
            let mut faces = Vec::new();
            for i in 0..CFArrayGetCount(matches.0) {
                let descriptor = CFArrayGetValueAtIndex(matches.0, i);
                if family_of(descriptor).as_deref() != Some(family) {
                    continue;
                }
                let Some((weight, symbolic)) = traits_of(descriptor) else {
                    continue;
                };
                if symbolic & CT_FONT_ITALIC_TRAIT != 0 {
                    continue;
                }
                if let Some(path) = path_of(descriptor) {
                    faces.push(Face { weight, path });
                }
            }
            faces
        }
    }

    unsafe fn family_of(descriptor: CFTypeRef) -> Option<String> {
        let name = Owned::new(CTFontDescriptorCopyAttribute(
            descriptor,
            kCTFontFamilyNameAttribute,
        ))?;
        Some((*name.0.cast::<NSString>()).to_string())
    }

    unsafe fn traits_of(descriptor: CFTypeRef) -> Option<(f64, i64)> {
        let traits = Owned::new(CTFontDescriptorCopyAttribute(
            descriptor,
            kCTFontTraitsAttribute,
        ))?;
        let weight_number = CFDictionaryGetValue(traits.0, kCTFontWeightTrait);
        let symbolic_number = CFDictionaryGetValue(traits.0, kCTFontSymbolicTrait);
        if weight_number.is_null() || symbolic_number.is_null() {
            return None;
        }
        let mut weight = 0f64;
        let mut symbolic = 0i64;
        let ok = CFNumberGetValue(
            weight_number,
            CF_NUMBER_FLOAT64,
            std::ptr::addr_of_mut!(weight).cast(),
        ) != 0
            && CFNumberGetValue(
                symbolic_number,
                CF_NUMBER_SINT64,
                std::ptr::addr_of_mut!(symbolic).cast(),
            ) != 0;
        ok.then_some((weight, symbolic))
    }

    unsafe fn path_of(descriptor: CFTypeRef) -> Option<PathBuf> {
        let url = Owned::new(CTFontDescriptorCopyAttribute(
            descriptor,
            kCTFontURLAttribute,
        ))?;
        let mut buf = vec![0u8; 4096];
        if CFURLGetFileSystemRepresentation(url.0, 1, buf.as_mut_ptr(), buf.len() as CFIndex) == 0 {
            return None;
        }
        let len = buf.iter().position(|&b| b == 0)?;
        Some(PathBuf::from(std::ffi::OsStr::from_bytes(&buf[..len])))
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    // Courier New ships with macOS as one file per face, outside any collection.
    const FAMILY: &str = "Courier New";

    #[test]
    fn a_weight_finds_its_own_upright_face() {
        let regular = face_path(FAMILY, 400).expect("Courier New regular");
        let bold = face_path(FAMILY, 700).expect("Courier New bold");
        assert_eq!(regular.file_name().unwrap(), "Courier New.ttf");
        assert_eq!(bold.file_name().unwrap(), "Courier New Bold.ttf");
        // Nearest, as CSS matches: Courier New has no 600, and 600 is bold's side.
        assert_eq!(face_path(FAMILY, 600).unwrap(), bold);
        assert_eq!(face_path(FAMILY, 300).unwrap(), regular);
    }

    #[test]
    fn the_bytes_are_the_face_file() {
        let bytes = face_bytes(FAMILY, 400).expect("Courier New bytes");
        let on_disk = std::fs::read(face_path(FAMILY, 400).unwrap()).unwrap();
        assert_eq!(bytes, on_disk);
        // A TrueType face, not a collection.
        assert_eq!(&bytes[..4], &[0, 1, 0, 0]);
    }

    #[test]
    fn an_absent_family_is_named_never_replaced() {
        assert_eq!(
            face_path("No Such Font Hylla Xyz", 400),
            Err(FontFaceError::NotInstalled {
                family: "No Such Font Hylla Xyz".into()
            })
        );
    }

    #[test]
    fn a_collection_is_refused_by_name() {
        // Menlo ships as one .ttc holding all four faces.
        let path = face_path("Menlo", 400).expect("Menlo");
        assert_eq!(
            read_single_face("Menlo", &path),
            Err(FontFaceError::Collection {
                family: "Menlo".into(),
                path: path.display().to_string()
            })
        );
    }
}
