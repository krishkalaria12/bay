use bay_runtime::sidebar_motion::{Resize, SLIDE_SECONDS, Slide, rubber_band, unstretch};

#[test]
fn slide_reversal_starts_from_displayed_position_and_uses_full_duration() {
    let mut slide = Slide::new(1.);
    slide.set_target(0., 1., false);
    let halfway = slide.value(1. + SLIDE_SECONDS / 2.);
    assert!((halfway - 0.125).abs() < 1e-9);
    slide.set_target(1., 1. + SLIDE_SECONDS / 2., false);
    assert!((slide.value(1. + SLIDE_SECONDS / 2.) - halfway).abs() < 1e-9);
    assert!(slide.moving(1. + SLIDE_SECONDS));
    assert!(!slide.moving(1. + SLIDE_SECONDS * 1.5));
    assert_eq!(slide.value(2.), 1.);
}

#[test]
fn reduce_motion_finishes_an_in_progress_slide_immediately() {
    let mut slide = Slide::new(0.);
    slide.set_target(1., 1., false);
    slide.set_target(1., 1.05, true);
    assert_eq!(slide.value(1.05), 1.);
    assert!(!slide.moving(1.05));
}

#[test]
fn elastic_resize_can_be_grabbed_again_without_a_jump() {
    for width in [90., 150., 228., 410., 500.] {
        let shown = rubber_band(width);
        assert!((unstretch(shown) - width).abs() < 1e-9);
        assert!((124. ..436.).contains(&shown));
    }
}

#[test]
fn resize_settles_with_back_overshoot_and_finishes_on_the_saved_limit() {
    let resize = Resize::new(430., 1.);
    assert_eq!(resize.value(1.), 430.);
    assert!(resize.value(1.20) < 400.);
    assert_eq!(resize.value(1.26), 400.);
    assert_eq!(resize.target(), 400.);
    assert!(!resize.moving(1.26));
}
