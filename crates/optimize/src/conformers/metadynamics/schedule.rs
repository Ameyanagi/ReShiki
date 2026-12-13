// SPDX-License-Identifier: MIT OR Apache-2.0
//! ReShiki's bounded trajectory schedule. All rounds share one start budget.

use super::*;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Effort {
    #[default]
    Quick,
    Standard,
    Thorough,
}

impl Effort {
    pub const ALL: [Self; 3] = [Self::Quick, Self::Standard, Self::Thorough];

    pub fn label(self) -> &'static str {
        match self {
            Self::Quick => "Quick",
            Self::Standard => "Standard",
            Self::Thorough => "Thorough",
        }
    }
}

impl std::fmt::Display for Effort {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

#[derive(Clone, Copy)]
pub(super) struct Bias {
    pub width: f64,
    pub height: f64,
}

impl Bias {
    pub const QUICK: Self = Self {
        width: 0.35,
        height: 0.4,
    };
}

/// One fresh velocity draw and bias history. Only the first round emits the seed.
pub struct Round {
    pub(super) effort: Effort,
    pub(super) index: usize,
    pub(super) offset: usize,
    pub(super) proposals: usize,
    pub(super) children: usize,
    pub(super) seed: u64,
    pub(super) temperature: f64,
    pub(super) steps: usize,
    pub(super) bias: Bias,
}

impl Round {
    pub(super) fn first(&self) -> bool {
        self.index == 0
    }

    pub fn completed(&self) -> usize {
        self.offset + usize::from(self.first()) + self.proposals
    }

    pub fn dynamics_steps(&self) -> usize {
        (self.proposals - self.children) * self.steps
    }
}

impl Metadynamics {
    /// Share attempts across trajectories and scale their duration with the
    /// number of eligible rotors. A single structure only needs minimization.
    pub fn rounds(&self, effort: Effort, starts: u32, seed: i32) -> Result<Vec<Round>, Error> {
        if !(1..=MAX_STARTS).contains(&starts) {
            return Err(Error::Invalid(format!("Expected 1 to {MAX_STARTS} starts")));
        }
        let rotors = self.screen.rotors.len();
        let faces = self.screen.rotors.iter().filter(|r| r.is_face()).count();
        let flexibility = rotors.min(10);
        let budget = if self.numbers.len() == 1 {
            0
        } else {
            starts as usize - 1
        };
        let (limit, steps) = match effort {
            Effort::Quick => (1, 40),
            Effort::Standard => (3 + flexibility / 5, 56 + 4 * flexibility),
            Effort::Thorough => (5 + flexibility / 3, 104 + 8 * flexibility),
        };
        // Leave room for both an MD snapshot and a rotor trial where possible.
        let count = (budget / 2).clamp(1, limit);
        let mut offset = 0;
        let mut rounds = Vec::with_capacity(count);
        let mut streams = Random(seed as u32 as u64);
        for index in 0..count {
            let proposals = budget / count + usize::from(index < budget % count);
            let children = if rotors == 0 {
                0
            } else {
                (proposals / 3)
                    .max(faces.min(proposals / 2))
                    .max(usize::from(effort != Effort::Quick && proposals >= 2))
            };
            // Vary the spatial scale of the bias as well as kinetic energy.
            // Reserve the last thorough trajectory for unbiased local exploration.
            let (temperature, bias) =
                if effort == Effort::Thorough && count >= 3 && index + 1 == count {
                    (
                        360.,
                        Bias {
                            width: 0.35,
                            height: 0.,
                        },
                    )
                } else {
                    match index % 3 {
                        0 => (450., Bias::QUICK),
                        1 => (
                            375.,
                            Bias {
                                width: 0.50,
                                height: 0.28,
                            },
                        ),
                        _ => (
                            500.,
                            Bias {
                                width: 0.28,
                                height: 0.52,
                            },
                        ),
                    }
                };
            let round = Round {
                effort,
                index,
                offset,
                proposals,
                children,
                steps,
                temperature,
                bias,
                seed: if index == 0 {
                    streams.0
                } else {
                    streams.next_u64()
                },
            };
            offset = round.completed();
            rounds.push(round);
        }
        Ok(rounds)
    }
}
