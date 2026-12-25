use super::{
    edit::{gpu, ready},
    *,
};
use crate::{
    nvoc::{Ending, ErrorKind, Outcome},
    profiles::{Edit, Name},
};
use jiff::civil::DateTime;

fn target(letter: &str) -> Target {
    Target::new(&format!("GPU-{letter}")).unwrap()
}

/// GPUs A and B, with an edit of A.
fn edited() -> Monitor {
    let mut m = ready(&[&gpu(0, "a"), &gpu(1, "b")]);
    m.edit(Field::Core, "-120");
    m
}

fn both() -> Result<Info, Error> {
    info(&[&gpu(0, "a"), &gpu(1, "b")])
}

/// A write of the selected GPU, with the reading that follows it.
fn write(m: &mut Monitor, act: Act, outcome: Outcome) {
    let meant = m.target().unwrap();
    m.begin(act, &meant, at(2)).unwrap();
    m.finish(Ending { outcome, warnings: vec![] });
    m.record(both(), poll(3));
}

fn busy() -> Outcome {
    Outcome::Refused { kind: ErrorKind::Busy, error: "why".into() }
}

/// A message about the profiles of a GPU.
fn note(m: &mut Monitor, letter: &str, name: &str) {
    assert!(m.begin_filing());
    let edit = Edit::Delete(Name::new(name).unwrap());
    m.finish_filing(&target(letter), edit, Ok(()), Ok(vec![]));
}

fn titles(m: &Monitor) -> Vec<String> {
    entries(m).into_iter().map(|e| e.report.message.title).collect()
}

fn time(hour: i8, second: i8) -> DateTime {
    today().at(hour, 5, second, 0)
}

#[test]
fn keeps_the_last_20_with_the_newest_first() {
    let mut m = edited();
    assert!(entries(&m).is_empty() && m.news().is_none());
    for i in 1..=20 {
        note(&mut m, "a", &i.to_string());
    }
    let named = |i: usize| format!("“{i}” was deleted for 0: A");
    assert_eq!(titles(&m), (1..=20).rev().map(named).collect::<Vec<_>>());
    note(&mut m, "a", "21");
    assert_eq!(titles(&m), (2..=21).rev().map(named).collect::<Vec<_>>());
    let ids: Vec<_> = entries(&m).iter().map(|e| e.id).collect();
    assert!(ids.is_sorted_by(|a, b| a > b), "{ids:?}");
    m.clear_messages();
    assert!(entries(&m).is_empty());
    // Not mistaken for one that was there before.
    note(&mut m, "a", "22");
    assert!(entries(&m)[0].id > ids[0]);
}

#[test]
fn a_message_keeps_the_time_it_came() {
    let mut m = edited();
    note(&mut m, "a", "1");
    m.stamp(time(9, 7));
    note(&mut m, "a", "2");
    m.stamp(time(23, 8));
    m.stamp(time(23, 9));
    let times = |day| m.messages(day).map(|e| e.time).collect::<Vec<_>>();
    assert_eq!(times(today()), ["23:05:08", "09:05:07"]);
    assert_eq!(times(today().tomorrow().unwrap()), ["24 Dec 23:05", "24 Dec 09:05"]);
    assert_eq!(entries(&m)[0].spoken(), "23:05:08. “2” was deleted for 0: A.");
}

#[test]
fn nothing_that_happens_next_removes_a_message() {
    let mut m = edited();
    write(&mut m, Act::Apply, Outcome::Dismissed);
    note(&mut m, "a", "1");
    let before = entries(&m);
    m.edit(Field::Core, "5");
    m.select(b());
    m.edit(Field::Core, "6");
    m.discard();
    assert_eq!(entries(&m), before);
    write(&mut m, Act::Reset, Outcome::Unknown("x".into()));
    assert_eq!(entries(&m)[1..], before);
}

