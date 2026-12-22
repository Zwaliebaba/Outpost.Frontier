//! Font text for the tests of who gives a string's pages back: a font
//! system over the fake backend, and strings that hold atlas pages.

use neuron_client::render::texture::pipeline::{Abilities, ContractPipeline};
use neuron_client::text::font::config::TrueTypeFont;
use neuron_client::text::font::fake::FakeBackend;
use neuron_client::text::font::string::Child;
use neuron_client::text::font::{FontEnv, FontSystem};
use neuron_client::ui::controls::text_control::FontText;
use neuron_client::ui::tree::Ui;

/// A font text of one line that holds its atlas page, in the font system
/// of `ui` (made on the first call).
pub fn paged_text(ui: &mut Ui) -> FontText {
    let sys = ui.fonts.get_or_insert_with(|| {
        let mut sys = FontSystem::new(Box::new(FakeBackend::default()), FontEnv::new(1024, 768));
        let font = TrueTypeFont {
            nickname: b"Test".to_vec(),
            font: b"Test".to_vec(),
            fixed_height: 0.02,
        };
        assert_eq!(sys.load_fonts(&[font]), 1);
        sys
    });
    let font = sys.find_font(b"Test");
    let mut pipeline = ContractPipeline::new(Abilities::default());
    let mut text = FontText::default();
    text.string.set_font(sys, font);
    let words: Vec<u16> = "Manhattan".encode_utf16().collect();
    text.string.set_text(sys, Some(&words));
    text.string.rebuild(sys, &mut pipeline);
    match text.string.child_mut(0) {
        Some(Child::Text(line)) => assert!(line.ensure_pages(sys, &mut pipeline, true).is_some()),
        other => panic!("one line of text: {other:?}"),
    }
    text
}

/// The pages the strings gave back.
pub fn free_pages(ui: &Ui) -> usize {
    ui.fonts.as_ref().map_or(0, |f| f.atlas.free_pages().len())
}
