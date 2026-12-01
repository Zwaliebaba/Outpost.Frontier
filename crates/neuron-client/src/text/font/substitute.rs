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
//! The reference is CI's Windows runner (decision O59 (1)), which has none
//! of the Office faces. There GDI's mapper answers the client's `LOGFONTA`
//! (`DEFAULT_CHARSET`, `OUT_TT_PRECIS`, `lfPitchAndFamily` 0) for a face it
//! lacks with Arial: `GetTextFaceA` reports `Arial` for `Agency FB` and
//! `Arial Unicode MS` at every height `Oracle.exe gdi-fonts` asked for
//! (`tests/vectors/gdi_fonts.jsonl`), and the main menu's captions draw in
//! Arial. So the outline faces take Arial too. `FixedSys` is still on
//! Windows, as a raster face GDI draws and DirectWrite cannot; Consolas, a
//! fixed-pitch outline face, stands in for it (divergence D290).

/// The face of last resort, GDI's own choice for a face it lacks.
pub const LAST_RESORT: &[u8] = b"Arial";

/// The fixed substitutes, by face name (compared ignoring ASCII case).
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
}
