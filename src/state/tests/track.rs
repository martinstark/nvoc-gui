use super::{
    edit::{gpu, ready, set, settings},
    *,
};
use crate::nvoc::Settings;

fn track(stock: i64, applied: f64, value: f64) -> Track {
    Track::new(-100..=100, value, applied, stock)
}

#[test]
fn only_the_difference_is_a_change() {
    // Places on a slider from -100 to 100.
    let at = |(from, to): (f32, f32)| (from * 200. - 100., to * 200. - 100.);
    for (stock, applied, value, fill, change) in [
        // At rest.
        (0, 0., 0., None, None),
        (0, 40., 40., Some((0., 40.)), None),
        (0, -40., -40., Some((-40., 0.)), None),
        (50, 20., 20., Some((20., 50.)), None),
        // Further from stock, and closer to it.
        (0, 20., 60., Some((0., 20.)), Some((20., 60.))),
        (0, -20., -60., Some((-20., 0.)), Some((-60., -20.))),
        (0, 60., 20., Some((0., 20.)), Some((20., 60.))),
        (0, -60., -20., Some((-20., 0.)), Some((-60., -20.))),
        // From stock, to stock, and past it.
        (0, 0., 60., None, Some((0., 60.))),
        (0, 0., -60., None, Some((-60., 0.))),
        (0, 60., 0., None, Some((0., 60.))),
        (0, -20., 60., None, Some((-20., 60.))),
        (0, 20., -60., None, Some((-60., 20.))),
        // Without a stock value in the range, from the end next to it.
        (-300, 20., 20., Some((-100., 20.)), None),
        (300, 20., 60., Some((60., 100.)), Some((20., 60.))),
        (300, 60., 20., Some((60., 100.)), Some((20., 60.))),
        (-300, -100., 0., None, Some((-100., 0.))),
        // What is outside stands at the end.
        (0, 250., 250., Some((0., 100.)), None),
        (0, 250., 50., Some((0., 50.)), Some((50., 100.))),
        (0, 250., 100., Some((0., 100.)), None),
        // Fractions.
        (0, 12.5, 12.5, Some((0., 12.5)), None),
        (0, 12.5, 13., Some((0., 12.5)), Some((12.5, 13.))),
    ] {
        let track = track(stock, applied, value);
        let near = |a: Option<(f32, f32)>, b: Option<(f32, f32)>| match (a.map(at), b) {
            (Some(a), Some(b)) => (a.0 - b.0).abs() < 0.001 && (a.1 - b.1).abs() < 0.001,
            (a, b) => a.is_none() && b.is_none(),
        };
        assert!(near(track.fill(), fill), "{stock} {applied} {value}: {:?}", track.fill());
        assert!(near(track.change(), change), "{stock} {applied} {value}: {:?}", track.change());
        assert_eq!(track.applied_mark().is_some(), change.is_some());
        assert_eq!(track.stock_mark().is_some(), stock.abs() <= 100);
    }
}

/// Drags the slider of a GPU to `value` and returns what the input says.
fn drag(m: &mut Monitor, field: Field, value: f64, width: f32) -> String {
    let range = m.slider(field).unwrap().range;
    let at = (value - *range.start() as f64) / (range.end() - range.start()) as f64;
    m.drag(field, at as f32, width);
    assert_eq!(m.slider(field).unwrap().value.to_string(), m.text(field));
    m.text(field)
}

#[test]
fn the_mouse_moves_sliders_in_round_steps() {
    let gpu = set(&gpu(0, "a"), "gpu_offset_mhz", "856");
    let mut m = ready(&[&set(&gpu, "power_limit_w", "520")]);
    // As wide as in the smallest window without stacked rows, and in a wide one.
    for width in [165., 332., 900.] {
        for (value, expected) in [
            (302., "300"),
            (303., "305"),
            (-497.6, "-500"),
            (-302., "-300"),
            (1000., "1000"),
            (1200., "1000"),
            (-1000., "-1000"),
            (999., "1000"),
        ] {
            assert_eq!(drag(&mut m, Field::Core, value, width), expected, "{value} {width}");
        }
        for (value, expected) in [(2010., "2000"), (2013., "2025"), (-1990., "-2000")] {
            assert_eq!(drag(&mut m, Field::Memory, value, width), expected, "{value} {width}");
        }
        for (value, expected) in [(69.4, "69"), (95.6, "96"), (104.6, "105"), (99.4, "99")] {
            assert_eq!(drag(&mut m, Field::Power, value, width), expected, "{value} {width}");
        }
    }
    // What is shown is what is sent.
    m.discard();
    drag(&mut m, Field::Core, 302., 332.);
    assert_eq!(settings(&m), Some(Settings { core_mhz: Some(300), ..Settings::default() }));
}

