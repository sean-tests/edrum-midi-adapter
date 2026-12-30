# eDrum MIDI Adapter

A Linux-first Rust daemon that combines multiple drum controllers into one virtual MIDI source. Kit geometry and input notes stay fixed when you change VST maps.

Open the [interactive mockup](docs/kit-preview.html) locally to explore the snare and ride. Keep the adjacent `docs/assets` directory with the HTML file. The preview sends no MIDI and resets map edits on reload.

Use **Throne view** to switch between Natural hoops, Walnut jazz and the diagram. Click a drum head, shell or cymbal to select its mapping. Both photographic views use the supplied eight-piece layout. Changing pad IDs, positions, sizes or types in YAML automatically switches to the diagram so you see your own arrangement. Switching artwork leaves the active MIDI map unchanged.

## Linux setup

Install Rust with Cargo, a C linker, pkg-config and ALSA development headers (on Ubuntu, build-essential, pkg-config and libasound2-dev). The ALSA sequencer must be available at /dev/snd/seq.

```sh
cargo build --release --locked
target/release/edrum-midi-adapter --ports
cp config/kit.yaml config/studio.local.yaml
# Edit the local copy to match your ports, note numbers and MIDI channels.
target/release/edrum-midi-adapter config/studio.local.yaml
```

Open http://127.0.0.1:17816/ on the same machine. Select a drum or cymbal, edit its notes and choose a curve. Move **Test position** and click **Send test hit to MIDI output** to audition unsaved settings at velocity 100. This sends actual MIDI. Start at a comfortable monitor level.

**Duplicate** copies a profile. **Save & activate map** saves all edited profiles and makes the selected one active. The daemon rewrites YAML formatting and removes comments. Keep a backup of annotated files. Reload after another tab saves. Restart after hand edits.

Choose **eDrum MIDI Adapter** as the MIDI input in your host. Disable the raw inputs in that track to avoid double triggering. Stop with Ctrl+C or SIGTERM. Closing a browser leaves routing running.

Each device selector must match exactly one input by substring. Missing or ambiguous ports are skipped and logged. Restart after USB changes or manual YAML edits. The two example profiles illustrate routing. Confirm your VST's articulations before playing. Selecting a map changes outgoing notes, leaving instrument loading to your host.

## Mapping

Each pad has a unique source, one-based channel and input note combination. Its center uses x and y in a 740 × 460 throne view. Radius r controls size. A profile assigns each pad a primary output note and an optional second note. A declared pad omitted from a profile is silent.

The optional top-level setting `passthrough: true` lets unassigned notes from configured inputs reach the host. Use it when a module sends different notes for the head, rim and edge or when the VST already has a custom drum map. Assigned hits still use their profile rules exactly once. Set a rule’s output to the incoming note to keep the host’s existing mapping. Leave passthrough off for a strict allowlist. Existing files default to off.

With passthrough on, CC 0–119 (including the hi-hat pedal and position controllers) are forwarded and still available for local blends. Polyphonic pressure follows the active notes of a mapped strike, even when its position changes. Unassigned notes pass pressure through directly. A mapped choke arriving after note-off is ignored. Channel pressure, channel mode messages (CC 120–127), SysEx and clock are filtered.

```yaml
Snare: {note: 38, blend: {cc: 16, start: 60, end: 127, note: 40}}
Ride:  {note: 53, blend: {cc: 16, start: 0, middle: {at: 64, note: 51}, end: 127, note: 59, curve: equal_power}}
```

The most recent CC value on that source and channel sets the position at strike time. Below the start, only the primary sounds. At the end, only the secondary sounds. An optional middle anchor splits the range into two adjacent blends. This ride example moves from bell to bow to edge, with only bow at 64. The default smoothstep curve splits the original velocity. The equal_power option uses sine and cosine weights. At the exact midpoint of a velocity-100 strike the results are 50/50 and 71/71 respectively. Zero-velocity layers are omitted. Both notes are sent back to back during the same callback without a timer. This shapes the position curve and adds no intentional lookahead. MIDI velocity changes can select different sample layers in a sampler, so listen for changes in tone and loudness.

On release, the engine uses the notes actually triggered. Changing maps releases the previous voices and preserves controller positions. For shared output notes, releases wait for the last owner. To bound outstanding voices the engine clears a stack at 32 pending hits before retriggering.

## Scope

Linux uses ALSA through midir. The Unix virtual output path also targets CoreMIDI on macOS. The Windows branch expects an existing loopback port named by EDRUM_OUTPUT. Neither platform has been built or tested here. Native Windows virtual-device creation remains open.

Automatic reconnection and latency measurements remain open. The MIDI callbacks share a mutex for output ordering. The control thread prepares replacement maps and writes YAML outside that lock.

Run `cargo test --locked` for behavioral regressions.
