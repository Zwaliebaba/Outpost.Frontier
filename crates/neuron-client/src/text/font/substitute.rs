//! The faces that stand in for ones a Windows machine does not have
//! (decision O29, with the reference of decision O59).
//!
//! `fonts.ini` and `rich_fonts.ini` name `Agency FB` and `Arial Unicode MS`
//! (Microsoft Office faces), `Vibrocentric` (shipped with nothing) and
//! `FixedSys` (a raster face DirectWrite cannot draw). The C++ client drew
//! whatever GDI's font mapper picked for them. The port keeps the names in
//! the data and, where neither the game's own `DATA/FONTS` nor the system
//! has a face, asks for the face this table gives; Arial for any other.
//!
//! Owner, 2026-12-01 (decision O29 as amended): a face is drawn like GDI
//! draws it, the installed face first, else GDI's substitute. [`resolve`]
//! asks for the face asked for in the game's `DATA/FONTS`, then in the
//! system's fonts, and consults [`TABLE`] only when neither has it. On a
//! machine with `Agency FB` the menu draws in `Agency FB`.
//!
//! On CI's Windows runner, the reference of decision O59 (1), the Office
//! faces are missing. There GDI's mapper answers the client's `LOGFONTA`
//! (`DEFAULT_CHARSET`, `OUT_TT_PRECIS`, `lfPitchAndFamily` 0) for a face it
//! lacks with Arial: `GetTextFaceA` reports `Arial` for `Agency FB` and
//! `Arial Unicode MS` at every height `Oracle.exe gdi-fonts` asked for
//! (`tests/vectors/gdi_fonts.jsonl`). So the missing outline faces take
//! Arial; Bahnschrift SemiCondensed is no longer used. `FixedSys` is on
//! Windows as a raster face GDI draws and DirectWrite cannot; Consolas, a
//! fixed-pitch outline face, stands in for it (divergence D290).

/// The face of last resort, GDI's own choice for a face it lacks.
pub const LAST_RESORT: &[u8] = b"Arial";

/// The fixed substitutes for missing faces, by face name (compared
/// ignoring ASCII case).
pub const TABLE: [(&[u8], &[u8]); 4] = [
    (b"Agency FB", b"Arial"),
    (b"Arial Unicode MS", b"Arial"),
    (b"Vibrocentric", b"Arial"),
    (b"FixedSys", b"Consolas"),
];

/// The face to ask for in place of `face`, which the font sources lack.
#[must_use]
pub fn substitute(face: &[u8]) -> &'static [u8] {
    TABLE
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(face))
        .map_or(LAST_RESORT, |&(_, sub)| sub)
}

/// Where a face came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FaceSource {
    /// The requested face, from the game's `DATA/FONTS`.
    Private,
    /// The requested face, from the system's installed fonts.
    System,
    /// A stand-in from the system's fonts, for a face neither has.
    Substitute,
}