#[test]
fn the_ends_are_reached_even_if_they_are_not_round() {
    let gpu = set(&gpu(0, "a"), "gpu_offset_min_mhz", "-1003");
    let mut m = ready(&[&set(&gpu, "gpu_offset_max_mhz", "1002")]);
    for (value, expected) in
        [(1002., "1002"), (1000., "1000"), (-1003., "-1003"), (-1001., "-1000")]
    {
        assert_eq!(drag(&mut m, Field::Core, value, 332.), expected);
    }
}

#[test]
fn the_handle_catches_at_the_stock_and_the_applied_value() {
    let mut m = ready(&[&set(&gpu(0, "a"), "gpu_offset_mhz", "856")]);
    // One pixel is 6 MHz here, and 2 there.
    for (width, near, far) in [(333.3, 34., 40.), (1000., 11., 15.)] {
        for side in [-1., 1.] {
            m.edit(Field::Core, "300");
            assert_eq!(drag(&mut m, Field::Core, 856. + side * near, width), "856");
            assert!(!m.can_discard() && !m.differs(Field::Core));
            assert_ne!(drag(&mut m, Field::Core, 856. + side * far, width), "856");
            assert!(m.differs(Field::Core));
            assert_eq!(drag(&mut m, Field::Core, side * near, width), "0");
            assert_ne!(drag(&mut m, Field::Core, side * far, width), "0");
        }
    }
    // The nearer one, if both are near.
    let mut m = ready(&[&set(&gpu(0, "a"), "gpu_offset_mhz", "12")]);
    assert_eq!(drag(&mut m, Field::Core, 4., 332.), "0");
    assert_eq!(drag(&mut m, Field::Core, 8., 332.), "12");
    // Outside the range there is nothing to be caught by.
    let gpu = set(&gpu(0, "a"), "gpu_offset_min_mhz", "10");
    assert_eq!(drag(&mut ready(&[&gpu]), Field::Core, 11., 332.), "10");
}

#[test]
fn a_mouse_at_an_end_gets_the_end() {
    for (applied, end) in [(5900, 6000), (5999, 6000), (-1900, -2000), (-1999, -2000)] {
        let mut m = ready(&[&set(&gpu(0, "a"), "mem_offset_mhz", &applied.to_string())]);
        let beyond = f64::from(end) * 1.5;
        for to in [f64::from(end), beyond] {
            assert_eq!(drag(&mut m, Field::Memory, to, 332.), end.to_string(), "{applied}");
        }
        // Next to it, the applied value is still there.
        assert_eq!(drag(&mut m, Field::Memory, applied.into(), 332.), applied.to_string());
        assert!(!m.differs(Field::Memory));
    }
    // So for the stock value, which is right at the low end here.
    let mut m = ready(&[&set(&gpu(0, "a"), "mem_offset_min_mhz", "-20")]);
    assert_eq!(drag(&mut m, Field::Memory, -20., 332.), "-20");
}

#[test]
fn wide_steps_do_not_catch() {
    // One percent is 9 pixels wide, one MHz 3.3.
    let gpu = set(&gpu(0, "a"), "gpu_offset_min_mhz", "-50");
    let gpu = set(&set(&gpu, "gpu_offset_max_mhz", "50"), "gpu_offset_mhz", "12");
    let mut m = ready(&[&set(&gpu, "power_limit_w", "520")]);
    for percent in 69..=105 {
        assert_eq!(drag(&mut m, Field::Power, percent.into(), 332.), percent.to_string());
    }
    for (value, expected) in
        [(3., "5"), (9., "10"), (11.6, "12"), (14., "15"), (2., "0"), (-2., "0")]
    {
        assert_eq!(drag(&mut m, Field::Core, value, 332.), expected, "{value}");
    }
    assert_eq!(drag(&mut m, Field::Core, 11.6, 332.), "12");
    assert!(!m.differs(Field::Core));
}

