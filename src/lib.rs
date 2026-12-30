use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub passthrough: bool,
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
    #[serde(default)]
    pub curve: Curve,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub middle: Option<Middle>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Middle {
    pub note: u8,
    pub at: u8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Curve {
    #[default]
    Smoothstep,
    EqualPower,
}

impl Rule {
    pub fn velocities(&self, cc_value: u8, velocity: u8) -> [u8; 2] {
        let [(_, first), (_, second)] = self.hits(cc_value, velocity);
        [first, second]
    }

    pub fn hits(&self, cc_value: u8, velocity: u8) -> [(u8, u8); 2] {
        let Some(blend) = &self.blend else {
            return [(self.note, velocity), (0, 0)];
        };
        let ((start, first_note), (end, second_note)) = match &blend.middle {
            Some(middle) if cc_value < middle.at => {
                ((blend.start, self.note), (middle.at, middle.note))
            }
            Some(middle) => ((middle.at, middle.note), (blend.end, blend.note)),
            None => ((blend.start, self.note), (blend.end, blend.note)),
        };
        let [first, second] = blend.curve.velocities(start, end, cc_value, velocity);
        [(first_note, first), (second_note, second)]
    }
}

impl Curve {
    fn velocities(self, start: u8, end: u8, cc_value: u8, velocity: u8) -> [u8; 2] {
        if cc_value <= start {
            return [velocity, 0];
        }
        if cc_value >= end {
            return [0, velocity];
        }
        let t = f64::from(cc_value - start) / f64::from(end - start);
        let amplitude = f64::from(velocity);
        match self {
            Curve::Smoothstep => {
                let secondary = (amplitude * t * t * (3.0 - 2.0 * t)).round() as u8;
                [velocity - secondary, secondary]
            }
            Curve::EqualPower => {
                let (secondary, primary) = (t * std::f64::consts::FRAC_PI_2).sin_cos();
                [
                    (amplitude * primary).round() as u8,
                    (amplitude * secondary).round() as u8,
                ]
            }
        }
    }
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
                    if let Some(middle) = &blend.middle {
                        if middle.note > 127
                            || middle.note == rule.note
                            || middle.note == blend.note
                            || middle.at <= blend.start
                            || middle.at >= blend.end
                        {
                            return Err(format!(
                                "Invalid middle blend zone in profile {profile:?}, pad {id:?}"
                            ));
                        }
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
    pads: BTreeMap<u8, Option<Route>>,
    cc: [u8; VALUES],
    passthrough_notes: [Sounding; VALUES],
}

struct Route {
    rule: Rule,
    sounding: Sounding,
}

#[derive(Clone, Copy, Default)]
struct Sounding([Option<u8>; 2]);

impl Sounding {
    fn start(
        &mut self,
        channel: u8,
        outputs: &mut [OutputNote; VALUES],
        hits: [(u8, u8); 2],
        send: &mut impl FnMut([u8; 3]),
    ) {
        for (slot, (note, velocity)) in self.0.iter_mut().zip(hits) {
            if velocity > 0 {
                let output = &mut outputs[usize::from(note)];
                // Another pad may hold this output across arbitrarily many hits.
                if output.pending_note_ons == MAX_PENDING_NOTE_ONS {
                    output.release([0x80 | channel, note, 0], send);
                }
                output.owners += 1;
                output.pending_note_ons += 1;
                *slot = Some(note);
                send([0x90 | channel, note, velocity]);
            }
        }
    }

    fn stop(
        &mut self,
        status: u8,
        outputs: &mut [OutputNote; VALUES],
        velocity: u8,
        send: &mut impl FnMut([u8; 3]),
    ) {
        for note in self.0.iter_mut().filter_map(Option::take) {
            let output = &mut outputs[usize::from(note)];
            output.owners -= 1;
            if output.owners == 0 {
                output.release([status, note, velocity], send);
            }
        }
    }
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
    audition: Option<(u8, Sounding)>,
    passthrough: bool,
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
                        passthrough_notes: [Sounding::default(); VALUES],
                    }),
                )
            })
            .collect();
        let rules = &config.profiles[&config.active];
        for pad in &config.pads {
            let route = rules.get(&pad.id).map(|rule| Route {
                rule: rule.clone(),
                sounding: Sounding::default(),
            });
            sources.get_mut(&pad.source).expect("validated device")[usize::from(pad.channel - 1)]
                .pads
                .insert(pad.note, route);
        }
        Ok(Self {
            sources,
            outputs: [[OutputNote::default(); VALUES]; CHANNELS],
            audition: None,
            passthrough: config.passthrough,
        })
    }

    pub fn copy_controllers_from(&mut self, previous: &Engine) {
        for (source, channels) in &mut self.sources {
            if let Some(previous_channels) = previous.sources.get(source) {
                for (channel, previous_channel) in channels.iter_mut().zip(previous_channels) {
                    channel.cc = previous_channel.cc;
                }
            }
        }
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
            0xb0 => {
                input.cc[usize::from(key)] = value;
                if self.passthrough && key < 120 {
                    send([status, key, value]);
                }
            }
            0xa0 if self.passthrough => match input.pads.get(&key) {
                Some(Some(route)) => {
                    for note in route.sounding.0.into_iter().flatten() {
                        send([status, note, value]);
                    }
                }
                Some(None) => {}
                None => send([status, key, value]),
            },
            0x80 | 0x90 => {
                let outputs = &mut self.outputs[usize::from(channel)];
                let release_velocity = if status & 0xf0 == 0x80 { value } else { 0 };
                let strike = status & 0xf0 == 0x90 && value != 0;
                match input.pads.get_mut(&key) {
                    Some(Some(route)) => {
                        route
                            .sounding
                            .stop(0x80 | channel, outputs, release_velocity, &mut send);
                        if strike {
                            let cc_value = route
                                .rule
                                .blend
                                .as_ref()
                                .map_or(0, |blend| input.cc[usize::from(blend.cc)]);
                            route.sounding.start(
                                channel,
                                outputs,
                                route.rule.hits(cc_value, value),
                                &mut send,
                            );
                        }
                    }
                    None if self.passthrough => {
                        let sounding = &mut input.passthrough_notes[usize::from(key)];
                        let release_status = if strike { 0x80 | channel } else { status };
                        sounding.stop(release_status, outputs, release_velocity, &mut send);
                        if strike {
                            sounding.start(channel, outputs, [(key, value), (0, 0)], &mut send);
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    pub fn begin_audition(
        &mut self,
        channel: u8,
        rule: &Rule,
        position: u8,
        mut send: impl FnMut([u8; 3]),
    ) {
        let hits = rule.hits(position, 100);
        if !(1..=16).contains(&channel)
            || position > 127
            || hits
                .iter()
                .any(|&(note, velocity)| note > 127 && velocity > 0)
        {
            return;
        }
        self.end_audition(&mut send);
        let channel = channel - 1;
        let mut sounding = Sounding::default();
        sounding.start(
            channel,
            &mut self.outputs[usize::from(channel)],
            hits,
            &mut send,
        );
        self.audition = Some((channel, sounding));
    }

    pub fn end_audition(&mut self, mut send: impl FnMut([u8; 3])) {
        if let Some((channel, mut sounding)) = self.audition.take() {
            sounding.stop(
                0x80 | channel,
                &mut self.outputs[usize::from(channel)],
                0,
                &mut send,
            );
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
                for route in input.pads.values_mut().flatten() {
                    route.sounding = Sounding::default();
                }
                input.passthrough_notes.fill(Sounding::default());
            }
        }
        self.audition = None;
    }
}