#[test]
fn every_message_names_its_gpu_as_the_picker_does_now() {
    let mut m = edited();
    write(&mut m, Act::Apply, Outcome::Dismissed);
    note(&mut m, "b", "1");
    let texts = |m: &Monitor| entries(m).iter().map(Entry::spoken).collect::<Vec<_>>();
    let named = |m: &Monitor, names: [&str; 2]| {
        let texts = texts(m);
        // The oldest two, since the error adds one of its own.
        let oldest = &texts[texts.len() - 2..];
        assert!(oldest.iter().zip(names).all(|(t, n)| t.contains(n)), "{texts:?}");
    };
    named(&m, ["for 1: B.", "on 0: A."]);
    m.record(info(&[&gpu(0, "b"), &gpu(1, "a")]), poll(4));
    named(&m, ["for 0: B.", "on 1: A."]);
    // That it cannot be read now has nothing to do with it.
    let error = r#"{"index":1,"name":"A","uuid":"GPU-a","error":"x"}"#;
    let reading = gpu(0, "b").replace(r#""gpu_offset_mhz""#, r#""temp_c":30,"gpu_offset_mhz""#);
    m.record(info(&[&reading, error]), poll(5));
    named(&m, ["for 0: B.", "on 1: A."]);
    // Without its number once it is gone, and the name stays when it is forgotten.
    m.record(info(&[&gpu(0, "a")]), poll(6));
    named(&m, ["for B (gone).", "on 0: A."]);
    m.record(info(&[&gpu(0, "a")]), poll(600));
    assert_eq!(m.gpus.len(), 1);
    named(&m, ["for B.", "on 0: A."]);
}

#[test]
fn only_the_newest_result_can_be_tried_again() {
    let offers = |m: &Monitor| entries(m).iter().map(|e| e.retry).collect::<Vec<_>>();
    let mut m = edited();
    write(&mut m, Act::Apply, busy());
    let first = entries(&m)[0].id;
    assert_eq!(offers(&m), [Some(Act::Apply)]);
    // Notes are no results.
    note(&mut m, "a", "1");
    assert_eq!(offers(&m), [None, Some(Act::Apply)]);
    write(&mut m, Act::Reset, busy());
    assert_eq!(offers(&m), [Some(Act::Reset), None, None]);
    // A press on what was drawn before does nothing.
    assert_eq!(m.retry(first), None);
    write(&mut m, Act::Apply, Outcome::Dismissed);
    assert_eq!(offers(&m), [None; 4]);

    let mut m = edited();
    write(&mut m, Act::Apply, busy());
    let id = entries(&m)[0].id;
    let changes: [fn(&mut Monitor); 4] = [
        |m| m.edit(Field::Core, "-130"),
        |m| m.select(b()),
        |m| m.record(failed(), poll(4)),
        |m| {
            m.begin(Act::Apply, &target("a"), at(5)).unwrap();
        },
    ];
    let restore: [fn(&mut Monitor); 3] =
        [|m| m.edit(Field::Core, "-120"), |m| m.select(a()), |m| m.record(both(), poll(5))];
    for (i, change) in changes.into_iter().enumerate() {
        change(&mut m);
        assert!(m.retry(id).is_none() && offers(&m).iter().all(Option::is_none), "{i}");
        if let Some(restore) = restore.get(i) {
            restore(&mut m);
            assert_eq!(m.retry(id), Some(Act::Apply), "{i}");
        }
    }
    m.clear_messages();
    assert_eq!(m.retry(id), None);
}

#[test]
fn a_result_that_leaves_the_state_unknown_stands_out() {
    use crate::nvoc::{Fate, Fated, Sent, Setting};
    let reported = |fate| {
        let one = Fated { setting: Setting::GpuOffset, sent: Sent::Offset(-120), fate };
        Outcome::Reported { settings: vec![one], problem: None }
    };
    let cases = [
        (Outcome::Unknown("x".into()), true),
        (reported(Fate::Unreported), true),
        (reported(Fate::Failed("no".into())), false),
        (reported(Fate::Applied { watts: None }), false),
        (Outcome::Dismissed, false),
        (busy(), false),
    ];
    for (outcome, expected) in cases {
        let mut m = edited();
        let text = format!("{outcome:?}");
        write(&mut m, Act::Apply, outcome);
        assert_eq!(newest(&m).unsure, expected, "{text}");
        note(&mut m, "a", "1");
        assert_eq!(entries(&m)[1].report.unsure, expected);
    }
    // A preview changes nothing.
    let mut m = edited();
    m.begin(Act::Preview, &target("a"), at(2)).unwrap();
    m.finish(Ending { outcome: Outcome::Unknown("x".into()), warnings: vec![] });
    assert!(!newest(&m).unsure);
}

#[test]
fn a_read_error_is_a_state_and_one_message_once_it_is_over() {
    let mut m = edited();
    let mut heard = vec![];
    for second in 4..40 {
        m.record(failed(), poll(second));
        assert!(entries(&m).is_empty());
        let status = m.status(at(second)).unwrap();
        assert_eq!((status.severity, status.busy), (Severity::Error, false));
        assert!(status.text.contains(&format!("Last reading {} s ago.", second - 1)));
        heard.push(status.spoken);
    }
    heard.dedup();
    assert_eq!(heard, ["nvoc could not read the GPUs. nvoc: driver not loaded."]);
    m.record(both(), poll(40));
    assert_eq!(m.status(at(40)), None);
    assert_eq!(titles(&m), ["No readings of 0: A for 39 s"]);
    let detail = "The first error was “nvoc could not read the GPUs. nvoc: driver not loaded.” The \
                  readings came back.";
    assert_eq!(newest(&m).message.detail, detail);
    m.record(both(), poll(41));
    assert_eq!(entries(&m).len(), 1);
}

#[test]
fn readings_that_fail_again_and_again_push_nothing_out() {
    let mut m = edited();
    write(&mut m, Act::Apply, busy());
    let mut second = 4;
    let mut flap = |m: &mut Monitor| {
        m.record(failed(), poll(second));
        m.record(both(), poll(second + 1));
        second += 2;
    };
    flap(&mut m);
    m.stamp(time(9, 1));
    let news = m.news().unwrap().text.to_owned();
    let id = entries(&m)[0].id;
    for _ in 0..30 {
        flap(&mut m);
    }
    m.stamp(time(9, 2));
    let expected =
        ["No readings of 0: A 31 times, the last time for 2 s", "Apply failed: the GPU was busy"];
    assert_eq!(titles(&m), expected);
    // It is the same message, so it is not announced again and does not scroll the list.
    let again = m.news().unwrap();
    assert_eq!((again.id, again.text), (id, news.as_str()));
    assert_eq!(entries(&m)[0].time, "09:05:02");
    assert_eq!(entries(&m)[1].retry, Some(Act::Apply));
    // After something else it is a new one.
    note(&mut m, "a", "1");
    flap(&mut m);
    assert_eq!(titles(&m)[..2], ["No readings of 0: A for 2 s", "“1” was deleted for 0: A"]);
}

#[test]
fn a_read_error_belongs_to_the_gpu_on_screen() {
    let error = r#"{"index":0,"name":"A","uuid":"GPU-a","error":"lost"}"#;
    let broken = || info(&[error, &gpu(1, "b")]);
    let mut m = edited();
    m.record(broken(), poll(4));
    assert!(status(&m, 4).starts_with("nvoc cannot read this GPU. Last reading "));
    m.select(b());
    assert_eq!(m.status(at(4)), None);
    m.record(broken(), poll(5));
    m.record(both(), poll(6));
    assert!(entries(&m).is_empty());
    // It goes on when the GPU is selected again.
    m.record(broken(), poll(7));
    m.select(a());
    assert!(status(&m, 8).contains("Last reading 2 s ago."));
    m.record(broken(), poll(8));
    m.record(both(), poll(9));
    assert_eq!(titles(&m), ["No readings of 0: A for 3 s"]);
    // One that could never be read has nothing to come back.
    let mut m = monitor([info(&[&unreadable(0, "A")]), info(&[A])]);
    assert!(entries(&m).is_empty());
    // The controls stay where they are, however long it takes.
    m.record(failed(), poll(9000));
    assert!(m.has_readings() && m.ready());
    assert!(status(&m, 9000).contains("Last reading 2 h ago."));
}

#[test]
fn waiting_matters_more_than_a_read_error_and_that_more_than_the_notice() {
    let mut m = edited();
    m.begin(Act::Apply, &target("a"), at(2)).unwrap();
    m.record(failed(), poll(3));
    assert_eq!(status(&m, 3), "Waiting for the password or for nvoc…");
    assert!(m.status(at(3)).unwrap().busy && entries(&m).is_empty());
    m.finish(Ending { outcome: Outcome::Dismissed, warnings: vec![] });
    m.record(both(), poll(4));
    // The result is on top.
    assert_eq!(
        titles(&m),
        ["Apply cancelled: the password prompt was closed", "No readings of 0: A for 3 s"]
    );

    m.record_check(Err(too_old()), at(5));
    assert!(status(&m, 5).starts_with("This nvoc cannot change settings. "));
    m.record(failed(), poll(6));
    assert!(status(&m, 6).starts_with("nvoc could not read the GPUs. "));
}

#[test]
fn new_messages_are_announced_with_all_they_say() {
    let mut m = edited();
    write(&mut m, Act::Apply, Outcome::Unknown("It broke".into()));
    let news = m.news().unwrap();
    assert_eq!(news.severity, Severity::Error);
    let text = "It is not known what Apply changed on 0: A. nvoc gave no usable result. It broke. \
                The GPU was read again afterwards.";
    assert_eq!(news.text, text);
    // A new number of the GPU is no news.
    m.record(info(&[&gpu(0, "b"), &gpu(1, "a")]), poll(4));
    assert_eq!(m.news().unwrap().text, text);
    assert!(titles(&m)[0].ends_with("on 1: A"));
}

#[test]
fn a_load_stays_true_after_what_follows() {
    let mut m = edited();
    let settings = crate::profiles::Values { core_offset_mhz: Some(50), ..Default::default() };
    let name = Name::new("Quiet").unwrap();
    let profile = crate::profiles::Profile { name: name.clone(), settings };
    m.shelve(&target("a"), Ok(vec![profile]));
    m.pick(&name);
    m.load();
    let text = entries(&m)[0].spoken();
    for lasting in ["was loaded", "did not change the GPU", "replaced your changes", "0: A"] {
        assert!(text.contains(lasting), "{text}");
    }
    assert!(!text.contains("yet"), "{text}");
    write(&mut m, Act::Apply, Outcome::Dismissed);
    assert_eq!(entries(&m)[1].spoken(), text);
}

fn unknown() -> Outcome {
    Outcome::Unknown("x".into())
}

/// Every setting that a reset sends, or without the last `less` of them.
fn reset(less: usize) -> Outcome {
    use crate::nvoc::{Fate, Fated, Sent, Setting};
    let all = [Setting::GpuClocks, Setting::MemClocks, Setting::GpuOffset, Setting::PowerLimit];
    let fate = |i| match i < all.len() - less {
        true => Fate::Applied { watts: None },
        false => Fate::Failed("no".into()),
    };
    let one = |(i, setting)| Fated { setting, sent: Sent::Default, fate: fate(i) };
    Outcome::Reported { settings: all.into_iter().enumerate().map(one).collect(), problem: None }
}

/// The letters of the GPUs with an unknown result, the newest first.
fn unsure(m: &Monitor) -> Vec<char> {
    let entries = entries(m).into_iter().filter(|e| e.report.unsure);
    entries.map(|e| e.report.message.title.chars().last().unwrap()).collect()
}

#[test]
fn an_unknown_result_is_not_pushed_out() {
    let mut m = edited();
    write(&mut m, Act::Apply, unknown());
    write(&mut m, Act::Apply, unknown());
    m.select(b());
    write(&mut m, Act::Reset, unknown());
    m.select(a());
    assert_eq!(unsure(&m), ['B', 'A', 'A']);
    let kept: Vec<_> = entries(&m).iter().take(2).map(|e| e.id).collect();
    for i in 1..=60 {
        note(&mut m, "a", &i.to_string());
        assert!(entries(&m).len() <= 20);
    }
    // The newest of each GPU stays, below everything that is newer.
    let left = entries(&m);
    assert_eq!((left.len(), unsure(&m)), (20, vec!['B', 'A']));
    assert_eq!(left[18..].iter().map(|e| e.id).collect::<Vec<_>>(), kept);
    let named = |i: usize| format!("“{i}” was deleted for 0: A");
    assert_eq!(titles(&m)[..18], (43..=60).rev().map(named).collect::<Vec<_>>());
    // A newer one takes over.
    write(&mut m, Act::Apply, unknown());
    note(&mut m, "a", "61");
    assert_eq!((entries(&m).len(), unsure(&m)), (20, vec!['A', 'B']));
    assert!(!entries(&m).iter().any(|e| e.id == kept[1]));
    m.clear_messages();
    assert!(entries(&m).is_empty());
}

#[test]
fn a_full_reset_makes_the_state_of_its_gpu_known_again() {
    let lost = || {
        let mut m = edited();
        write(&mut m, Act::Apply, unknown());
        m.select(b());
        write(&mut m, Act::Reset, unknown());
        m
    };
    let mut m = lost();
    let before = titles(&m);
    write(&mut m, Act::Reset, reset(0));
    // Only the highlight goes, and only for that GPU.
    assert_eq!((unsure(&m), &titles(&m)[1..]), (vec!['A'], &before[..]));
    for i in 1..=20 {
        note(&mut m, "a", &i.to_string());
    }
    assert_eq!((entries(&m).len(), unsure(&m)), (20, vec!['A']));
    assert!(!titles(&m).contains(&before[0]));
    // What is unknown after that is so.
    write(&mut m, Act::Reset, unknown());
    assert_eq!(unsure(&m), ['B', 'A']);

    let apply = |outcome| {
        let Outcome::Reported { settings, .. } = reset(0) else { panic!() };
        match outcome {
            "problem" => Outcome::Reported { settings, problem: Some("x".into()) },
            _ => Outcome::Reported { settings: vec![], problem: None },
        }
    };
    let not_full = [reset(1), reset(4), apply("problem"), apply("none"), Outcome::Dismissed];
    for outcome in not_full {
        let (mut m, text) = (lost(), format!("{outcome:?}"));
        write(&mut m, Act::Reset, outcome);
        assert_eq!(unsure(&m), ['B', 'A'], "{text}");
    }
    let mut m = lost();
    m.edit(Field::Core, "7");
    write(&mut m, Act::Apply, reset(0));
    assert_eq!(unsure(&m), ['B', 'A']);
}

/// Puts a profile on the shelf and loads it.
fn load(m: &mut Monitor, letter: &str, name: &str, core: i64) {
    use crate::profiles::{Profile, Values};
    let settings = Values { core_offset_mhz: Some(core), ..Default::default() };
    let name = Name::new(name).unwrap();
    m.shelve(&target(letter), Ok(vec![Profile { name: name.clone(), settings }]));
    m.pick(&name);
    m.load();
}

#[test]
fn a_load_replaces_the_load_before_it() {
    let mut m = edited();
    write(&mut m, Act::Apply, Outcome::Dismissed);
    let mut ids = vec![];
    for i in 1..=25 {
        load(&mut m, "a", &i.to_string(), -i);
        assert_eq!(entries(&m).len(), 2);
        ids.push(m.news().unwrap().id);
        assert!(m.news().unwrap().text.starts_with(&format!("“{i}” was loaded")));
    }
    // Each one is news, so it is announced and scrolls the list to the top.
    assert!(ids.is_sorted_by(|a, b| a < b), "{ids:?}");
    // One that is not the newest message any more stays, and so does that of another GPU.
    note(&mut m, "a", "x");
    load(&mut m, "a", "y", -1);
    m.select(b());
    load(&mut m, "b", "z", -1);
    let expected = [
        "“z” was loaded into the controls for 1: B",
        "“y” was loaded into the controls for 0: A",
        "“x” was deleted for 0: A",
        "“25” was loaded into the controls for 0: A",
    ];
    assert_eq!(titles(&m)[..4], expected);
}

#[test]
fn a_read_error_is_told_with_what_was_wrong_first() {
    let reading = gpu(0, "a").replace(r#""gpu_offset_mhz""#, r#""temp_c":30,"gpu_offset_mhz""#);
    let good = || info(&[&reading, &gpu(1, "b")]);
    let lost = r#"{"index":0,"name":"A","uuid":"GPU-a","error":"GPU is lost"}"#;
    let gone = || info(&[&gpu(1, "b")]);
    let cases = [
        (failed(), "nvoc could not read the GPUs. nvoc: driver not loaded."),
        (Err(Error::TimedOut(at(10))), "nvoc does not answer. It was stopped after 10 s."),
        (info(&[]), "nvoc did not list this GPU."),
    ];
    let first = |readings: Vec<Result<Info, Error>>| {
        let mut m = monitor([good()]);
        for (second, reading) in (2..).zip(readings.into_iter().chain([good()])) {
            m.record(reading, poll(second));
        }
        assert_eq!(entries(&m).len(), 1);
        newest(&m).message.detail
    };
    let told = |reason: &str| format!("The first error was “{reason}” The readings came back.");
    for (fail, reason) in cases {
        assert_eq!(first(vec![fail, info(&[lost, &gpu(1, "b")]), gone()]), told(reason));
    }
    assert_eq!(first(vec![info(&[lost]), failed()]), told("nvoc: GPU is lost."));
}

#[test]
fn clear_during_a_read_error_leaves_the_error() {
    let mut m = edited();
    note(&mut m, "a", "1");
    m.record(failed(), poll(4));
    m.record(both(), poll(5));
    m.record(failed(), poll(6));
    let before = m.status(at(7));
    m.clear_messages();
    assert!(entries(&m).is_empty() && m.news().is_none());
    assert_eq!(m.status(at(7)), before);
    m.record(Err(Error::TimedOut(at(5))), poll(8));
    m.record(both(), poll(9));
    // Still from the last reading and with its first error, but the cleared one does not count.
    assert_eq!(titles(&m), ["No readings of 0: A for 4 s"]);
    assert!(newest(&m).message.detail.contains("driver not loaded"));
}
