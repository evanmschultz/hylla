//! An installed font's own file, for the terminal to register as a web font.
//!
//! WKWebView draws on a canvas that is not in the page with bundled, web and
//! system fonts only, never with one the user installed. xterm's WebGL glyph
//! atlas is such a canvas, so a terminal set to an installed font draws its
//! glyphs in the next font of the stack while its cells are sized for the
//! installed one. The same bytes registered as a web font are drawn everywhere.
//!
//! The settings box is free text, and the page finds a font by any of its
//! names in any case, so the lookup does too: a spelling the page accepts and
//! this refused would size cells for one font and draw glyphs in another.

use std::fmt;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use serde::Serialize;

/// Where macOS keeps the fonts it ships. A detached canvas draws these
/// without help (measured in WKWebView: Menlo, Monaco, Courier New).
const SYSTEM_FONTS: &str = "/System/Library/Fonts/";

/// Why an installed face could not be handed to the page. The page branches on
/// `kind`; the other fields are what it says to the person.
#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FontFaceError {
    /// No installed font carries this name.
    NotInstalled { family: String },
    /// The face sits inside a font collection, and a web font is one face.
    Collection { family: String, path: String },
    /// The font file is there but could not be read.
    Read { path: String, error: String },
    /// The system's list of installed fonts could not be read.
    FontList,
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
            Self::FontList => write!(f, "the list of installed fonts could not be read"),
            Self::Unsupported => write!(f, "installed fonts cannot be looked up on this platform"),
        }
    }
}

impl std::error::Error for FontFaceError {}

/// The font a typed name means, as the page should register it.
#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct InstalledFamily {
    /// The font's own family name, whatever spelling was typed.
    pub family: String,
    /// A font macOS ships, which every canvas draws already.
    pub system: bool,
    /// The family has an upright face of its own at a bold weight. Without
    /// one the page registers the regular face only, so WebKit draws bold
    /// itself; the regular face registered as bold would draw bold as regular.
    pub bold: bool,
}

/// The installed family `name` means, by any of its names in any case, once
/// its regular face is known to load as one face.
#[tauri::command]
pub async fn installed_font_family(name: String) -> Result<InstalledFamily, FontFaceError> {
    tauri::async_runtime::spawn_blocking(move || family_of_name(&name))
        .await
        .map_err(|e| FontFaceError::Read {
            path: String::new(),
            error: e.to_string(),
        })?
}

/// The bytes of the upright face of `family` nearest to the CSS `weight`, raw.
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

/// One installed face, with every name a person may type for it.
// Only Core Text lists faces; elsewhere the lookup refuses before one exists.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Debug, Clone, PartialEq)]
struct Face {
    family: String,
    postscript: String,
    display: String,
    /// Core Text's weight, -1..1.
    weight: f64,
    italic: bool,
    path: PathBuf,
}

fn not_installed(name: &str) -> FontFaceError {
    FontFaceError::NotInstalled {
        family: name.trim().to_owned(),
    }
}

fn family_of_name(name: &str) -> Result<InstalledFamily, FontFaceError> {
    family_in(&installed_faces()?, name)
}

fn family_in(faces: &[Face], name: &str) -> Result<InstalledFamily, FontFaceError> {
    let family = resolve_family(faces, name).ok_or_else(|| not_installed(name))?;
    let path = nearest_upright(faces, family, 400).ok_or_else(|| not_installed(name))?;
    let system = path.starts_with(SYSTEM_FONTS);
    if !system && is_collection(path)? {
        return Err(FontFaceError::Collection {
            family: family.to_owned(),
            path: path.display().to_string(),
        });
    }
    Ok(InstalledFamily {
        family: family.to_owned(),
        system,
        bold: has_bold_face(faces, family),
    })
}

/// Whether `family` has an upright face at CSS 600 or heavier. A medium face
/// registered as bold would be drawn as it is, thinner than bold.
fn has_bold_face(faces: &[Face], family: &str) -> bool {
    let bold_from = core_text_weight(600);
    faces
        .iter()
        .any(|f| f.family == family && !f.italic && f.weight >= bold_from)
}

fn face_bytes(name: &str, weight: u16) -> Result<Vec<u8>, FontFaceError> {
    let path = face_path(name, weight)?;
    read_single_face(name, &path)
}

fn face_path(name: &str, weight: u16) -> Result<PathBuf, FontFaceError> {
    let faces = installed_faces()?;
    let family = resolve_family(&faces, name).ok_or_else(|| not_installed(name))?;
    nearest_upright(&faces, family, weight)
        .map(Path::to_path_buf)
        .ok_or_else(|| not_installed(name))
}

