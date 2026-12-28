# Working on eDrum MIDI Adapter

The planner owns the interface contracts, review decisions and integration. Use Sol writers for scoped implementation changes. Assign an independent adversarial reviewer to every coding step, resolve findings and verify the changed behavior before merging.

Give test writing to a separate agent. Each test must name a failure that would matter to a player or operator and assert an observable result. Try to break routing, timing, source isolation, note lifetimes and persistence. Remove redundant tests and tests that only repeat the implementation. Use synthetic ports for automated MIDI output. Keep hardware identifiers and personal kit files out of commits.

Run cargo fmt --check and cargo test --locked. For MIDI transport changes verify the virtual output using an isolated ALSA fixture. Keep disk access, JSON, YAML and web work outside MIDI callbacks.
