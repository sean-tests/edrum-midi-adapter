use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub devices: BTreeMap<String, String>,
    pub pads: Vec<Pad>,
    pub profiles: BTreeMap<String, BTreeMap<String, Rule>>,
    pub active: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pad {
    pub id: String,
    pub source: String,
    pub channel: u8,
    pub note: u8,
    pub x: u16,
    pub y: u16,
    pub r: u16,
    pub cymbal: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub note: u8,
    pub blend: Option<Blend>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Blend {
    pub cc: u8,
    pub start: u8,
    pub end: u8,
    pub note: u8,
}

impl Config {
    pub fn validate(&self) -> Result<(), String> {
        if self.pads.is_empty() {
            return Err("The kit must contain at least one pad".into());
        }
        if !self.profiles.contains_key(&self.active) {
            return Err(format!("Unknown active profile {:?}", self.active));
        }
        for (alias, port) in &self.devices {
            if alias.trim().is_empty() || port.trim().is_empty() {
                return Err("Device aliases and port names must be nonempty".into());
            }
        }
        let mut ids = BTreeSet::new();
        let mut inputs = BTreeSet::new();
        for pad in &self.pads {
            if pad.id.trim().is_empty() || !ids.insert(pad.id.as_str()) {
                return Err(format!("Empty or duplicate pad ID {:?}", pad.id));
            }
            if !self.devices.contains_key(&pad.source) {
                return Err(format!(
                    "Pad {:?} has unknown device {:?}",
                    pad.id, pad.source
                ));
            }
            if !(1..=16).contains(&pad.channel) || pad.note > 127 {
                return Err(format!(
                    "Pad {:?} has an invalid MIDI channel or note",
                    pad.id
                ));
            }
            if !inputs.insert((&pad.source, pad.channel, pad.note)) {
                return Err(format!("Duplicate MIDI input for pad {:?}", pad.id));
            }
            if pad.x > 740 || pad.y > 460 || !(1..=230).contains(&pad.r) {
                return Err(format!(
                    "Pad {:?} has invalid diagram coordinates or radius",
                    pad.id
                ));
            }
        }
        for (profile, rules) in &self.profiles {
            if profile.trim().is_empty() {
                return Err("Profile names must be nonempty".into());
            }
            for (id, rule) in rules {
                if !ids.contains(id.as_str()) {
                    return Err(format!("Profile {profile:?} refers to unknown pad {id:?}"));
                }
                if rule.note > 127 {
                    return Err(format!(
                        "Invalid output note in profile {profile:?}, pad {id:?}"
                    ));
                }
                if let Some(blend) = &rule.blend {
                    if blend.cc > 127
                        || blend.note > 127
                        || blend.start >= blend.end
                        || blend.end > 127
                        || blend.note == rule.note
                    {
                        return Err(format!("Invalid blend in profile {profile:?}, pad {id:?}"));
                    }
                }
            }
        }
        Ok(())
    }
}

const CHANNELS: usize = 16;
const VALUES: usize = 128;
const MAX_PENDING_NOTE_ONS: u8 = 32;

struct InputChannel {
    pads: BTreeMap<u8, Route>,
    cc: [u8; VALUES],
}

struct Route {
    rule: Rule,
    sounding: [Option<u8>; 2],
}

#[derive(Clone, Copy, Default)]
struct OutputNote {
    owners: usize,
    pending_note_ons: u8,
}

impl OutputNote {
    fn release(&mut self, message: [u8; 3], send: &mut impl FnMut([u8; 3])) {
        for _ in 0..self.pending_note_ons {
            send(message);
        }
        self.pending_note_ons = 0;
    }
}

pub struct Engine {
    sources: BTreeMap<String, [InputChannel; CHANNELS]>,
    outputs: [[OutputNote; VALUES]; CHANNELS],
}

impl Engine {
    pub fn new(config: &Config) -> Result<Self, String> {
        config.validate()?;
        let mut sources: BTreeMap<_, [InputChannel; CHANNELS]> = config
            .devices
            .keys()
            .map(|id| {
                (
                    id.clone(),
                    std::array::from_fn(|_| InputChannel {
                        pads: BTreeMap::new(),
                        cc: [0; VALUES],
                    }),
                )
            })
            .collect();
        let rules = &config.profiles[&config.active];
        for pad in &config.pads {
            if let Some(rule) = rules.get(&pad.id) {
                sources.get_mut(&pad.source).expect("validated device")
                    [usize::from(pad.channel - 1)]
                .pads
                .insert(
                    pad.note,
                    Route {
                        rule: rule.clone(),
                        sounding: [None; 2],
                    },
                );
            }
        }
        Ok(Self {
            sources,
            outputs: [[OutputNote::default(); VALUES]; CHANNELS],
        })
    }

    pub fn process(&mut self, source: &str, msg: &[u8], mut send: impl FnMut([u8; 3])) {
        let &[status, key, value] = msg else { return };
        if key > 127 || value > 127 {
            return;
        }
        let channel = status & 0x0f;
        let Some(channels) = self.sources.get_mut(source) else {
            return;
        };
        let input = &mut channels[usize::from(channel)];
        match status & 0xf0 {
            0xb0 => input.cc[usize::from(key)] = value,
            0x80 | 0x90 => {
                let Some(route) = input.pads.get_mut(&key) else {
                    return;
                };
                let outputs = &mut self.outputs[usize::from(channel)];
                let release_velocity = if status & 0xf0 == 0x80 { value } else { 0 };
                for note in route.sounding.iter_mut().filter_map(Option::take) {
                    let output = &mut outputs[usize::from(note)];
                    output.owners -= 1;
                    if output.owners == 0 {
                        output.release([0x80 | channel, note, release_velocity], &mut send);
                    }
                }
                if status & 0xf0 != 0x90 || value == 0 {
                    return;
                }

                let mut hits = [(route.rule.note, value), (0, 0)];
                if let Some(blend) = &route.rule.blend {
                    let cc = input.cc[usize::from(blend.cc)];
                    let t = f64::from(cc.saturating_sub(blend.start))
                        / f64::from(blend.end - blend.start);
                    let t = t.min(1.0);
                    let secondary = (f64::from(value) * t * t * (3.0 - 2.0 * t)).round() as u8;
                    hits = [
                        (route.rule.note, value - secondary),
                        (blend.note, secondary),
                    ];
                }
                for (slot, (note, velocity)) in route.sounding.iter_mut().zip(hits) {
                    if velocity > 0 {
                        let output = &mut outputs[usize::from(note)];
                        // Another pad may hold this output across arbitrarily many hits.
                        if output.pending_note_ons == MAX_PENDING_NOTE_ONS {
                            output.release([0x80 | channel, note, 0], &mut send);
                        }
                        output.owners += 1;
                        output.pending_note_ons += 1;
                        *slot = Some(note);
                        send([0x90 | channel, note, velocity]);
                    }
                }
            }
            _ => {}
        }
    }

    pub fn flush(&mut self, mut send: impl FnMut([u8; 3])) {
        for (channel, outputs) in self.outputs.iter_mut().enumerate() {
            for (note, output) in outputs.iter_mut().enumerate() {
                output.release([0x80 | channel as u8, note as u8, 0], &mut send);
                output.owners = 0;
            }
        }
        for channels in self.sources.values_mut() {
            for input in channels {
                for route in input.pads.values_mut() {
                    route.sounding = [None; 2];
                }
            }
        }
    }
}