fn fold(name: &str) -> String {
    name.trim().to_lowercase()
}

/// The family a typed name means. A family name wins over a face's own names,
/// so a face named like another family never takes that family's place.
fn resolve_family<'a>(faces: &'a [Face], typed: &str) -> Option<&'a str> {
    let want = fold(typed);
    if want.is_empty() {
        return None;
    }
    // A regular face's PostScript name often has no style part, and people
    // add one: "IosevkaTermNFM-Regular" for "IosevkaTermNFM".
    let regular_stem = want.strip_suffix("-regular");
    faces
        .iter()
        .find(|f| fold(&f.family) == want)
        .or_else(|| {
            faces
                .iter()
                .find(|f| fold(&f.postscript) == want || fold(&f.display) == want)
        })
        .or_else(|| {
            let stem = regular_stem?;
            faces.iter().find(|f| fold(&f.postscript) == stem)
        })
        .map(|f| f.family.as_str())
}

/// `family`'s upright face nearest to the CSS weight, as CSS matches.
fn nearest_upright<'a>(faces: &'a [Face], family: &str, css_weight: u16) -> Option<&'a Path> {
    let target = core_text_weight(css_weight);
    faces
        .iter()
        .filter(|f| f.family == family && !f.italic)
        .min_by(|a, b| {
            (a.weight - target)
                .abs()
                .total_cmp(&(b.weight - target).abs())
        })
        .map(|f| f.path.as_path())
}

fn is_collection(path: &Path) -> Result<bool, FontFaceError> {
    let read_error = |e: std::io::Error| FontFaceError::Read {
        path: path.display().to_string(),
        error: e.to_string(),
    };
    let mut head = [0u8; 4];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .map_err(read_error)?;
    Ok(&head == b"ttcf")
}

fn read_single_face(name: &str, path: &Path) -> Result<Vec<u8>, FontFaceError> {
    let bytes = std::fs::read(path).map_err(|e| FontFaceError::Read {
        path: path.display().to_string(),
        error: e.to_string(),
    })?;
    if bytes.starts_with(b"ttcf") {
        return Err(FontFaceError::Collection {
            family: name.trim().to_owned(),
            path: path.display().to_string(),
        });
    }
    Ok(bytes)
}

/// A CSS weight on Core Text's -1..1 scale, through the points AppKit names
/// (`NSFontWeightUltraLight` at 100 to `NSFontWeightBlack` at 900).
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
        // Exact at a named point: a face Core Text reports at 0.3 is at 600.
        if css == x1 {
            return y1;
        }
        if css < x1 {
            return y0 + (y1 - y0) * (css - x0) / (x1 - x0);
        }
    }
    last.1
}

#[cfg(not(target_os = "macos"))]
fn installed_faces() -> Result<Vec<Face>, FontFaceError> {
    Err(FontFaceError::Unsupported)
}

#[cfg(target_os = "macos")]
fn installed_faces() -> Result<Vec<Face>, FontFaceError> {
    mac::installed_faces().ok_or(FontFaceError::FontList)
}

