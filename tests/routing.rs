use edrum_midi_adapter::{Blend, Config, Engine, Pad, Rule};

fn config() -> Config {
    Config {
        devices: [
            ("kit".to_owned(), "Kit Input".to_owned()),
            ("aux".to_owned(), "Aux Input".to_owned()),
        ]
        .into(),
        pads: vec![
            Pad {
                id: "ride".into(),
                source: "kit".into(),
                channel: 10,
                note: 51,
                x: 100,
                y: 100,
                r: 40,
                cymbal: true,
            },
            Pad {
                id: "aux".into(),
                source: "aux".into(),
                channel: 10,
                note: 51,
                x: 200,
                y: 100,
                r: 40,
                cymbal: false,
            },
        ],
        profiles: [(
            "practice".to_owned(),
            [
                (
                    "ride".to_owned(),
                    Rule {
                        note: 60,
                        blend: Some(Blend {
                            cc: 4,
                            start: 20,
                            end: 100,
                            note: 61,
                        }),
                    },
                ),
                (
                    "aux".to_owned(),
                    Rule {
                        note: 60,
                        blend: None,
                    },
                ),
            ]
            .into(),
        )]
        .into(),
        active: "practice".into(),
    }
}

fn process(engine: &mut Engine, source: &str, message: &[u8]) -> Vec<[u8; 3]> {
    let mut output = Vec::new();
    engine.process(source, message, |event| output.push(event));
    output
}

fn released_notes(mut events: Vec<[u8; 3]>) -> Vec<u8> {
    events.sort_by_key(|event| event[1]);
    events
        .iter()
        .map(|event| {
            assert!(
                event[0] == 0x89 || (event[0] == 0x99 && event[2] == 0),
                "expected a channel 10 note release, got {event:?}"
            );
            event[1]
        })
        .collect()
}

#[test]
fn only_matching_source_channel_and_cc_affect_the_blend() {
    let mut engine = Engine::new(&config()).unwrap();

    for (source, message) in [
        ("aux", [0xb9, 4, 127]),
        ("kit", [0xb8, 4, 127]),
        ("kit", [0xb9, 5, 127]),
    ] {
        assert!(process(&mut engine, source, &message).is_empty());
    }
    for (source, message) in [
        ("unknown", [0x99, 51, 100]),
        ("kit", [0x98, 51, 100]),
        ("kit", [0x99, 52, 100]),
    ] {
        assert!(process(&mut engine, source, &message).is_empty());
    }

    assert_eq!(
        process(&mut engine, "kit", &[0x99, 51, 100]),
        [[0x99, 60, 100]]
    );
    assert_eq!(
        released_notes(process(&mut engine, "kit", &[0x89, 51, 18])),
        [60]
    );

    assert!(process(&mut engine, "kit", &[0xb9, 4, 127]).is_empty());
    assert_eq!(
        process(&mut engine, "kit", &[0x99, 51, 100]),
        [[0x99, 61, 100]]
    );
}

#[test]
fn release_uses_the_original_hit_even_after_the_controller_moves() {
    let mut engine = Engine::new(&config()).unwrap();

    for (position, velocity, expected) in [
        (40, 100, vec![[0x99, 60, 84], [0x99, 61, 16]]),
        (60, 101, vec![[0x99, 60, 50], [0x99, 61, 51]]),
        (99, 1, vec![[0x99, 61, 1]]),
    ] {
        assert!(process(&mut engine, "kit", &[0xb9, 4, position]).is_empty());
        let mut hit = process(&mut engine, "kit", &[0x99, 51, velocity]);
        hit.sort_by_key(|event| event[1]);
        assert_eq!(hit, expected);

        assert!(process(&mut engine, "kit", &[0xb9, 4, 0]).is_empty());
        let notes: Vec<_> = expected.iter().map(|event| event[1]).collect();
        assert_eq!(
            released_notes(process(&mut engine, "kit", &[0x99, 51, 0])),
            notes
        );
        assert!(process(&mut engine, "kit", &[0x89, 51, 0]).is_empty());
    }
}

#[test]
fn releasing_one_pad_keeps_a_shared_output_note_live() {
    let mut engine = Engine::new(&config()).unwrap();

    process(&mut engine, "kit", &[0xb9, 4, 60]);
    let mut kit_hit = process(&mut engine, "kit", &[0x99, 51, 100]);
    kit_hit.sort_by_key(|event| event[1]);
    assert_eq!(kit_hit, [[0x99, 60, 50], [0x99, 61, 50]]);
    let aux_hit = process(&mut engine, "aux", &[0x99, 51, 100]);
    assert_eq!(aux_hit, [[0x99, 60, 100]]);

    assert_eq!(
        released_notes(process(&mut engine, "kit", &[0x89, 51, 0])),
        [61]
    );
    assert_eq!(
        released_notes(process(&mut engine, "aux", &[0x89, 51, 0])),
        [60, 60]
    );
}

#[test]
fn retrigger_retires_old_articulations_and_flush_releases_remaining_ones() {
    let mut engine = Engine::new(&config()).unwrap();

    assert_eq!(
        process(&mut engine, "kit", &[0x99, 51, 100]),
        [[0x99, 60, 100]]
    );
    process(&mut engine, "kit", &[0xb9, 4, 100]);
    let retrigger = process(&mut engine, "kit", &[0x99, 51, 90]);
    assert_eq!(retrigger.len(), 2);
    assert_eq!(released_notes(vec![retrigger[0]]), [60]);
    assert_eq!(retrigger[1], [0x99, 61, 90]);

    process(&mut engine, "kit", &[0xb9, 4, 60]);
    process(&mut engine, "kit", &[0x99, 51, 100]);
    process(&mut engine, "aux", &[0x99, 51, 100]);
    let mut flushed = Vec::new();
    engine.flush(|event| flushed.push(event));
    assert_eq!(released_notes(flushed), [60, 60, 61]);
    engine.flush(|event| panic!("second flush emitted {event:?}"));
    assert!(process(&mut engine, "kit", &[0x89, 51, 0]).is_empty());
}

#[test]
fn validation_rejects_ambiguous_selectors_and_zero_width_blends() {
    let mut invalid = config();
    invalid.pads[1].source = invalid.pads[0].source.clone();
    assert!(invalid.validate().is_err());

    let mut invalid = config();
    let blend = invalid
        .profiles
        .get_mut("practice")
        .unwrap()
        .get_mut("ride")
        .unwrap()
        .blend
        .as_mut()
        .unwrap();
    blend.end = blend.start;
    assert!(Engine::new(&invalid).is_err());
}
