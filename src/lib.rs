pub mod editor;
pub mod engine;
pub mod midi_export;
pub mod params;
pub mod state;

use std::num::NonZeroU32;
use std::sync::Arc;

use nih_plug::prelude::*;

use crate::engine::transport::{
    AudioBlockInfo, EngineParamsSnapshot, FixedEventBuffer, TransportSnapshot,
};
use crate::engine::SequencerEngine;
use crate::params::PolySickParams;
use crate::state::UiFeedbackState;

pub struct PolySick {
    params: Arc<PolySickParams>,
    feedback: Arc<UiFeedbackState>,
    engine: SequencerEngine,
    event_buffer: FixedEventBuffer,
    sample_rate: f32,
}

impl Default for PolySick {
    fn default() -> Self {
        Self {
            params: Arc::new(PolySickParams::default()),
            feedback: Arc::new(UiFeedbackState::default()),
            engine: SequencerEngine::new(),
            event_buffer: FixedEventBuffer::new(),
            sample_rate: 44_100.0,
        }
    }
}

impl Plugin for PolySick {
    const NAME: &'static str = "PolySick";
    const VENDOR: &'static str = "PolySick Audio";
    const URL: &'static str = "https://github.com/polysick/polysick";
    const EMAIL: &'static str = "dev@polysick.local";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    // Dummy stereo output bus ensures compatibility with Ableton Live and other DAWs
    // that reject pure-MIDI VST3 plugins without audio outputs.
    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[AudioIOLayout {
        main_input_channels: None,
        main_output_channels: NonZeroU32::new(2),
        aux_input_ports: &[],
        aux_output_ports: &[],
        names: PortNames::const_default(),
    }];

    const MIDI_INPUT: MidiConfig = MidiConfig::MidiCCs;
    const MIDI_OUTPUT: MidiConfig = MidiConfig::MidiCCs;
    const SAMPLE_ACCURATE_AUTOMATION: bool = true;

    type SysExMessage = ();
    type BackgroundTask = ();

    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }

    fn editor(&mut self, _async_executor: AsyncExecutor<Self>) -> Option<Box<dyn Editor>> {
        editor::create(self.params.clone(), self.feedback.clone())
    }

    fn initialize(
        &mut self,
        _audio_io_layout: &AudioIOLayout,
        buffer_config: &BufferConfig,
        context: &mut impl InitContext<Self>,
    ) -> bool {
        self.sample_rate = buffer_config.sample_rate;
        context.set_latency_samples(0);
        true
    }

    fn reset(&mut self) {
        self.engine.reset();
        self.feedback.reset_playheads();
    }

    fn process(
        &mut self,
        buffer: &mut Buffer,
        _aux: &mut AuxiliaryBuffers,
        context: &mut impl ProcessContext<Self>,
    ) -> ProcessStatus {
        let num_samples = buffer.samples();

        // Output silence on the dummy stereo bus
        for channel_samples in buffer.iter_samples() {
            for sample in channel_samples {
                *sample = 0.0;
            }
        }

        let tr = context.transport();
        let transport_snap = TransportSnapshot {
            playing: tr.playing,
            tempo: tr.tempo.unwrap_or(120.0),
            pos_beats: tr.pos_beats().unwrap_or(0.0),
            time_sig_numerator: tr.time_sig_numerator.unwrap_or(4),
            time_sig_denominator: tr.time_sig_denominator.unwrap_or(4),
        };

        let params_snap = EngineParamsSnapshot::from_params(&self.params);

        self.engine.process_block(
            &transport_snap,
            &params_snap,
            &self.params.seq_state,
            &self.feedback,
            AudioBlockInfo {
                sample_rate: self.sample_rate,
                num_samples,
            },
            &mut self.event_buffer,
        );

        for &ev in self.event_buffer.as_slice() {
            context.send_event(ev.to_nih_event());
        }

        ProcessStatus::Normal
    }
}

impl Vst3Plugin for PolySick {
    const VST3_CLASS_ID: [u8; 16] = *b"PolySickMidiSeq1";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Instrument, Vst3SubCategory::Synth];
}

#[allow(semicolon_in_expressions_from_non_local_macros)]
mod vst3_export {
    use super::PolySick;
    nih_plug::nih_export_vst3!(PolySick);
}
