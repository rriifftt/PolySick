use crate::engine::transport::EngineParamsSnapshot;
use crate::params::InterLaneMode;
use crate::state::{StepState, MAX_LANE_TRIGGERS_PER_BLOCK, NUM_LANES};

/// Candidate trigger produced in Pass 1 (after self-lane probability/condition evaluation)
#[derive(Clone, Copy, Debug)]
pub struct TriggerCandidate {
    pub active: bool,
    pub timing: u32,
    pub step_idx: usize,
    pub step_state: StepState,
    pub channel: u8,
    pub note: u8,
    pub velocity: u8,
    pub gate_samples: u64,
    pub ioi_samples: u64,
    pub tied_hold: bool,
    pub ratchet_count: u8,
    pub ratchet_decay: i8,
    pub gate_pct: u8,
}

impl TriggerCandidate {
    pub const EMPTY: Self = Self {
        active: false,
        timing: 0,
        step_idx: 0,
        step_state: StepState::Off,
        channel: 0,
        note: 60,
        velocity: 100,
        gate_samples: 1,
        ioi_samples: 1,
        tied_hold: false,
        ratchet_count: 1,
        ratchet_decay: 0,
        gate_pct: 50,
    };
}

pub struct LaneBlockCandidates {
    pub items: [TriggerCandidate; MAX_LANE_TRIGGERS_PER_BLOCK],
    pub len: usize,
}

impl Default for LaneBlockCandidates {
    fn default() -> Self {
        Self {
            items: [TriggerCandidate::EMPTY; MAX_LANE_TRIGGERS_PER_BLOCK],
            len: 0,
        }
    }
}

impl LaneBlockCandidates {
    #[inline]
    pub fn clear(&mut self) {
        self.len = 0;
    }

    #[inline]
    pub fn push(&mut self, c: TriggerCandidate) {
        if self.len < MAX_LANE_TRIGGERS_PER_BLOCK {
            self.items[self.len] = c;
            self.len += 1;
        }
    }

    #[inline]
    pub fn as_slice(&self) -> &[TriggerCandidate] {
        &self.items[..self.len]
    }

    #[inline]
    pub fn as_mut_slice(&mut self) -> &mut [TriggerCandidate] {
        &mut self.items[..self.len]
    }
}

/// Pass 2: Resolves Inter-Lane Conditions (Exclude / Duck) across all 8 lanes regardless of lane index order.
/// Uses a +/- 12 ms coincidence window and checks active source gates from prior blocks.
pub fn resolve_inter_lane_conditions(
    params: &EngineParamsSnapshot,
    candidates: &mut [LaneBlockCandidates; NUM_LANES],
    prev_last_fire_sample: &[Option<u64>; NUM_LANES],
    prev_gate_end_sample: &[Option<u64>; NUM_LANES],
    block_start_abs: u64,
    sample_rate: f32,
) {
    // +/- 12ms coincidence window in samples
    let coinc_window = ((0.012 * sample_rate as f64).round() as u64).max(1);

    // Snapshot Pass 1 fire times per lane so mutual Exclude cycles break deterministically (lower lane index wins)
    let mut raw_fire_times = [[0u64; MAX_LANE_TRIGGERS_PER_BLOCK]; NUM_LANES];
    let mut raw_fire_lens = [0usize; NUM_LANES];

    for lane in 0..NUM_LANES {
        let mut count = 0usize;
        for &c in candidates[lane].as_slice() {
            if c.active && c.step_state == StepState::On {
                raw_fire_times[lane][count] = block_start_abs + c.timing as u64;
                count += 1;
            }
        }
        raw_fire_lens[lane] = count;
    }

    for target_lane in 0..NUM_LANES {
        let lp = &params.lanes[target_lane];
        if lp.inter_mode == InterLaneMode::Off {
            continue;
        }
        let Some(src_lane) = lp.inter_source.lane_index() else {
            continue;
        };
        if src_lane == target_lane {
            continue;
        }

        // Check if mutual Exclude cycle exists: if src_lane also excludes target_lane,
        // lower lane index has priority and is NOT excluded by higher lane index.
        let mutual_exclude = lp.inter_mode == InterLaneMode::Exclude
            && params.lanes[src_lane].inter_mode == InterLaneMode::Exclude
            && params.lanes[src_lane].inter_source.lane_index() == Some(target_lane);
        if mutual_exclude && target_lane < src_lane {
            continue;
        }

        let src_fires = &raw_fire_times[src_lane][..raw_fire_lens[src_lane]];

        for cand in candidates[target_lane].as_mut_slice() {
            if !cand.active || cand.step_state != StepState::On {
                continue;
            }
            let target_abs = block_start_abs + cand.timing as u64;

            // 1. Check same-block triggers on source lane within +/- coinc_window
            let mut hit = src_fires
                .iter()
                .any(|&src_abs| target_abs.abs_diff(src_abs) <= coinc_window);

            // 2. Check prior-block recent trigger within coinc_window
            if !hit {
                if let Some(prev_fire) = prev_last_fire_sample[src_lane] {
                    if target_abs.saturating_sub(prev_fire) <= coinc_window {
                        hit = true;
                    }
                }
            }

            // 3. For Duck mode, also check if source lane's gate is currently active
            if !hit && lp.inter_mode == InterLaneMode::Duck {
                if let Some(gate_end) = prev_gate_end_sample[src_lane] {
                    if target_abs < gate_end {
                        hit = true;
                    }
                }
            }

            if hit {
                match lp.inter_mode {
                    InterLaneMode::Exclude => {
                        cand.active = false;
                    }
                    InterLaneMode::Duck => {
                        let scale = (1.0 - lp.inter_duck_amt).clamp(0.0, 1.0);
                        let new_vel = (cand.velocity as f64 * scale).round().clamp(1.0, 127.0) as u8;
                        cand.velocity = new_vel;
                    }
                    InterLaneMode::Off => {}
                }
            }
        }
    }
}