#[test]
fn a_blocked_slider_does_not_move() {
    let mut m = ready(&[&gpu(0, "a")]);
    m.record(failed(), poll(2));
    m.drag(Field::Core, 0.9, 332.);
    m.record(info(&[&gpu(0, "a")]), poll(3));
    assert!(!m.can_discard());
}

#[test]
fn a_change_says_from_what_to_what() {
    let lock = |json: &str| set(&gpu(0, "a"), "gpu_clock_lock", json);
    for (gpu, expected) in [
        (gpu(0, "a"), "200–2860 → 300–2860 MHz"),
        (lock(r#"{"state":"unlocked"}"#), "Unlocked → 300–2860 MHz"),
        (lock("null"), "300–2860 MHz"),
    ] {
        let mut m = ready(&[&gpu]);
        m.edit(Field::MinClock, "300");
        m.edit(Field::MaxClock, "2860");
        assert!(matches!(m.hint(Row::Clocks), Hint::Pending(t) if t.short == expected));
        // Only the clock that differs is highlighted.
        let same = m.gpu().unwrap().gpu_clock_lock
            == ready(&[&super::edit::gpu(0, "a")]).gpu().unwrap().gpu_clock_lock;
        assert_eq!([Field::MinClock, Field::MaxClock].map(|f| m.differs(f)), [true, !same]);
    }
    let mut m = ready(&[&set(&gpu(0, "a"), "gpu_offset_mhz", "null")]);
    m.edit(Field::Core, "50");
    assert_eq!(m.hint(Row::Slider(Field::Core)), Hint::Pending("+50 MHz".into()));
    let mut m = ready(&[&set(&gpu(0, "a"), "power_limit_w", "null")]);
    m.edit(Field::Power, "90");
    assert_eq!(m.hint(Row::Slider(Field::Power)), Hint::Pending("100% → 90% (517 W)".into()));
}

#[test]
fn the_button_says_how_many_settings_are_sent() {
    let text = |m: &Monitor| Act::Apply.counted(m.count());
    let mut m = ready(&[&gpu(0, "a")]);
    assert_eq!(text(&m), "Apply");
    m.edit(Field::Core, "160");
    assert_eq!(text(&m), "Apply 1 change");
    assert_eq!(m.spoken_summary(), "1 change, not applied. The clock lock is not sent.");
    m.edit(Field::MinClock, "300");
    m.edit(Field::MaxClock, "2000");
    assert_eq!(text(&m), "Apply 2 changes");
    assert_eq!(m.spoken_summary(), "2 changes, not applied.");
    // Nothing is sent until this is corrected.
    m.edit(Field::Power, "x");
    assert_eq!(
        (text(&m).as_str(), m.summary().as_str()),
        ("Apply", "Correct the power limit first.")
    );
    assert_eq!(m.spoken_summary(), m.summary());
    m.edit(Field::Power, "100");
    m.record(failed(), poll(2));
    assert_eq!(text(&m), "Apply");
}

#[test]
fn the_clock_lock_says_only_what_is_known() {
    let locked = r#"{"state":"locked","min_mhz":200,"max_mhz":2860}"#;
    let cases = [
        (locked, "Only Reset can unlock", "This is what nvoc last applied", "last applied by nvoc"),
        (r#"{"state":"unlocked"}"#, "Enter both", "nvoc last unlocked", "last applied by nvoc"),
        (r#"{"state":"frozen"}"#, "Enter both", "nvoc has no record", "nvoc has no record"),
        ("null", "Enter both", "nvoc has no record", "nvoc has no record"),
    ];
    for (lock, short, full, note) in cases {
        let m = ready(&[&set(&gpu(0, "a"), "gpu_clock_lock", lock)]);
        let Hint::Plain(hint) = m.hint(Row::Clocks) else { panic!() };
        assert!(hint.short.starts_with(short) && hint.full.starts_with(&hint.short), "{hint:?}");
        assert!(hint.full.contains(full) && hint.full.contains("read"), "{hint:?}");
        assert_eq!(hint.full.contains("Only Reset"), lock == locked);
        let (_, setting) = m.settings().find(|(row, _)| *row == Row::Clocks).unwrap();
        assert!(setting.summary().full.contains(note), "{:?}", setting.summary());
    }
    // Nothing is known about the record without a reading.
    let mut m = ready(&[&gpu(0, "a")]);
    m.record(failed(), poll(2));
    let (_, setting) = m.settings().find(|(row, _)| *row == Row::Clocks).unwrap();
    assert_eq!(setting.summary(), "n/a".into());
}
