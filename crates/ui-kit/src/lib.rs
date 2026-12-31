//! Oniontato's theme and shared widgets, on Parallax.

pub mod policy_form;
pub mod qr;
#[cfg(feature = "test-support")]
pub mod testing;
pub mod text;
pub mod theme;
mod widgets;

pub use widgets::{
    avatar, choice, count_badge, empty_state, image_format, image_source, note, page_header, row,
    section_label,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picture_formats_are_told_apart() {
        assert_eq!(
            image_format(&[0x89, b'P', b'N', b'G', 13]),
            Some(parallax::gpui::ImageFormat::PNG)
        );
        assert_eq!(
            image_format(&[0xFF, 0xD8, 0xFF, 0xE0]),
            Some(parallax::gpui::ImageFormat::JPEG)
        );
        assert_eq!(image_format(b"hello"), None);
    }
}
