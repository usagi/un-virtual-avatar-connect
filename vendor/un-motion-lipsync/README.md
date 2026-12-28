Unpublished UNMotion 0.1.0 snapshot. Source of truth: un-motion/crates/un-motion-lipsync/src. Keep src byte-identical, replace this path dependency with the registry version when published.

## Microphone input

Use a fresh `MicrophoneEstimator` per continuous input. Feed 160 mono samples
at 16 kHz per hop, marking only inactive audio as background. Include the
release tail in the active interval. The caller owns activity detection and
output gating. Background power is estimated per band after seven stable
inactive windows. Voiced frames never update this estimate. The microphone
path also checks for transient nasal resonances in the second low band.
Use `Estimator::push` as before for prerecorded speech and synthesized audio.