/// The face for `requested`: from `private` (the game's `DATA/FONTS`),
/// then `system` (the installed fonts); only when both lack it, its
/// [`substitute`] from `system`, else [`LAST_RESORT`]. Each lookup answers
/// a face name with the font it found, or `None`.
pub fn resolve<T>(
    requested: &[u8],
    mut private: impl FnMut(&[u8]) -> Option<T>,
    mut system: impl FnMut(&[u8]) -> Option<T>,
) -> Option<(T, FaceSource)> {
    if let Some(font) = private(requested) {
        return Some((font, FaceSource::Private));
    }
    if let Some(font) = system(requested) {
        return Some((font, FaceSource::System));
    }
    let font = system(substitute(requested)).or_else(|| system(LAST_RESORT))?;
    Some((font, FaceSource::Substitute))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_and_the_last_resort() {
        assert_eq!(substitute(b"Agency FB"), b"Arial");
        assert_eq!(substitute(b"agency fb"), b"Arial");
        assert_eq!(substitute(b"Arial Unicode MS"), b"Arial");
        assert_eq!(substitute(b"VIBROCENTRIC"), b"Arial");
        assert_eq!(substitute(b"FixedSys"), b"Consolas");
        assert_eq!(substitute(b"No Such Face"), b"Arial");
        assert_eq!(substitute(b""), b"Arial");
    }

    fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
        let pattern = format!("\"{key}\":\"");
        let start = line.find(&pattern)? + pattern.len();
        let end = line[start..].find('"')? + start;
        Some(&line[start..end])
    }

    /// Each outline face GDI substituted on the reference runner
    /// (`gdi_fonts.jsonl`'s `text_face` against its `face`) takes the
    /// face GDI took. The raster `FixedSys`, which GDI has and DirectWrite
    /// cannot draw, is the one exception.
    #[test]
    fn substitutes_are_the_reference_gdi_choice() {
        let vectors = include_str!("../../../tests/vectors/gdi_fonts.jsonl");
        let mut substituted = 0;
        for line in vectors.lines() {
            let (Some(face), Some(text_face)) = (field(line, "face"), field(line, "text_face"))
            else {
                continue;
            };
            if face.eq_ignore_ascii_case(text_face) {
                continue;
            }
            substituted += 1;
            assert_eq!(
                String::from_utf8_lossy(substitute(face.as_bytes())),
                text_face,
                "{face}: GDI drew {text_face}"
            );
        }
        // `Agency FB` and `Arial Unicode MS` at their recorded heights.
        assert!(substituted > 0, "gdi_fonts.jsonl records no substitution");
        let fixedsys = vectors
            .lines()
            .find(|l| field(l, "face") == Some("FixedSys"))
            .and_then(|l| field(l, "text_face"));
        assert_eq!(fixedsys, Some("Fixedsys"));
    }

    /// A mocked font set: the names it has, answered with the name found.
    fn has<'a>(faces: &'a [&'a str]) -> impl FnMut(&[u8]) -> Option<String> + 'a {
        move |face| {
            faces
                .iter()
                .find(|f| f.as_bytes().eq_ignore_ascii_case(face))
                .map(|f| (*f).to_owned())
        }
    }

    /// An installed face is used, not its substitute.
    #[test]
    fn an_installed_face_is_used() {
        let system = ["Agency FB", "Arial", "Consolas"];
        assert_eq!(
            resolve(b"Agency FB", has(&[]), has(&system)),
            Some(("Agency FB".to_owned(), FaceSource::System))
        );
        // The game's own font files come first.
        assert_eq!(
            resolve(b"agency fb", has(&["Agency FB"]), has(&["Arial"])),
            Some(("Agency FB".to_owned(), FaceSource::Private))
        );
        assert_eq!(
            resolve(b"FixedSys", has(&[]), has(&["FixedSys", "Consolas"])),
            Some(("FixedSys".to_owned(), FaceSource::System))
        );
    }

    /// A missing face takes its substitute, then the last resort.
    #[test]
    fn a_missing_face_takes_its_substitute() {
        let system = ["Arial", "Consolas", "Bahnschrift"];
        assert_eq!(
            resolve(b"Agency FB", has(&[]), has(&system)),
            Some(("Arial".to_owned(), FaceSource::Substitute))
        );
        assert_eq!(
            resolve(b"Arial Unicode MS", has(&["Consolas"]), has(&system)),
            Some(("Arial".to_owned(), FaceSource::Substitute))
        );
        assert_eq!(
            resolve(b"FixedSys", has(&[]), has(&system)),
            Some(("Consolas".to_owned(), FaceSource::Substitute))
        );
        // The substitute missing too: the last resort.
        assert_eq!(
            resolve(b"FixedSys", has(&[]), has(&["Arial"])),
            Some(("Arial".to_owned(), FaceSource::Substitute))
        );
        assert_eq!(resolve(b"Agency FB", has(&[]), has(&[])), None);
    }

    /// The private fonts are asked only for the face asked for, never for a
    /// substitute, and the system for the substitute only after the face.
    #[test]
    fn the_lookups_run_in_order() {
        let mut asked = Vec::new();
        let log = std::cell::RefCell::new(&mut asked);
        let found = resolve(
            b"Agency FB",
            |face| {
                log.borrow_mut()
                    .push(format!("private {}", String::from_utf8_lossy(face)));
                None::<()>
            },
            |face| {
                log.borrow_mut()
                    .push(format!("system {}", String::from_utf8_lossy(face)));
                (face == b"Arial").then_some(())
            },
        );
        assert_eq!(found, Some(((), FaceSource::Substitute)));
        assert_eq!(
            asked,
            ["private Agency FB", "system Agency FB", "system Arial"]
        );
    }
}
