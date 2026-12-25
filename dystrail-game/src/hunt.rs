//! Hunting resolution for `OTDeluxe` parity scaffolding.

use rand::Rng;
use serde::{Deserialize, Serialize};

use crate::state::{GameState, Region};
use crate::weather::Weather;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HuntBlockReason {
    NoBullets,
    SevereWeather,
    CrowdedLocation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HuntOutcome {
    Success {
        bullets_spent: u16,
        food_gained_lbs: u16,
    },
    Blocked(HuntBlockReason),
}

#[must_use]
pub fn resolve_hunt_with_rng(state: &mut GameState, rng: &mut impl Rng) -> HuntOutcome {
    if let Some(blocked) = hunt_block_reason(state) {
        return HuntOutcome::Blocked(blocked);
    }

    let bullets_available = state.ot_deluxe.inventory.bullets;
    let max_spend = bullets_available.clamp(1, 40);
    let bullets_spent = rng.gen_range(1..=max_spend);
    let food_per_bullet: u16 = rng.gen_range(2..=6);
    let food_shot = u32::from(bullets_spent) * u32::from(food_per_bullet);
    let carry_cap = carry_cap_lbs(state);
    let food_gained = clamp_u16(food_shot.min(u32::from(carry_cap)));

    state.ot_deluxe.inventory.bullets = state
        .ot_deluxe
        .inventory
        .bullets
        .saturating_sub(bullets_spent);
    state.ot_deluxe.inventory.food_lbs = state
        .ot_deluxe
        .inventory
        .food_lbs
        .saturating_add(food_gained);

    HuntOutcome::Success {
        bullets_spent,
        food_gained_lbs: food_gained,
    }
}

#[must_use]
pub fn resolve_hunt(state: &mut GameState) -> HuntOutcome {
    if let Some(blocked) = hunt_block_reason(state) {
        return HuntOutcome::Blocked(blocked);
    }

    let bullets_spent = 1;
    let food_shot = u32::from(bullets_spent) * 2;
    let carry_cap = carry_cap_lbs(state);
    let food_gained = clamp_u16(food_shot.min(u32::from(carry_cap)));

    state.ot_deluxe.inventory.bullets = state
        .ot_deluxe
        .inventory
        .bullets
        .saturating_sub(bullets_spent);
    state.ot_deluxe.inventory.food_lbs = state
        .ot_deluxe
        .inventory
        .food_lbs
        .saturating_add(food_gained);

    HuntOutcome::Success {
        bullets_spent,
        food_gained_lbs: food_gained,
    }
}

const fn hunt_block_reason(state: &GameState) -> Option<HuntBlockReason> {
    if state.ot_deluxe.inventory.bullets == 0 {
        return Some(HuntBlockReason::NoBullets);
    }
    if is_severe_weather(state.weather_state.today) {
        return Some(HuntBlockReason::SevereWeather);
    }
    if is_crowded_location(state.region) {
        return Some(HuntBlockReason::CrowdedLocation);
    }
    None
}

const fn is_severe_weather(weather: Weather) -> bool {
    matches!(weather, Weather::Storm | Weather::Smoke)
}

/// Oregon Trail Deluxe bars hunting where there are "too many people around" but does not
/// say where. Treating the whole last region as crowded is our choice, to be balanced later.
const fn is_crowded_location(region: Region) -> bool {
    matches!(region, Region::Beltway)
}

fn carry_cap_lbs(state: &GameState) -> u16 {
    let policy = &crate::state::default_otdeluxe_policy().hunt;
    let alive = state.otdeluxe_alive_party_count();
    alive
        .saturating_mul(policy.carry_cap_lbs_per_alive_member)
        .min(policy.carry_cap_lbs_max)
}

fn clamp_u16(value: u32) -> u16 {
    u16::try_from(value).unwrap_or(u16::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::otdeluxe_state::OtDeluxePartyState;
    use rand::SeedableRng;

    fn base_state() -> GameState {
        let mut state = GameState::default();
        state.ot_deluxe.party = OtDeluxePartyState::from_names(["A", "B"]);
        state
    }

    #[test]
    fn a_hunt_brings_back_100_lb_alone_and_200_lb_with_company() {
        let most_brought_back = |names: &[&str]| {
            (0..200_u8)
                .map(|seed| {
                    let mut state = GameState::default();
                    state.ot_deluxe.party = OtDeluxePartyState::from_names(names.iter().copied());
                    state.ot_deluxe.inventory.bullets = 40;
                    state.ot_deluxe.inventory.food_lbs = 0;
                    let mut rng = rand::rngs::SmallRng::from_seed([seed; 32]);
                    let outcome = resolve_hunt_with_rng(&mut state, &mut rng);
                    let HuntOutcome::Success {
                        food_gained_lbs, ..
                    } = outcome
                    else {
                        panic!("expected a hunt, got {outcome:?}");
                    };
                    assert_eq!(state.ot_deluxe.inventory.food_lbs, food_gained_lbs);
                    food_gained_lbs
                })
                .max()
        };

        // A full day's shooting can bring down 240 lb.
        assert_eq!(most_brought_back(&["A"]), Some(100));
        assert_eq!(most_brought_back(&["A", "B"]), Some(200));
        assert_eq!(most_brought_back(&["A", "B", "C", "D", "E"]), Some(200));
    }

    #[test]
    fn hunt_blocks_without_bullets() {
        let mut state = base_state();
        state.ot_deluxe.inventory.bullets = 0;
        let outcome = resolve_hunt(&mut state);
        assert_eq!(outcome, HuntOutcome::Blocked(HuntBlockReason::NoBullets));
    }

    #[test]
    fn hunt_blocks_in_severe_weather() {
        let mut state = base_state();
        state.ot_deluxe.inventory.bullets = 5;
        state.weather_state.today = Weather::Storm;
        let outcome = resolve_hunt(&mut state);
        assert_eq!(
            outcome,
            HuntOutcome::Blocked(HuntBlockReason::SevereWeather)
        );
    }

    #[test]
    fn hunt_blocks_in_crowded_locations() {
        let mut state = base_state();
        state.ot_deluxe.inventory.bullets = 5;
        state.region = Region::Beltway;
        let outcome = resolve_hunt(&mut state);
        assert_eq!(
            outcome,
            HuntOutcome::Blocked(HuntBlockReason::CrowdedLocation)
        );
    }

    #[test]
    fn hunt_with_rng_blocks_without_bullets() {
        let mut state = base_state();
        state.ot_deluxe.inventory.bullets = 0;
        let mut rng = rand::rngs::SmallRng::from_seed([2_u8; 32]);
        let outcome = resolve_hunt_with_rng(&mut state, &mut rng);
        assert_eq!(outcome, HuntOutcome::Blocked(HuntBlockReason::NoBullets));
    }

    #[test]
    fn hunt_with_rng_consumes_bullets_and_adds_food() {
        let mut state = base_state();
        state.ot_deluxe.inventory.bullets = 10;
        state.ot_deluxe.inventory.food_lbs = 0;
        let mut rng = rand::rngs::SmallRng::from_seed([9_u8; 32]);

        let outcome = resolve_hunt_with_rng(&mut state, &mut rng);
        match outcome {
            HuntOutcome::Success {
                bullets_spent,
                food_gained_lbs,
            } => {
                assert!((1..=10).contains(&bullets_spent));
                assert!(food_gained_lbs > 0);
                assert_eq!(state.ot_deluxe.inventory.bullets, 10 - bullets_spent);
                assert!(state.ot_deluxe.inventory.food_lbs >= food_gained_lbs);
            }
            HuntOutcome::Blocked(_) => panic!("expected hunt success"),
        }
    }
}
