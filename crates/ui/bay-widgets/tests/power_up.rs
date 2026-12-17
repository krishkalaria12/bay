use bay_widgets::power_up::{DURATION, Picture, PowerUp};

const PALETTE: [&str; 6] = [
    "#0358F7", "#5092C7", "#E1E1FE", "#FFD400", "#FA3D1D", "#FD02F5",
];
const BLACK: [f32; 3] = [0., 0., 0.];

fn frame(time: f32) -> Picture {
    PowerUp::new(&PALETTE, 0.8).picture(time, 900., 600., BLACK, 0.9)
}

fn pixel(p: &Picture, x: usize, y: usize) -> [u8; 4] {
    let at = (y * p.width + x) * 4;
    p.bgra[at..at + 4].try_into().unwrap()
}

#[test]
fn covers_the_area_with_opaque_cells() {
    let p = frame(1.4);
    assert!(p.width as f32 * p.cell >= 900. && p.height as f32 * p.cell >= 600.);
    assert_eq!(p.bgra.len(), p.width * p.height * 4);
    assert!(p.bgra.as_chunks::<4>().0.iter().all(|px| px[3] == 255));
}

#[test]
fn starts_as_the_background() {
    let p = frame(0.);
    assert!(
        p.bgra
            .as_chunks::<4>()
            .0
            .iter()
            .all(|px| *px == [0, 0, 0, 255])
    );
}

#[test]
fn pours_down_the_middle_and_leaves_the_corners() {
    let p = frame(1.4);
    let middle = pixel(&p, p.width / 2, p.height * 2 / 3);
    assert!(middle[..3].iter().any(|&c| c > 3), "{middle:?}");
    assert_eq!(pixel(&p, 0, 0), [0, 0, 0, 255]);
    assert_eq!(pixel(&p, p.width - 1, 0), [0, 0, 0, 255]);
}

#[test]
fn holds_its_last_frame() {
    assert_eq!(frame(DURATION), frame(DURATION + 2.));
    assert_ne!(frame(1.), frame(2.));
}

#[test]
fn lays_the_sweep_over_a_light_background() {
    let p = PowerUp::new(&PALETTE, 0.8).picture(1.4, 900., 600., [254. / 255., 1., 1.], 0.6);
    assert_eq!(pixel(&p, 0, 0), [255, 255, 254, 255]);
    let middle = pixel(&p, p.width / 2, p.height * 2 / 3);
    assert_ne!(middle, [255, 255, 254, 255]);
}