/// Core Text through its C interface: the few calls this needs are not worth a
/// binding crate in the manifest.
#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::c_void;
    use std::os::unix::ffi::OsStrExt;
    use std::path::PathBuf;

    use objc2_foundation::NSString;

    use super::Face;

    type CFTypeRef = *const c_void;
    type CFIndex = isize;

    const CF_NUMBER_SINT64: CFIndex = 4;
    const CF_NUMBER_FLOAT64: CFIndex = 6;
    const CT_FONT_ITALIC_TRAIT: i64 = 1 << 0;

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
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
        static kCTFontNameAttribute: CFTypeRef;
        static kCTFontDisplayNameAttribute: CFTypeRef;
        static kCTFontURLAttribute: CFTypeRef;
        static kCTFontTraitsAttribute: CFTypeRef;
        static kCTFontWeightTrait: CFTypeRef;
        static kCTFontSymbolicTrait: CFTypeRef;
        fn CTFontCollectionCreateFromAvailableFonts(options: CFTypeRef) -> CFTypeRef;
        fn CTFontCollectionCreateMatchingFontDescriptors(collection: CFTypeRef) -> CFTypeRef;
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

    /// Every installed face, read fresh: a font installed while the app runs
    /// is found on the next lookup. None when Core Text gives no list.
    pub(super) fn installed_faces() -> Option<Vec<Face>> {
        // SAFETY: every pointer passed is a live CF object or a CoreText
        // constant; every Create/Copy result is wrapped in `Owned` and every
        // Get result is used only while its owner lives.
        unsafe {
            let collection =
                Owned::new(CTFontCollectionCreateFromAvailableFonts(std::ptr::null()))?;
            let all = Owned::new(CTFontCollectionCreateMatchingFontDescriptors(collection.0))?;
            let mut faces = Vec::new();
            for i in 0..CFArrayGetCount(all.0) {
                let descriptor = CFArrayGetValueAtIndex(all.0, i);
                let Some(family) = string_attr(descriptor, kCTFontFamilyNameAttribute) else {
                    continue;
                };
                let Some((weight, symbolic)) = traits_of(descriptor) else {
                    continue;
                };
                let Some(path) = path_of(descriptor) else {
                    continue;
                };
                faces.push(Face {
                    family,
                    postscript: string_attr(descriptor, kCTFontNameAttribute).unwrap_or_default(),
                    display: string_attr(descriptor, kCTFontDisplayNameAttribute)
                        .unwrap_or_default(),
                    weight,
                    italic: symbolic & CT_FONT_ITALIC_TRAIT != 0,
                    path,
                });
            }
            Some(faces)
        }
    }

    /// A string attribute. NSString is toll-free bridged to CFString.
    unsafe fn string_attr(descriptor: CFTypeRef, attribute: CFTypeRef) -> Option<String> {
        let name = Owned::new(CTFontDescriptorCopyAttribute(descriptor, attribute))?;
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

#[cfg(test)]
mod matching {
    use super::*;

    /// One face of the developer's terminal font, with the names Core Text
    /// gives it (read from the installed IosevkaTerm Nerd Font Mono 3.5.1).
    fn iosevka(postscript: &str, display: &str, weight: f64, italic: bool) -> Face {
        Face {
            family: "IosevkaTerm Nerd Font Mono".into(),
            postscript: postscript.into(),
            display: display.into(),
            weight,
            italic,
            path: PathBuf::from(format!("/fonts/{postscript}.ttf")),
        }
    }

    fn installed() -> Vec<Face> {
        vec![
            iosevka("IosevkaTermNFM-Italic", "IosevkaTerm NFM Italic", 0.0, true),
            iosevka("IosevkaTermNFM-Bold", "IosevkaTerm NFM Bold", 0.4, false),
            iosevka("IosevkaTermNFM", "IosevkaTerm NFM", 0.0, false),
            // A face named like the other family's short name.
            Face {
                family: "Decoy".into(),
                postscript: "Decoy".into(),
                display: "IosevkaTerm Nerd Font Mono".into(),
                weight: 0.0,
                italic: false,
                path: PathBuf::from("/fonts/Decoy.ttf"),
            },
        ]
    }

    #[test]
    fn every_spelling_in_the_break_it_table_means_the_one_family() {
        let faces = installed();
        for typed in [
            "IosevkaTerm Nerd Font Mono",
            "iosevkaterm nerd font mono",
            "IOSEVKATERM NERD FONT MONO",
            "IosevkaTerm NFM",
            "IosevkaTermNFM",
            "IosevkaTermNFM-Regular",
            "IosevkaTermNFM-Bold",
        ] {
            assert_eq!(
                resolve_family(&faces, typed),
                Some("IosevkaTerm Nerd Font Mono"),
                "{typed:?}"
            );
        }
    }

    #[test]
    fn a_family_name_beats_another_fonts_face_name() {
        let mut faces = installed();
        faces.rotate_left(3);
        assert_eq!(faces[0].family, "Decoy");
        assert_eq!(
            resolve_family(&faces, "IosevkaTerm Nerd Font Mono"),
            Some("IosevkaTerm Nerd Font Mono")
        );
    }

    #[test]
    fn a_name_no_face_carries_means_no_family() {
        let faces = installed();
        for typed in ["", "  ", "Iosevka Term Nerd Font", "IosevkaTermNFM-Bolder"] {
            assert_eq!(resolve_family(&faces, typed), None, "{typed:?}");
        }
    }

    #[test]
    fn only_a_face_of_its_own_at_a_bold_weight_is_bold() {
        let faces = installed();
        assert!(has_bold_face(&faces, "IosevkaTerm Nerd Font Mono"));
        // Regular only: bold is the regular face, which is not bold.
        assert!(!has_bold_face(&faces, "Decoy"));
        let mut lighter = faces.clone();
        lighter.retain(|f| f.postscript != "IosevkaTermNFM-Bold");
        // An italic bold or a medium face is no upright bold either.
        lighter.push(iosevka("IosevkaTermNFM-BoldItalic", "", 0.4, true));
        lighter.push(iosevka("IosevkaTermNFM-Medium", "", 0.23, false));
        assert!(!has_bold_face(&lighter, "IosevkaTerm Nerd Font Mono"));
        lighter.push(iosevka("IosevkaTermNFM-SemiBold", "", 0.3, false));
        assert!(has_bold_face(&lighter, "IosevkaTerm Nerd Font Mono"));
    }

    #[test]
    fn the_weight_picks_an_upright_face_of_the_resolved_family() {
        let faces = installed();
        let family = resolve_family(&faces, "IosevkaTerm NFM").unwrap();
        assert_eq!(
            nearest_upright(&faces, family, 400),
            Some(Path::new("/fonts/IosevkaTermNFM.ttf"))
        );
        assert_eq!(
            nearest_upright(&faces, family, 700),
            Some(Path::new("/fonts/IosevkaTermNFM-Bold.ttf"))
        );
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
    fn every_spelling_of_a_font_finds_the_same_face() {
        let regular = face_path(FAMILY, 400).expect("Courier New regular");
        for typed in [
            "courier new",
            "COURIER NEW",
            " Courier New ",
            // The regular face's PostScript name, and that name as "-Regular".
            "CourierNewPSMT",
            "couriernewpsmt-regular",
            // Another face's own names still name its family.
            "Courier New Bold",
            "CourierNewPS-BoldMT",
        ] {
            assert_eq!(face_path(typed, 400).as_ref(), Ok(&regular), "{typed:?}");
            assert_eq!(
                family_of_name(typed),
                Ok(InstalledFamily {
                    family: FAMILY.into(),
                    system: true,
                    bold: true,
                }),
                "{typed:?}"
            );
        }
    }

    #[test]
    fn an_absent_family_is_named_never_replaced() {
        assert_eq!(
            face_path("No Such Font Hylla Xyz", 400),
            Err(FontFaceError::NotInstalled {
                family: "No Such Font Hylla Xyz".into()
            })
        );
        assert_eq!(
            family_of_name(" No Such Font Hylla Xyz "),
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
        assert_eq!(is_collection(&path), Ok(true));
        assert_eq!(is_collection(&face_path(FAMILY, 400).unwrap()), Ok(false));
    }

    #[test]
    fn a_font_macos_ships_needs_no_web_font() {
        // A detached canvas draws system fonts already, collection or not.
        assert_eq!(
            family_of_name("menlo"),
            Ok(InstalledFamily {
                family: "Menlo".into(),
                system: true,
                bold: true,
            })
        );
    }

    #[test]
    fn a_family_with_no_bold_face_says_so() {
        // Andale Mono ships as one regular face and nothing else.
        assert_eq!(
            family_of_name("Andale Mono"),
            Ok(InstalledFamily {
                family: "Andale Mono".into(),
                system: true,
                bold: false,
            })
        );
    }

    /// `family`'s regular face copied out of the system folder, where a user's
    /// own fonts live, under a family name of its own.
    fn installed_copy(dir: &Path, family: &str, of: &str) -> Vec<Face> {
        let from = face_path(of, 400).expect("system face");
        let path = dir.join(from.file_name().unwrap());
        std::fs::copy(&from, &path).unwrap();
        vec![Face {
            family: family.into(),
            postscript: family.replace(' ', ""),
            display: family.into(),
            weight: 0.0,
            italic: false,
            path,
        }]
    }

    #[test]
    fn a_users_collection_is_refused_before_the_page_registers_it() {
        let dir = tempfile::tempdir().unwrap();
        // The positive control: the same lookup on a single face accepts it.
        let single = installed_copy(dir.path(), "Courier Copy", FAMILY);
        assert_eq!(
            family_in(&single, "courier copy"),
            Ok(InstalledFamily {
                family: "Courier Copy".into(),
                system: false,
                bold: false,
            })
        );
        // Menlo's file holds all four faces: a web font is one.
        let collection = installed_copy(dir.path(), "Menlo Copy", "Menlo");
        let path = collection[0].path.display().to_string();
        assert_eq!(
            family_in(&collection, "Menlo Copy"),
            Err(FontFaceError::Collection {
                family: "Menlo Copy".into(),
                path
            })
        );
    }
}
