//! The system draws SF Symbols by the names the app uses, in the colour asked for (decision D16).

#![cfg(target_os = "macos")]

use bay_widgets::draw_symbol;

#[test]
fn a_symbol_is_drawn_at_its_size_in_one_colour() {
    let red = [1.0, 0.0, 0.0, 1.0];
    let globe = draw_symbol("globe", 14.0, 400, 2.0, red).expect("the system has a globe");
    assert!(
        (24..=40).contains(&globe.width) && (24..=40).contains(&globe.height),
        "{}x{}",
        globe.width,
        globe.height
    );
    let pixels: Vec<&[u8]> = globe.bgra.chunks(4).collect();
    let solid: Vec<&&[u8]> = pixels.iter().filter(|p| p[3] == 255).collect();
    assert!(!solid.is_empty(), "the shape has solid pixels");
    // BGRA: a solid pixel of the shape is pure red.
    assert!(
        solid.iter().all(|p| p[0] == 0 && p[1] == 0 && p[2] == 255),
        "drawn in the colour asked for"
    );
    assert!(pixels.iter().any(|p| p[3] == 0), "and the rest is clear");
}

#[test]
fn heavier_weights_cover_more_and_unknown_names_draw_nothing() {
    let ink = |weight| {
        let s = draw_symbol("xmark", 14.0, weight, 2.0, [1.0, 1.0, 1.0, 1.0]).unwrap();
        s.bgra.chunks(4).map(|p| u32::from(p[3])).sum::<u32>()
    };
    assert!(ink(700) > ink(300));
    assert_eq!(
        draw_symbol("not.a.symbol.anywhere", 14.0, 400, 2.0, [1.0; 4]),
        None
    );
}

#[test]
fn translucent_ink_multiplies_the_shape_alpha() {
    let symbol = draw_symbol("circle.fill", 16., 400, 2., [0., 0., 0., 0.25]).unwrap();
    let max_alpha = symbol
        .bgra
        .as_chunks::<4>()
        .0
        .iter()
        .map(|pixel| pixel[3])
        .max()
        .unwrap();
    assert!(
        (63..=64).contains(&max_alpha),
        "requested quarter-opacity, got {max_alpha}"
    );
    assert!(
        symbol
            .bgra
            .as_chunks::<4>()
            .0
            .iter()
            .all(|pixel| pixel[..3] == [0, 0, 0])
    );
}
