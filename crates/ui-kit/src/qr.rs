//! A text as a QR picture.

use parallax::{
    gpui::{self, Bounds, canvas, fill, point},
    prelude::*,
};
use qrcode::{Color, QrCode};

/// The blank border a scanner needs, in modules.
const QUIET: usize = 4;
const SIDE: f32 = 16.;

/// Black on white in every theme, or cameras won't read it. `None` when `text` is too long for one.
pub fn qr_code(text: &str) -> Option<AnyElement> {
    let qr = QrCode::new(text.as_bytes()).ok()?;
    let (width, colors) = (qr.width(), qr.to_colors());
    let paint = move |bounds: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
        window.paint_quad(fill(bounds, gpui::white()));
        let module = bounds.size.width / (width + 2 * QUIET) as f32;
        for (at, _) in colors
            .iter()
            .enumerate()
            .filter(|(_, color)| **color == Color::Dark)
        {
            let origin = point(
                bounds.origin.x + module * (at % width + QUIET) as f32,
                bounds.origin.y + module * (at / width + QUIET) as f32,
            );
            window.paint_quad(fill(
                Bounds::new(origin, size(module, module)),
                gpui::black(),
            ));
        }
    };
    Some(
        canvas(|_, _, _| (), paint)
            .flex_none()
            .size(rems(SIDE))
            .into_any_element(),
    )
}
