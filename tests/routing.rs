use edrum_midi_adapter::{Blend, Config, Curve, Engine, Middle, Pad, Rule};

fn config() -> Config {
    Config {
        passthrough: false,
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
                            curve: Curve::Smoothstep,
                            middle: None,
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
fn passthrough_respects_mapped_and_muted_pads_and_forwards_expression() {
    let mut config = config();
    config.passthrough = true;
    config.profiles.get_mut("practice").unwrap().remove("aux");
    let mut engine = Engine::new(&config).unwrap();

    for message in [[0xb9, 4, 127], [0xb9, 11, 83], [0xa9, 52, 73]] {
        assert_eq!(process(&mut engine, "kit", &message), [message]);
        assert!(process(&mut engine, "unknown", &message).is_empty());
    }

    assert_eq!(
        process(&mut engine, "kit", &[0x99, 51, 103]),
        [[0x99, 61, 103]]
    );
    assert_eq!(
        released_notes(process(&mut engine, "kit", &[0x89, 51, 15])),
        [61]
    );
    for message in [[0x99, 51, 103], [0x89, 51, 15]] {
        assert!(process(&mut engine, "aux", &message).is_empty());
        assert!(process(&mut engine, "unknown", &message).is_empty());
    }
    assert_eq!(
        process(&mut engine, "kit", &[0x98, 51, 103]),
        [[0x98, 51, 103]]
    );
}

#[test]
fn choke_follows_original_mapped_strike_and_leaves_unmapped_pressure_raw() {
    let mut config = config();
    config.passthrough = true;
    config.profiles.get_mut("practice").unwrap().remove("aux");
    let mut engine = Engine::new(&config).unwrap();
    let choke = [0xa9, 51, 96];

    assert!(process(&mut engine, "kit", &choke).is_empty());
    process(&mut engine, "kit", &[0xb9, 4, 60]);
    let mut hits = process(&mut engine, "kit", &[0x99, 51, 100]);
    hits.sort_by_key(|event| event[1]);
    assert_eq!(hits, [[0x99, 60, 50], [0x99, 61, 50]]);

    process(&mut engine, "kit", &[0xb9, 4, 0]);
    let mut mapped_choke = process(&mut engine, "kit", &choke);
    mapped_choke.sort_by_key(|event| event[1]);
    assert_eq!(mapped_choke, [[0xa9, 60, 96], [0xa9, 61, 96]]);
    assert!(process(&mut engine, "aux", &choke).is_empty());
    assert_eq!(
        process(&mut engine, "kit", &[0xa9, 52, 96]),
        [[0xa9, 52, 96]]
    );

    assert_eq!(
        released_notes(process(&mut engine, "kit", &[0x89, 51, 0])),
        [60, 61]
    );
    assert!(process(&mut engine, "kit", &choke).is_empty());
}

#[test]
fn passthrough_notes_share_output_owners_and_are_released_on_flush() {
    let mut config = config();
    config.passthrough = true;
    let mut engine = Engine::new(&config).unwrap();

    assert_eq!(
        process(&mut engine, "kit", &[0x99, 60, 96]),
        [[0x99, 60, 96]]
    );
    assert_eq!(
        process(&mut engine, "aux", &[0x99, 51, 77]),
        [[0x99, 60, 77]]
    );
    assert!(process(&mut engine, "kit", &[0x99, 60, 0]).is_empty());
    assert_eq!(
        released_notes(process(&mut engine, "aux", &[0x89, 51, 0])),
        [60, 60]
    );

    assert_eq!(
        process(&mut engine, "aux", &[0x99, 52, 95]),
        [[0x99, 52, 95]]
    );
    let mut flushed = Vec::new();
    engine.flush(|event| flushed.push(event));
    assert_eq!(released_notes(flushed), [52]);
    engine.flush(|event| panic!("second flush emitted {event:?}"));
}

#[test]
fn legacy_config_defaults_to_filtered_routing() {
    let mut serialized = serde_json::to_value(config()).unwrap();
    serialized.as_object_mut().unwrap().remove("passthrough");
    let config: Config = serde_json::from_value(serialized).unwrap();
    assert!(!config.passthrough);
    let mut engine = Engine::new(&config).unwrap();
    assert!(process(&mut engine, "kit", &[0x99, 52, 96]).is_empty());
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
fn blend_curves_differ_in_the_middle_and_clamp_at_both_ends() {
    let config = config();
    let smoothstep = &config.profiles["practice"]["ride"];
    let mut equal_power = smoothstep.clone();
    equal_power.blend.as_mut().unwrap().curve = Curve::EqualPower;

    assert_eq!(smoothstep.velocities(60, 100), [50, 50]);
    assert_eq!(equal_power.velocities(60, 100), [71, 71]);

    for rule in [smoothstep, &equal_power] {
        for cc in [0, 20] {
            assert_eq!(rule.velocities(cc, 127), [127, 0]);
        }
        for cc in [100, 127] {
            assert_eq!(rule.velocities(cc, 127), [0, 127]);
        }
        assert_eq!(rule.velocities(60, 0), [0, 0]);
    }
}

#[test]
fn three_zone_blends_use_adjacent_notes_on_both_sides_of_the_middle() {
    let mut config = config();
    let blend = config
        .profiles
        .get_mut("practice")
        .unwrap()
        .get_mut("ride")
        .unwrap()
        .blend
        .as_mut()
        .unwrap();
    blend.middle = Some(Middle { note: 62, at: 50 });
    let mut engine = Engine::new(&config).unwrap();

    for (position, expected) in [
        (20, vec![[0x99, 60, 100]]),
        (35, vec![[0x99, 60, 50], [0x99, 62, 50]]),
        (50, vec![[0x99, 62, 100]]),
        (75, vec![[0x99, 61, 50], [0x99, 62, 50]]),
        (100, vec![[0x99, 61, 100]]),
    ] {
        assert!(process(&mut engine, "kit", &[0xb9, 4, position]).is_empty());
        let mut hits = process(&mut engine, "kit", &[0x99, 51, 100]);
        hits.sort_by_key(|event| event[1]);
        assert_eq!(hits, expected);

        process(&mut engine, "kit", &[0xb9, 4, 127 - position]);
        let notes: Vec<_> = expected.iter().map(|event| event[1]).collect();
        assert_eq!(
            released_notes(process(&mut engine, "kit", &[0x89, 51, 0])),
            notes
        );
    }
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
fn ending_audition_releases_only_notes_without_live_owners() {
    let config = config();
    let rule = &config.profiles["practice"]["ride"];
    let mut engine = Engine::new(&config).unwrap();
    assert_eq!(
        process(&mut engine, "aux", &[0x99, 51, 100]),
        [[0x99, 60, 100]]
    );

    let mut events = Vec::new();
    engine.begin_audition(10, rule, 60, |event| events.push(event));
    events.sort_by_key(|event| event[1]);
    assert_eq!(events, [[0x99, 60, 50], [0x99, 61, 50]]);

    events.clear();
    engine.end_audition(|event| events.push(event));
    assert_eq!(released_notes(events), [61]);
    engine.end_audition(|event| panic!("second audition release emitted {event:?}"));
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
fn changing_profiles_keeps_held_controllers_without_carrying_old_notes() {
    let mut config = config();
    let mut previous = Engine::new(&config).unwrap();
    process(&mut previous, "kit", &[0xb9, 4, 100]);
    assert_eq!(
        process(&mut previous, "kit", &[0x99, 51, 100]),
        [[0x99, 61, 100]]
    );

    let mut alternate = config.profiles["practice"].clone();
    alternate
        .get_mut("ride")
        .unwrap()
        .blend
        .as_mut()
        .unwrap()
        .note = 71;
    config.profiles.insert("alternate".into(), alternate);
    config.active = "alternate".into();
    let mut next = Engine::new(&config).unwrap();
    next.copy_controllers_from(&previous);

    let mut flushed = Vec::new();
    previous.flush(|event| flushed.push(event));
    assert_eq!(released_notes(flushed), [61]);
    assert!(process(&mut next, "kit", &[0x89, 51, 0]).is_empty());
    assert_eq!(
        process(&mut next, "kit", &[0x99, 51, 100]),
        [[0x99, 71, 100]]
    );
    assert_eq!(
        released_notes(process(&mut next, "kit", &[0x89, 51, 0])),
        [71]
    );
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
