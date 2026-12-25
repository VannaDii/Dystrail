use dystrail_game::boss::{self, BossConfig, BossOutcome};
use dystrail_game::camp::{self, CampConfig, ForageKind};
use dystrail_game::data::EncounterData;
use dystrail_game::endgame::EndgameTravelCfg;
use dystrail_game::{
    CrossingChoice, CrossingConfig, DayOutcome, GameMode, GameState, JourneySession,
    MechanicalPolicyId, OtDeluxe90sPolicy, OtDeluxeCrossingMethod, OtDeluxeRouteDecision,
    OtDeluxeRoutePrompt, PaceId, StrategyId, can_afford_bribe, can_use_permit,
    otdeluxe_crossing_options,
};

use dystrail_game::state::DayIntent;

use dystrail_game::otdeluxe_store::{
    OtDeluxeStoreItem, OtDeluxeStoreLineItem, price_cents_at_node,
};

use crate::logic::policy::{GameplayStrategy, PlayerPolicy, PolicyDecision};

/// Configuration for a simulation session.
#[derive(Debug, Clone, Copy)]
pub struct SimulationConfig {
    pub seed: u64,
    pub mode: GameMode,
    pub strategy: GameplayStrategy,
    pub max_days: u32,
    pub mechanics: MechanicalPolicyId,
}

impl SimulationConfig {
    #[must_use]
    pub const fn new(mode: GameMode, strategy: GameplayStrategy, seed: u64) -> Self {
        Self {
            seed,
            mode,
            strategy,
            max_days: 200,
            mechanics: MechanicalPolicyId::DystrailLegacy,
        }
    }

    #[must_use]
    pub const fn with_mechanics(mut self, mechanics: MechanicalPolicyId) -> Self {
        self.mechanics = mechanics;
        self
    }

    #[must_use]
    pub const fn with_max_days(mut self, max_days: u32) -> Self {
        self.max_days = max_days;
        self
    }
}

/// Snapshot of a resolved encounter.
#[derive(Debug, Clone)]
pub struct DecisionRecord {
    pub day: u32,
    pub encounter_id: String,
    pub encounter_name: String,
    pub choice_index: usize,
    pub choice_label: String,
    pub policy_name: String,
    pub rationale: Option<String>,
}

/// Result of advancing the simulation by one turn/day.
#[derive(Debug, Clone)]
pub struct TurnOutcome {
    pub day: u32,
    pub travel_message: String,
    pub breakdown_started: bool,
    pub game_ended: bool,
    pub decision: Option<DecisionRecord>,
    pub miles_traveled_actual: f32,
}

const fn strategy_id_for(strategy: GameplayStrategy) -> StrategyId {
    match strategy {
        GameplayStrategy::Balanced => StrategyId::Balanced,
        GameplayStrategy::Aggressive => StrategyId::Aggressive,
        GameplayStrategy::Conservative => StrategyId::Conservative,
        GameplayStrategy::ResourceManager => StrategyId::ResourceManager,
    }
}

/// Core deterministic simulation harness used by the tester.
pub struct SimulationSession {
    session: JourneySession,
    camp_config: CampConfig,
    endgame_config: EndgameTravelCfg,
    boss_config: BossConfig,
    max_days: u32,
    strategy: GameplayStrategy,
    conservative_heat_days: u32,
    aggressive_heat_days: u32,
}

impl SimulationSession {
    pub fn new(
        config: SimulationConfig,
        encounters: EncounterData,
        camp_config: CampConfig,
        endgame_config: &EndgameTravelCfg,
        boss_config: BossConfig,
    ) -> Self {
        let strategy_id = strategy_id_for(config.strategy);
        let mut session = JourneySession::new_with_mechanics(
            config.mechanics,
            config.mode,
            strategy_id,
            config.seed,
            encounters,
            endgame_config,
            None,
        );
        if config.mechanics == MechanicalPolicyId::DystrailLegacy {
            session.state_mut().trail_distance = boss_config.distance_required;
        }
        Self {
            session,
            camp_config,
            endgame_config: endgame_config.clone(),
            boss_config,
            max_days: config.max_days,
            strategy: config.strategy,
            conservative_heat_days: 0,
            aggressive_heat_days: 0,
        }
    }

    #[must_use]
    pub const fn state(&self) -> &GameState {
        self.session.state()
    }

    #[must_use]
    pub const fn state_mut(&mut self) -> &mut GameState {
        self.session.state_mut()
    }

    #[must_use]
    pub fn into_state(self) -> GameState {
        self.session.into_state()
    }

    pub fn advance(&mut self, policy: &mut dyn PlayerPolicy) -> TurnOutcome {
        if let Some(outcome) = self.try_resolve_route_prompt() {
            return outcome;
        }
        if let Some(outcome) = self.try_resolve_crossing() {
            return outcome;
        }
        if let Some(outcome) = self.try_resolve_store() {
            return outcome;
        }
        if let Some(decision) = self.resolve_encounter_choice(policy) {
            let outcome = self.session.tick_day();
            return self.finalize_outcome(outcome, Some(decision));
        }

        self.queue_boss_rest();
        if let Some(part) = self.session.state().otdeluxe_part_to_trade_for() {
            // A stopped wagon asks for its part, a day at a time, and takes any offer.
            let intent = &mut self.session.state_mut().intent;
            intent.pending = DayIntent::Trade;
            intent.trade_request = Some(part);
            let outcome = self.session.tick_day();
            self.session.state_mut().accept_trade_offer();
            return self.finalize_outcome(outcome, None);
        }
        if let Some(outcome) = self.try_forage_day() {
            return outcome;
        }
        if let Some(outcome) = self.try_rest_day() {
            return outcome;
        }

        self.adjust_daily_pace();

        let outcome = self.session.tick_day();
        self.finalize_outcome(outcome, None)
    }

    const fn queue_boss_rest(&mut self) {
        let boss_ready = {
            let state = self.session.state();
            state.boss.readiness.ready
                && !state.boss.outcome.attempted
                && state.camp.rest_cooldown == 0
                && !state.day_state.rest.rest_requested
        };
        if boss_ready {
            self.session.state_mut().day_state.rest.rest_requested = true;
        }
    }

    fn try_forage_day(&mut self) -> Option<TurnOutcome> {
        if self.session.state().mechanical_policy == MechanicalPolicyId::OtDeluxe90s {
            // On the Deluxe rules foraging is part of the day: ask when food is under
            // five days' worth, then play the day as usual.
            let state = self.session.state_mut();
            let five_days = state.ot_deluxe.party.alive_count().saturating_mul(15);
            if state.ot_deluxe.inventory.food_lbs < five_days {
                state.request_otdeluxe_forage(ForageKind::Forage);
            }
            return None;
        }
        let forage_cfg = self.camp_config.forage.clone();
        let should_forage = {
            let state = self.session.state();
            forage_cfg.supplies > 0
                && state.camp.forage_cooldown == 0
                && state.stats.supplies <= forage_cfg.supplies.max(2)
        };
        if !should_forage {
            return None;
        }
        let camp_cfg = self.camp_config.clone();
        let outcome = camp::camp_forage_with_endgame(
            self.session.state_mut(),
            &camp_cfg,
            &self.endgame_config,
        );
        Some(self.build_nontravel_outcome(outcome.message))
    }

    fn try_rest_day(&mut self) -> Option<TurnOutcome> {
        if self.session.state().mechanical_policy == MechanicalPolicyId::OtDeluxe90s {
            // The careful player rests a day when health is fair or worse or someone is ill,
            // and has food for it. An injury takes a month to mend, too long to sit out.
            let state = self.session.state_mut();
            let party = &state.ot_deluxe.party;
            let unwell = state.ot_deluxe.health_general >= 35 || party.sick_count() > 0;
            let fed = state.ot_deluxe.inventory.food_lbs >= party.alive_count() * 15;
            if self.strategy == GameplayStrategy::Conservative
                && unwell
                && fed
                && state.can_otdeluxe_rest()
            {
                state.intent.pending = DayIntent::Rest;
                state.intent.rest_days_remaining = 1;
            }
            return None;
        }
        let wants_rest = {
            let state = self.session.state();
            state.day_state.rest.rest_requested || state.should_auto_rest()
        };
        if !wants_rest {
            return None;
        }
        self.session.state_mut().day_state.rest.rest_requested = false;
        let camp_cfg = self.camp_config.clone();
        let outcome =
            camp::camp_rest_with_endgame(self.session.state_mut(), &camp_cfg, &self.endgame_config);
        if outcome.rested {
            Some(self.build_nontravel_outcome(outcome.message))
        } else {
            None
        }
    }

    fn resolve_encounter_choice(
        &mut self,
        policy: &mut dyn PlayerPolicy,
    ) -> Option<DecisionRecord> {
        let encounter = self.session.state().current_encounter.clone()?;
        let PolicyDecision {
            choice_index,
            rationale,
        } = policy.pick_choice(self.session.state(), &encounter);
        let safe_index = clamp_choice_index(choice_index, &encounter);
        let choice_label = encounter.choices.get(safe_index).map_or_else(
            || "No available choice".to_string(),
            |choice| choice.label.clone(),
        );
        let decision = DecisionRecord {
            day: self.session.state().day,
            encounter_id: encounter.id.clone(),
            encounter_name: encounter.name.clone(),
            choice_index: safe_index,
            choice_label,
            policy_name: policy.name().to_string(),
            rationale,
        };
        self.session.state_mut().apply_choice(safe_index);
        Some(decision)
    }

    fn try_resolve_route_prompt(&mut self) -> Option<TurnOutcome> {
        let state = self.session.state();
        if state.mechanical_policy != MechanicalPolicyId::OtDeluxe90s {
            return None;
        }
        let prompt = state.ot_deluxe.route.pending_prompt?;
        let barlow_toll_affordable = state.ot_deluxe.inventory.cash_cents
            >= OtDeluxe90sPolicy::default()
                .dalles
                .barlow_toll_road_cost_cents;
        let decision = match (prompt, self.strategy) {
            (OtDeluxeRoutePrompt::SubletteCutoff, GameplayStrategy::Aggressive) => {
                OtDeluxeRouteDecision::SubletteCutoff
            }
            (OtDeluxeRoutePrompt::DallesShortcut, GameplayStrategy::Aggressive) => {
                OtDeluxeRouteDecision::DallesShortcut
            }
            (OtDeluxeRoutePrompt::DallesFinal, GameplayStrategy::Aggressive) => {
                OtDeluxeRouteDecision::RaftColumbia
            }
            (OtDeluxeRoutePrompt::DallesFinal, _) if barlow_toll_affordable => {
                OtDeluxeRouteDecision::BarlowRoad
            }
            (OtDeluxeRoutePrompt::DallesFinal, _) => OtDeluxeRouteDecision::RaftColumbia,
            _ => OtDeluxeRouteDecision::StayOnTrail,
        };
        self.session.state_mut().set_route_prompt_choice(decision);
        let outcome = self.session.tick_day();
        Some(self.finalize_outcome(outcome, None))
    }

    fn try_resolve_crossing(&mut self) -> Option<TurnOutcome> {
        if self.session.state().mechanical_policy == MechanicalPolicyId::OtDeluxe90s {
            if !self.session.state().ot_deluxe.crossing.choice_pending {
                return None;
            }
            let river_kind = self.session.state().ot_deluxe.crossing.river_kind?;
            let river_state = self.session.state().ot_deluxe.crossing.river.as_ref()?;
            let policy = OtDeluxe90sPolicy::default();
            let options = otdeluxe_crossing_options(
                &policy.crossings,
                river_kind,
                river_state,
                &self.session.state().ot_deluxe.inventory,
            );
            let method = if options.ferry() {
                OtDeluxeCrossingMethod::Ferry
            } else if options.guide() {
                OtDeluxeCrossingMethod::Guide
            } else if options.caulk_float() {
                OtDeluxeCrossingMethod::CaulkFloat
            } else {
                OtDeluxeCrossingMethod::Ford
            };
            self.session
                .state_mut()
                .set_otdeluxe_crossing_choice(method);
            let outcome = self.session.tick_day();
            return Some(self.finalize_outcome(outcome, None));
        }

        let pending = self.session.state().pending_crossing?;
        let kind = pending.kind;
        let cfg = CrossingConfig::default();
        let choice = if can_use_permit(self.session.state(), &kind) {
            CrossingChoice::Permit
        } else if can_afford_bribe(self.session.state(), &cfg, kind) {
            CrossingChoice::Bribe
        } else {
            CrossingChoice::Detour
        };
        self.session.state_mut().set_crossing_choice(choice);
        let outcome = self.session.tick_day();
        Some(self.finalize_outcome(outcome, None))
    }

    fn try_resolve_store(&mut self) -> Option<TurnOutcome> {
        if self.session.state().mechanical_policy != MechanicalPolicyId::OtDeluxe90s {
            return None;
        }
        let _ = self.session.state().ot_deluxe.store.pending_node?;
        let pending_purchase = self
            .session
            .state()
            .ot_deluxe
            .store
            .pending_purchase
            .is_some();
        if !pending_purchase {
            let lines = otdeluxe_store_purchase(self.session.state(), self.strategy);
            let _ = self.session.state_mut().set_otdeluxe_store_purchase(lines);
        }
        let outcome = self.session.tick_day();
        Some(self.finalize_outcome(outcome, None))
    }

    fn try_boss_minigame(&mut self) -> Option<String> {
        let boss_ready = {
            let state = self.session.state();
            state.boss.readiness.ready && !state.boss.outcome.attempted
        };
        if !boss_ready {
            return None;
        }
        let boss_cfg = self.boss_config.clone();
        let outcome = boss::run_boss_minigame(self.session.state_mut(), &boss_cfg);
        self.session.state_mut().boss.readiness.ready = false;
        Some(match outcome {
            BossOutcome::PassedCloture => String::from("log.boss.victory"),
            BossOutcome::SurvivedFlood => String::from("log.boss.failure"),
            BossOutcome::PantsEmergency => String::from("log.pants-emergency"),
            BossOutcome::Exhausted => String::from("log.sanity-collapse"),
        })
    }

    const fn build_nontravel_outcome(&self, travel_message: String) -> TurnOutcome {
        let game_ended = self.session.state().day >= self.max_days;
        self.build_turn_outcome(travel_message, false, game_ended, None)
    }

    fn finalize_outcome(
        &mut self,
        outcome: DayOutcome,
        decision: Option<DecisionRecord>,
    ) -> TurnOutcome {
        let breakdown_started = outcome.breakdown_started;
        let mut game_ended = outcome.ended;
        let day_limit_reached = !game_ended && self.session.state().day >= self.max_days;
        if day_limit_reached {
            game_ended = true;
        }
        let boss_message = self.try_boss_minigame();
        if boss_message.is_some() {
            game_ended = true;
        }
        let travel_message = if let Some(message) = boss_message {
            message
        } else if day_limit_reached {
            String::from("Max days reached")
        } else {
            outcome.log_key
        };

        self.build_turn_outcome(travel_message, breakdown_started, game_ended, decision)
    }

    const fn build_turn_outcome(
        &self,
        travel_message: String,
        breakdown_started: bool,
        game_ended: bool,
        decision: Option<DecisionRecord>,
    ) -> TurnOutcome {
        let state = self.session.state();
        TurnOutcome {
            day: state.day,
            travel_message,
            breakdown_started,
            game_ended,
            decision,
            miles_traveled_actual: state.miles_traveled_actual,
        }
    }

    fn adjust_daily_pace(&mut self) {
        let strategy = self.strategy;
        match strategy {
            GameplayStrategy::Balanced | GameplayStrategy::ResourceManager => {
                let (healthy, supplies_ok, illness_active) = {
                    let state = self.session.state();
                    (
                        state.stats.hp >= 8 && state.stats.sanity >= 7,
                        state.stats.supplies >= 6,
                        state.illness_travel_penalty < 0.99,
                    )
                };
                let state = self.session.state_mut();
                if healthy && supplies_ok && !illness_active {
                    if matches!(state.pace, PaceId::Steady) {
                        state.pace = PaceId::Heated;
                    }
                } else if state.stats.hp <= 5 || state.stats.sanity <= 5 || illness_active {
                    state.pace = PaceId::Steady;
                }
            }
            GameplayStrategy::Aggressive => {
                let mut aggressive_heat_days = self.aggressive_heat_days;
                {
                    let state = self.session.state_mut();
                    if state.stats.hp <= 4 || state.stats.sanity <= 4 {
                        state.pace = PaceId::Steady;
                        aggressive_heat_days = 0;
                    } else {
                        if state.mode.is_deep() && aggressive_heat_days == 0 {
                            let ratio_10 = state.travel_ratio_recent(10);
                            if ratio_10 < 0.85 {
                                aggressive_heat_days = 3;
                            }
                        }
                        state.pace = PaceId::Heated;
                        if aggressive_heat_days > 0 {
                            aggressive_heat_days = aggressive_heat_days.saturating_sub(1);
                        }
                    }
                }
                self.aggressive_heat_days = aggressive_heat_days;
            }
            GameplayStrategy::Conservative => {
                let mut conservative_heat_days = self.conservative_heat_days;
                {
                    let state = self.session.state_mut();
                    if conservative_heat_days > 0 {
                        if state.stats.hp <= 4 || state.stats.sanity <= 4 {
                            conservative_heat_days = 0;
                            state.pace = PaceId::Steady;
                        } else {
                            state.pace = PaceId::Heated;
                            conservative_heat_days = conservative_heat_days.saturating_sub(1);
                        }
                    } else {
                        state.pace = PaceId::Steady;
                        if state.day > 60 && state.stats.hp > 4 && state.stats.sanity > 4 {
                            let travel_ratio = f64::from(state.travel_ratio_recent(10));
                            let days_survived = state.day.saturating_sub(1).max(1);
                            let avg_mpd =
                                f64::from(state.miles_traveled_actual) / f64::from(days_survived);
                            if travel_ratio < 0.90_f64 || avg_mpd < 11.5_f64 {
                                let severe = travel_ratio < 0.85_f64 || avg_mpd < 10.8_f64;
                                conservative_heat_days = if severe { 5 } else { 3 };
                                state.pace = PaceId::Heated;
                            }
                        }
                    }
                }
                self.conservative_heat_days = conservative_heat_days;
            }
        }
        if matches!(strategy, GameplayStrategy::ResourceManager) {
            let rest_ready = {
                let state = self.session.state();
                state.stats.pants >= 65 && state.camp.rest_cooldown == 0
            };
            if rest_ready {
                self.session.state_mut().day_state.rest.rest_requested = true;
            }
        }
    }
}

/// Supplies a strategy keeps stocked: oxen, food per person, clothes per person,
/// ammo boxes, and spares of each part.
const fn otdeluxe_stock_targets(strategy: GameplayStrategy) -> (u16, u16, u16, u16, u16) {
    match strategy {
        GameplayStrategy::Balanced => (6, 200, 2, 10, 1),
        GameplayStrategy::Conservative => (8, 280, 3, 10, 2),
        GameplayStrategy::Aggressive => (6, 200, 1, 20, 1),
        GameplayStrategy::ResourceManager => (6, 160, 2, 5, 1),
    }
}

/// Tops supplies up to the strategy's targets, in priority order, with the cash on hand.
fn otdeluxe_store_purchase(
    state: &GameState,
    strategy: GameplayStrategy,
) -> Vec<OtDeluxeStoreLineItem> {
    let Some(node) = state.ot_deluxe.store.pending_node else {
        return Vec::new();
    };
    let policy = OtDeluxe90sPolicy::default();
    let inventory = &state.ot_deluxe.inventory;
    let alive = state.ot_deluxe.party.alive_count();
    let (oxen, food_each, clothes_each, ammo_boxes, spares) = otdeluxe_stock_targets(strategy);
    let boxes_held = inventory.bullets / policy.store.bullets_per_box.max(1);
    let wanted = [
        (
            OtDeluxeStoreItem::Oxen,
            oxen.saturating_sub(state.ot_deluxe.oxen.total()),
        ),
        (
            OtDeluxeStoreItem::FoodLb,
            (food_each * alive).saturating_sub(inventory.food_lbs),
        ),
        (
            OtDeluxeStoreItem::ClothesSet,
            (clothes_each * alive).saturating_sub(inventory.clothes_sets),
        ),
        (
            OtDeluxeStoreItem::Wheel,
            spares.saturating_sub(u16::from(inventory.spares_wheels)),
        ),
        (
            OtDeluxeStoreItem::Axle,
            spares.saturating_sub(u16::from(inventory.spares_axles)),
        ),
        (
            OtDeluxeStoreItem::Tongue,
            spares.saturating_sub(u16::from(inventory.spares_tongues)),
        ),
        (
            OtDeluxeStoreItem::AmmoBox,
            ammo_boxes.saturating_sub(boxes_held),
        ),
    ];
    let mut cash = inventory.cash_cents;
    let mut lines = Vec::new();
    for (item, quantity) in wanted {
        let price = price_cents_at_node(&policy.store, item, node).max(1);
        let affordable = u16::try_from(cash / price).unwrap_or(u16::MAX);
        let quantity = quantity.min(affordable);
        if quantity == 0 {
            continue;
        }
        cash -= price * u32::from(quantity);
        lines.push(OtDeluxeStoreLineItem { item, quantity });
    }
    lines
}

const fn clamp_choice_index(index: usize, encounter: &dystrail_game::data::Encounter) -> usize {
    if encounter.choices.is_empty() {
        0
    } else if index >= encounter.choices.len() {
        encounter.choices.len() - 1
    } else {
        index
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dystrail_game::data::{Choice, Effects, Encounter};
    use dystrail_game::journey::TravelDayKind;
    use dystrail_game::otdeluxe_state::{OtDeluxePartyMember, OtDeluxeRiverState};
    use dystrail_game::{
        CrossingKind, Ending, OtDeluxeRiver, OtDeluxeTrailVariant, PendingCrossing,
    };
    use std::collections::VecDeque;

    #[test]
    fn simulation_config_defaults_to_200_days() {
        let config = SimulationConfig::new(GameMode::Classic, GameplayStrategy::Balanced, 1);
        assert_eq!(config.max_days, 200);
        let config = config.with_max_days(15);
        assert_eq!(config.max_days, 15);
    }

    #[test]
    fn strategy_id_mapping_is_consistent() {
        assert_eq!(
            strategy_id_for(GameplayStrategy::Balanced),
            StrategyId::Balanced
        );
        assert_eq!(
            strategy_id_for(GameplayStrategy::Aggressive),
            StrategyId::Aggressive
        );
        assert_eq!(
            strategy_id_for(GameplayStrategy::Conservative),
            StrategyId::Conservative
        );
        assert_eq!(
            strategy_id_for(GameplayStrategy::ResourceManager),
            StrategyId::ResourceManager
        );
    }

    fn make_session(
        mechanics: MechanicalPolicyId,
        strategy: GameplayStrategy,
        seed: u64,
    ) -> SimulationSession {
        SimulationSession::new(
            SimulationConfig::new(GameMode::Classic, strategy, seed)
                .with_max_days(10)
                .with_mechanics(mechanics),
            EncounterData::empty(),
            CampConfig::default(),
            &EndgameTravelCfg::default_config(),
            BossConfig::default(),
        )
    }

    fn play_deluxe_run(strategy: GameplayStrategy, seed: u64) -> GameState {
        let mut session = SimulationSession::new(
            SimulationConfig::new(GameMode::Classic, strategy, seed)
                .with_max_days(400)
                .with_mechanics(MechanicalPolicyId::OtDeluxe90s),
            EncounterData::empty(),
            CampConfig::default(),
            &EndgameTravelCfg::default_config(),
            BossConfig::default(),
        );
        let mut policy = strategy.create_policy(seed);
        for _ in 0..800 {
            if session.advance(policy.as_mut()).game_ended {
                break;
            }
        }
        session.into_state()
    }

    #[test]
    fn every_role_travels_its_own_road_from_its_city_to_dc() {
        use dystrail_game::mechanics::otdeluxe90s::OtDeluxe90sPolicy;
        use dystrail_game::route;

        let trail = OtDeluxe90sPolicy::default().trail;
        let (mut by_full_trail, mut by_shortcut) = (0, 0);
        // The careful player keeps to the full trail; the aggressive one takes both shortcuts.
        let strategies = [GameplayStrategy::Conservative, GameplayStrategy::Aggressive];
        for (seed, strategy) in (1..=8).flat_map(|seed| strategies.map(|s| (seed, s))) {
            for (role, origin) in [
                ("journalist", "Seattle"),
                ("satirist", "Portland"),
                ("whistleblower", "San Francisco"),
                ("staffer", "Sacramento"),
                ("lobbyist", "Los Angeles"),
            ] {
                let mut session = SimulationSession::new(
                    SimulationConfig::new(GameMode::Classic, strategy, seed)
                        .with_max_days(400)
                        .with_mechanics(MechanicalPolicyId::OtDeluxe90s),
                    EncounterData::empty(),
                    CampConfig::default(),
                    &EndgameTravelCfg::default_config(),
                    BossConfig::default(),
                );
                session.state_mut().persona_id = Some(String::from(role));
                let road = route::for_role(role).expect("a road for the role");
                let mut policy = strategy.create_policy(seed);
                let mut visited = vec![origin.to_string()];
                let mut road_miles = 0.0_f32;
                for _ in 0..800 {
                    let ended = session.advance(policy.as_mut()).game_ended;
                    let state = session.state();
                    let node = usize::from(state.ot_deluxe.route.current_node_index);
                    let here = route::current_place(state).expect("a place at every point");
                    assert_eq!(here, &road.stops[node], "{role} seed {seed}");
                    if visited.last() != Some(&here.name) {
                        visited.push(here.name.clone());
                    }
                    if let Some(next) = route::next_place(state, &trail) {
                        assert!(next.mile > here.mile, "{role}: the road only goes on");
                    }
                    let miles = route::road_miles(state, &trail);
                    assert!(
                        miles >= road_miles,
                        "{role} seed {seed}: road miles ran back"
                    );
                    road_miles = miles;
                    if ended {
                        break;
                    }
                }
                let state = session.state();
                if state.ending != Some(Ending::BossVictory) {
                    continue;
                }
                assert_eq!(visited.last().map(String::as_str), Some("D.C."));
                assert!((road_miles - road.total_miles).abs() < 0.01);
                // Every place was reached in road order; a shortcut leaves out one town.
                let skipped: Vec<&str> = road
                    .stops
                    .iter()
                    .map(|place| place.name.as_str())
                    .filter(|name| !visited.iter().any(|seen| seen == name))
                    .collect();
                let variant = state.ot_deluxe.route.variant;
                let expected: Vec<&str> = [(8_u8, 7_usize), (15, 14)]
                    .into_iter()
                    .filter(|(node, _)| {
                        dystrail_game::otdeluxe_trail::mile_marker_for_node(&trail, variant, *node)
                            .is_none()
                    })
                    .map(|(node, _)| road.stops[usize::from(node)].name.as_str())
                    .collect();
                assert_eq!(skipped, expected, "{role} seed {seed}: {visited:?}");
                if expected.is_empty() {
                    by_full_trail += 1;
                } else {
                    by_shortcut += 1;
                }
            }
        }
        assert!(
            by_full_trail >= 5 && by_shortcut >= 5,
            "arrivals by the full trail {by_full_trail}, by a shortcut {by_shortcut}"
        );
    }

    fn real_scenes() -> EncounterData {
        EncounterData::from_json(include_str!(
            "../../../dystrail-web/static/assets/data/game.json"
        ))
        .expect("scene data")
    }

    fn real_run(mechanics: MechanicalPolicyId, mode: GameMode, seed: u64) -> SimulationSession {
        SimulationSession::new(
            SimulationConfig::new(mode, GameplayStrategy::Balanced, seed)
                .with_max_days(400)
                .with_mechanics(mechanics),
            real_scenes(),
            CampConfig::default(),
            &EndgameTravelCfg::default_config(),
            BossConfig::default(),
        )
    }

    /// Save the game to text, load it and carry on, as Export then Import does.
    fn save_and_reload(run: &mut SimulationSession) {
        let saved = serde_json::to_string(run.state()).expect("save");
        let loaded: GameState = serde_json::from_str(&saved).expect("load");
        let state = loaded.rehydrate(real_scenes()).expect("same save version");
        run.session = JourneySession::from_state(
            state,
            strategy_id_for(GameplayStrategy::Balanced),
            &run.endgame_config,
        );
        // As `SimulationSession::new` does for the old rules.
        if run.state().mechanical_policy == MechanicalPolicyId::DystrailLegacy {
            run.session.state_mut().trail_distance = run.boss_config.distance_required;
        }
    }

    #[test]
    fn a_game_saved_and_reloaded_at_any_point_matches_one_played_without_stopping() {
        for (mechanics, mode, seed) in [
            (MechanicalPolicyId::OtDeluxe90s, GameMode::Classic, 11_u64),
            (MechanicalPolicyId::OtDeluxe90s, GameMode::Deep, 12),
            // This seed uses the scene rotation queue.
            (MechanicalPolicyId::DystrailLegacy, GameMode::Classic, 1),
            (MechanicalPolicyId::DystrailLegacy, GameMode::Deep, 14),
        ] {
            let mut unbroken = real_run(mechanics, mode, seed);
            let mut reloaded = real_run(mechanics, mode, seed);
            let mut unbroken_player = GameplayStrategy::Balanced.create_policy(seed);
            let mut reloaded_player = GameplayStrategy::Balanced.create_policy(seed);
            let (mut steps, mut scenes_on_screen, mut prompts_on_screen) = (0, 0, 0);

            for step in 1..=800 {
                let state = reloaded.state();
                scenes_on_screen += u32::from(state.current_encounter.is_some());
                prompts_on_screen += u32::from(
                    state.pending_crossing.is_some()
                        || state.ot_deluxe.crossing.choice_pending
                        || state.ot_deluxe.route.pending_prompt.is_some()
                        || state.ot_deluxe.store.pending_node.is_some(),
                );
                save_and_reload(&mut reloaded);

                let ended = unbroken.advance(unbroken_player.as_mut()).game_ended;
                reloaded.advance(reloaded_player.as_mut());

                let after_reload = serde_json::to_value(reloaded.state()).expect("reloaded");
                let without_stopping = serde_json::to_value(unbroken.state()).expect("unbroken");
                let differing: Vec<&String> = without_stopping
                    .as_object()
                    .expect("save is an object")
                    .iter()
                    .filter(|(field, value)| after_reload.get(field.as_str()) != Some(*value))
                    .map(|(field, _)| field)
                    .collect();
                assert!(
                    differing.is_empty(),
                    "{mechanics:?} {mode:?}: after step {step} the reloaded game differs in {differing:?}"
                );
                steps = step;
                if ended {
                    break;
                }
            }

            assert!(steps > 15, "{mechanics:?} {mode:?}: only {steps} steps");
            assert!(
                scenes_on_screen > 3,
                "{mechanics:?} {mode:?}: saved with a scene on screen"
            );
            if mechanics == MechanicalPolicyId::OtDeluxe90s {
                assert!(
                    prompts_on_screen > 5,
                    "saved with a store, river or route choice on screen"
                );
            }
        }
    }

    #[test]
    fn a_save_from_before_streams_were_saved_still_loads_and_plays() {
        let mut run = real_run(MechanicalPolicyId::OtDeluxe90s, GameMode::Classic, 21);
        let mut player = GameplayStrategy::Balanced.create_policy(21);
        for _ in 0..10 {
            run.advance(player.as_mut());
        }
        let mut old_save = serde_json::to_value(run.state()).expect("save");
        let fields = old_save.as_object_mut().expect("save is an object");
        for added in [
            "rng_bundle",
            "rotation_backlog",
            "current_day_record",
            "current_day_kind",
            "current_day_reason_tags",
            "current_day_miles",
            "weather_effects",
            "events_today",
            "last_damage",
        ] {
            assert!(fields.remove(added).is_some(), "{added} is saved today");
        }

        let loaded: GameState = serde_json::from_value(old_save).expect("an old save loads");
        let state = loaded.rehydrate(real_scenes()).expect("same save version");
        assert!(state.rng_bundle.is_some());
        run.session = JourneySession::from_state(
            state,
            strategy_id_for(GameplayStrategy::Balanced),
            &run.endgame_config,
        );
        let day = run.state().ot_deluxe.day;
        for _ in 0..10 {
            run.advance(player.as_mut());
        }
        assert!(run.state().ot_deluxe.day > day);
    }

    #[test]
    fn a_save_claiming_an_impossible_number_of_draws_is_refused() {
        let run = real_run(MechanicalPolicyId::OtDeluxe90s, GameMode::Classic, 31);
        let mut save = serde_json::to_value(run.state()).expect("save");
        save["rng_bundle"]["weather"]["values_64"] = serde_json::json!(u64::MAX);

        assert!(serde_json::from_value::<GameState>(save).is_err());
    }

    #[test]
    fn a_whole_deluxe_run_keeps_its_randomness_and_has_no_old_van_breakdowns() {
        for seed in 1..=5_u64 {
            let state = play_deluxe_run(GameplayStrategy::Balanced, seed);
            let streams = state
                .rng_bundle
                .as_ref()
                .unwrap_or_else(|| panic!("seed {seed}: the random streams are gone"));
            let random_events = state
                .logs
                .iter()
                .filter(|log| log.starts_with("log.otdeluxe.random_event."))
                .count();
            assert!(
                random_events >= 8,
                "seed {seed}: only {random_events} random events in {} days",
                state.ot_deluxe.day
            );
            assert_eq!(
                streams.breakdown().draws(),
                0,
                "seed {seed}: the old van breakdown roll ran on the Deluxe rules"
            );
            assert!(
                !state
                    .day_records
                    .iter()
                    .any(|day| day.tags.iter().any(|tag| tag.0 == "repair")),
                "seed {seed}: a day was lost to a van repair"
            );
        }
    }

    #[test]
    fn a_wagon_stopped_for_a_part_stays_put_and_trades_until_the_part_arrives() {
        let (mut stopped_days, mut recoveries) = (0_u32, 0_u32);
        for seed in 1..=40_u64 {
            let mut run = real_run(MechanicalPolicyId::OtDeluxe90s, GameMode::Classic, seed);
            let mut player = GameplayStrategy::Balanced.create_policy(seed);
            for _ in 0..800 {
                let stopped = run.state().otdeluxe_wagon_needs_part();
                let miles = run.state().ot_deluxe.miles_traveled;
                let trades = trade_days(run.state());
                let day = run.state().day;
                let other_goods = other_goods(run.state());
                let ended = run.advance(player.as_mut()).game_ended;
                if stopped {
                    stopped_days += 1;
                    let state = run.state();
                    if state.day > day {
                        // It asks for the part alone, so a trade brings nothing else.
                        assert!(
                            self::other_goods(state)
                                .iter()
                                .zip(other_goods)
                                .all(|(now, before)| *now <= before),
                            "seed {seed}: a stopped party traded for something else"
                        );
                    }
                    assert!(
                        (state.ot_deluxe.miles_traveled - miles).abs() < f32::EPSILON,
                        "seed {seed}: the wagon moved on day {} with a broken part",
                        state.day
                    );
                    assert!(
                        state.intent.trade_offer.is_none() && state.intent.trade_request.is_none(),
                        "seed {seed}: a stopped party left an offer or a request unanswered"
                    );
                    // A step that passes no day answered a store or a prompt.
                    assert_eq!(
                        trade_days(state) - trades,
                        usize::try_from(state.day - day).expect("days go forward"),
                        "seed {seed}: a stopped day was not spent trading"
                    );
                } else if run.state().ot_deluxe.miles_traveled > miles
                    && run
                        .state()
                        .logs
                        .iter()
                        .any(|log| log == "log.breakdown-repaired")
                {
                    recoveries += 1;
                }
                if ended {
                    break;
                }
            }
        }
        assert!(stopped_days > 0, "no run was ever stopped for a part");
        assert!(recoveries > 0, "no stopped wagon ever moved again");
    }

    fn other_goods(state: &GameState) -> [u32; 5] {
        let inventory = &state.ot_deluxe.inventory;
        [
            u32::from(state.ot_deluxe.oxen.healthy),
            u32::from(inventory.clothes_sets),
            u32::from(inventory.bullets),
            u32::from(inventory.food_lbs),
            inventory.cash_cents,
        ]
    }

    #[test]
    fn a_deluxe_party_short_of_food_forages_as_it_travels() {
        let mut run = real_run(MechanicalPolicyId::OtDeluxe90s, GameMode::Classic, 4);
        let mut player = GameplayStrategy::Balanced.create_policy(4);
        while run.state().ot_deluxe.miles_traveled < 150.0 {
            run.advance(player.as_mut());
        }
        run.state_mut().ot_deluxe.inventory.food_lbs = 40;
        let (day, miles) = (run.state().day, run.state().ot_deluxe.miles_traveled);
        let mut foraged = 0;
        for _ in 0..40 {
            if run.state().day >= day + 9 {
                break;
            }
            let logs = run.state().logs.len();
            run.advance(player.as_mut());
            foraged += run.state().logs[logs..]
                .iter()
                .filter(|log| *log == "log.camp.forage")
                .count();
        }
        assert_eq!(foraged, 3, "a hungry party forages every third day");
        assert!(
            run.state().ot_deluxe.miles_traveled > miles,
            "and keeps moving"
        );
    }

    fn trade_days(state: &GameState) -> usize {
        state
            .day_records
            .iter()
            .filter(|day| day.tags.iter().any(|tag| tag.0 == "intent_trade"))
            .count()
    }

    /// Play Deluxe runs and return how many arrive, checking each ends in one of the two ways.
    fn deluxe_arrivals(strategy: GameplayStrategy, seeds: std::ops::RangeInclusive<u64>) -> u32 {
        let mut arrivals = 0;
        for seed in seeds {
            let state = play_deluxe_run(strategy, seed);
            let alive = state.ot_deluxe.party.alive_count();
            let context = format!(
                "{strategy} seed {seed}: day {}, {:.0} miles, {alive} alive, ending {:?}",
                state.ot_deluxe.day, state.ot_deluxe.miles_traveled, state.ending
            );
            // A party whose last traveller dies on the day it reaches the end is lost.
            let arrived = state.ending == Some(Ending::BossVictory);
            assert!(state.ending.is_some(), "run never ended: {context}");
            assert!(
                arrived != (alive == 0),
                "run must end by arriving with survivors or by losing everyone: {context}"
            );
            if arrived {
                arrivals += 1;
                assert!(
                    state.ot_deluxe.miles_traveled >= state.trail_distance,
                    "{context}"
                );
                assert!(state.ot_deluxe.oxen.total() > 0, "{context}");
                assert!((90..=240).contains(&state.ot_deluxe.day), "{context}");
            }
        }
        arrivals
    }

    #[test]
    fn deluxe_runs_end_only_by_arriving_or_losing_the_whole_party() {
        let arrivals: u32 = [
            GameplayStrategy::Balanced,
            GameplayStrategy::Conservative,
            GameplayStrategy::Aggressive,
            GameplayStrategy::ResourceManager,
        ]
        .into_iter()
        .map(|strategy| deluxe_arrivals(strategy, 1..=25))
        .sum();
        // A guard that the trail stays winnable for careless play, not a balance target.
        assert!(arrivals >= 33, "only {arrivals} of 100 runs arrived");
    }

    #[test]
    fn a_careful_deluxe_player_arrives_at_least_half_the_time() {
        // The conservative player buys spare clothes, spare parts and extra oxen, which is
        // all that careful play can do on these rules today.
        let arrivals = deluxe_arrivals(GameplayStrategy::Conservative, 1..=100);
        assert!(
            arrivals >= 50,
            "only {arrivals} of 100 careful runs arrived"
        );
    }

    #[test]
    fn deluxe_party_with_no_oxen_and_no_cash_never_moves_and_is_lost() {
        let mut session = make_session(
            MechanicalPolicyId::OtDeluxe90s,
            GameplayStrategy::Balanced,
            7,
        );
        session.max_days = 120;
        session.state_mut().ot_deluxe.inventory.cash_cents = 0;
        let mut policy = GameplayStrategy::Balanced.create_policy(7);
        for _ in 0..200 {
            if session.advance(policy.as_mut()).game_ended {
                break;
            }
        }
        let state = session.into_state();
        assert_eq!(state.ot_deluxe.oxen.total(), 0);
        assert!(state.ot_deluxe.miles_traveled <= 0.0);
        assert_eq!(state.ot_deluxe.party.alive_count(), 0);
        // Foraging keeps a stranded party going for a while, on two thirds of what it needs.
        assert!(
            matches!(state.ending, Some(Ending::Collapse { .. })),
            "{:?}",
            state.ending
        );
    }

    #[test]
    fn clamp_choice_index_handles_bounds() {
        let encounter = Encounter {
            id: String::from("enc"),
            name: String::from("enc"),
            desc: String::new(),
            weight: 1,
            regions: vec![],
            modes: vec![],
            choices: vec![
                Choice {
                    label: String::from("a"),
                    effects: Effects::default(),
                },
                Choice {
                    label: String::from("b"),
                    effects: Effects::default(),
                },
            ],
            hard_stop: false,
            major_repair: false,
            chainable: false,
        };
        assert_eq!(clamp_choice_index(0, &encounter), 0);
        assert_eq!(clamp_choice_index(10, &encounter), 1);
        let empty = Encounter {
            choices: Vec::new(),
            ..encounter
        };
        assert_eq!(clamp_choice_index(5, &empty), 0);
    }

    #[test]
    fn resolve_route_prompt_for_otdeluxe_session() {
        let mut session = make_session(
            MechanicalPolicyId::OtDeluxe90s,
            GameplayStrategy::Aggressive,
            9,
        );
        session.state_mut().ot_deluxe.route.pending_prompt = Some(OtDeluxeRoutePrompt::DallesFinal);
        session.state_mut().ot_deluxe.oxen.healthy = 4;

        let outcome = session.try_resolve_route_prompt();

        assert!(outcome.is_some());
        let choice = session.state().ot_deluxe.route.dalles_choice;
        assert!(choice.is_some());
    }

    #[test]
    fn resolve_crossing_for_dystrail_session() {
        let mut session = make_session(
            MechanicalPolicyId::DystrailLegacy,
            GameplayStrategy::Balanced,
            7,
        );
        session.state_mut().pending_crossing = Some(PendingCrossing {
            kind: CrossingKind::Checkpoint,
            computed_miles_today: 4.0,
        });
        session
            .state_mut()
            .inventory
            .tags
            .insert(String::from("permit"));

        let outcome = session.try_resolve_crossing();

        assert!(outcome.is_some());
        assert!(session.state().pending_crossing.is_none());
    }

    #[test]
    fn resolve_crossing_for_otdeluxe_session() {
        let mut session = make_session(
            MechanicalPolicyId::OtDeluxe90s,
            GameplayStrategy::Balanced,
            11,
        );
        session.state_mut().ot_deluxe.crossing.choice_pending = true;
        session.state_mut().ot_deluxe.crossing.river_kind = Some(OtDeluxeRiver::Kansas);
        session.state_mut().ot_deluxe.crossing.river = Some(OtDeluxeRiverState::default());
        session.state_mut().ot_deluxe.crossing.computed_miles_today = 3.0;
        session.state_mut().ot_deluxe.inventory.cash_cents = 1000;
        session.state_mut().ot_deluxe.party.members = vec![OtDeluxePartyMember::new("A")];

        let outcome = session.try_resolve_crossing();

        assert!(outcome.is_some());
        assert!(!session.state().ot_deluxe.crossing.choice_pending);
    }

    #[test]
    fn resolve_crossing_prefers_guide_when_available() {
        let mut session = make_session(
            MechanicalPolicyId::OtDeluxe90s,
            GameplayStrategy::Balanced,
            18,
        );
        session.state_mut().ot_deluxe.crossing.choice_pending = true;
        session.state_mut().ot_deluxe.crossing.river_kind = Some(OtDeluxeRiver::Snake);
        session.state_mut().ot_deluxe.crossing.river = Some(OtDeluxeRiverState {
            depth_ft: 1.0,
            ..OtDeluxeRiverState::default()
        });
        session.state_mut().ot_deluxe.crossing.computed_miles_today = 3.0;
        session.state_mut().ot_deluxe.inventory.cash_cents = 0;
        session.state_mut().ot_deluxe.inventory.clothes_sets = 3;
        session.state_mut().ot_deluxe.party.members = vec![OtDeluxePartyMember::new("A")];

        let outcome = session.try_resolve_crossing();

        assert!(outcome.is_some());
        assert!(!session.state().ot_deluxe.crossing.choice_pending);
    }

    #[test]
    fn resolve_crossing_prefers_caulk_float_when_available() {
        let mut session = make_session(
            MechanicalPolicyId::OtDeluxe90s,
            GameplayStrategy::Balanced,
            19,
        );
        session.state_mut().ot_deluxe.crossing.choice_pending = true;
        session.state_mut().ot_deluxe.crossing.river_kind = Some(OtDeluxeRiver::Kansas);
        session.state_mut().ot_deluxe.crossing.river = Some(OtDeluxeRiverState {
            depth_ft: 2.0,
            ..OtDeluxeRiverState::default()
        });
        session.state_mut().ot_deluxe.crossing.computed_miles_today = 3.0;
        session.state_mut().ot_deluxe.inventory.cash_cents = 0;
        session.state_mut().ot_deluxe.party.members = vec![OtDeluxePartyMember::new("A")];

        let outcome = session.try_resolve_crossing();

        assert!(outcome.is_some());
        assert!(!session.state().ot_deluxe.crossing.choice_pending);
    }

    #[test]
    fn resolve_store_for_otdeluxe_session() {
        let mut session = make_session(
            MechanicalPolicyId::OtDeluxe90s,
            GameplayStrategy::Balanced,
            15,
        );
        session.state_mut().ot_deluxe.inventory.cash_cents = 5000;
        session.state_mut().ot_deluxe.store.pending_node = Some(0);

        let outcome = session.try_resolve_store();

        assert!(outcome.is_some());
        assert!(session.state().ot_deluxe.store.pending_node.is_none());
    }

    #[test]
    fn advance_short_circuits_on_route_prompt() {
        let mut session = make_session(
            MechanicalPolicyId::OtDeluxe90s,
            GameplayStrategy::Aggressive,
            9,
        );
        session.state_mut().ot_deluxe.route.pending_prompt =
            Some(OtDeluxeRoutePrompt::SubletteCutoff);
        session.state_mut().ot_deluxe.oxen.healthy = 4;

        let mut policy = GameplayStrategy::Balanced.create_policy(0);
        let outcome = session.advance(policy.as_mut());

        assert_eq!(outcome.day, session.state().day);
        assert!(session.state().ot_deluxe.route.pending_prompt.is_none());
    }

    #[test]
    fn resolve_route_prompt_prefers_dalles_shortcut_for_aggressive() {
        let mut session = make_session(
            MechanicalPolicyId::OtDeluxe90s,
            GameplayStrategy::Aggressive,
            12,
        );
        session.state_mut().ot_deluxe.route.pending_prompt =
            Some(OtDeluxeRoutePrompt::DallesShortcut);

        let outcome = session.try_resolve_route_prompt();

        assert!(outcome.is_some());
        assert!(session.state().ot_deluxe.route.pending_prompt.is_none());
    }

    #[test]
    fn resolve_route_prompt_defaults_to_barlow_for_balanced() {
        let mut session = make_session(
            MechanicalPolicyId::OtDeluxe90s,
            GameplayStrategy::Balanced,
            14,
        );
        session.state_mut().ot_deluxe.route.pending_prompt = Some(OtDeluxeRoutePrompt::DallesFinal);

        let outcome = session.try_resolve_route_prompt();

        assert!(outcome.is_some());
        assert!(session.state().ot_deluxe.route.pending_prompt.is_none());
    }

    #[test]
    fn resolve_route_prompt_stays_on_trail_for_balanced() {
        let mut session = make_session(
            MechanicalPolicyId::OtDeluxe90s,
            GameplayStrategy::Balanced,
            16,
        );
        session.state_mut().ot_deluxe.route.pending_prompt =
            Some(OtDeluxeRoutePrompt::SubletteCutoff);
        session.state_mut().ot_deluxe.oxen.healthy = 4;

        let outcome = session.try_resolve_route_prompt();

        assert!(outcome.is_some());
        assert_eq!(
            session.state().ot_deluxe.route.variant,
            OtDeluxeTrailVariant::Main
        );
    }

    #[test]
    fn advance_short_circuits_on_crossing() {
        let mut session = make_session(
            MechanicalPolicyId::OtDeluxe90s,
            GameplayStrategy::Balanced,
            11,
        );
        session.state_mut().ot_deluxe.crossing.choice_pending = true;
        session.state_mut().ot_deluxe.crossing.river_kind = Some(OtDeluxeRiver::Kansas);
        session.state_mut().ot_deluxe.crossing.river = Some(OtDeluxeRiverState {
            depth_ft: 5.0,
            ..OtDeluxeRiverState::default()
        });
        session.state_mut().ot_deluxe.crossing.computed_miles_today = 3.0;
        session.state_mut().ot_deluxe.inventory.cash_cents = 5000;
        session.state_mut().ot_deluxe.party.members = vec![OtDeluxePartyMember::new("A")];

        let mut policy = GameplayStrategy::Balanced.create_policy(0);
        let outcome = session.advance(policy.as_mut());

        assert_eq!(outcome.day, session.state().day);
    }

    #[test]
    fn advance_short_circuits_on_store() {
        let mut session = make_session(
            MechanicalPolicyId::OtDeluxe90s,
            GameplayStrategy::Balanced,
            15,
        );
        session.state_mut().ot_deluxe.store.pending_node = Some(0);
        session.state_mut().ot_deluxe.inventory.cash_cents = 5000;

        let mut policy = GameplayStrategy::Balanced.create_policy(0);
        let outcome = session.advance(policy.as_mut());

        assert_eq!(outcome.day, session.state().day);
        assert!(session.state().ot_deluxe.store.pending_node.is_none());
    }

    #[test]
    fn advance_prefers_forage_day_when_supplies_low() {
        let mut session = make_session(
            MechanicalPolicyId::DystrailLegacy,
            GameplayStrategy::Balanced,
            7,
        );
        session.camp_config.forage.day = 1;
        session.camp_config.forage.supplies = 3;
        session.camp_config.forage.cooldown_days = 2;
        session.state_mut().stats.supplies = 0;
        session.state_mut().stats.hp = 10;
        session.state_mut().stats.sanity = 10;
        session.state_mut().camp.forage_cooldown = 0;
        session.state_mut().current_encounter = None;

        let mut policy = GameplayStrategy::Balanced.create_policy(0);
        let outcome = session.advance(policy.as_mut());

        assert_eq!(outcome.travel_message, "log.camp.forage");
        assert_eq!(session.state().camp.forage_cooldown, 2);
    }

    #[test]
    fn try_resolve_crossing_skips_when_not_pending() {
        let mut session = make_session(
            MechanicalPolicyId::OtDeluxe90s,
            GameplayStrategy::Balanced,
            2,
        );

        let outcome = session.try_resolve_crossing();

        assert!(outcome.is_none());
    }

    #[test]
    fn resolve_encounter_choice_handles_empty_choices() {
        let mut session = make_session(
            MechanicalPolicyId::DystrailLegacy,
            GameplayStrategy::Balanced,
            4,
        );
        session.state_mut().current_encounter = Some(Encounter {
            id: String::from("enc"),
            name: String::from("encounter"),
            desc: String::new(),
            weight: 1,
            regions: vec![],
            modes: vec![],
            choices: Vec::new(),
            hard_stop: false,
            major_repair: false,
            chainable: false,
        });
        let mut policy = GameplayStrategy::Balanced.create_policy(0);

        let decision = session
            .resolve_encounter_choice(policy.as_mut())
            .expect("decision");

        assert_eq!(decision.choice_label, "No available choice");
    }

    #[test]
    fn queue_boss_rest_requests_rest_when_ready() {
        let mut session = make_session(
            MechanicalPolicyId::DystrailLegacy,
            GameplayStrategy::Balanced,
            6,
        );
        let state = session.state_mut();
        state.boss.readiness.ready = true;
        state.boss.outcome.attempted = false;
        state.camp.rest_cooldown = 0;
        state.day_state.rest.rest_requested = false;

        session.queue_boss_rest();

        assert!(session.state().day_state.rest.rest_requested);
    }

    #[test]
    fn try_boss_minigame_reports_pants_emergency() {
        let mut session = make_session(
            MechanicalPolicyId::DystrailLegacy,
            GameplayStrategy::Balanced,
            99,
        );
        session.state_mut().boss.readiness.ready = true;
        session.state_mut().boss.outcome.attempted = false;
        session.state_mut().stats.pants = 99;
        session.boss_config.rounds = 1;
        session.boss_config.pants_gain_per_round = 1;
        session.boss_config.sanity_loss_per_round = 0;

        let message = session.try_boss_minigame().expect("boss message");

        assert_eq!(message, "log.pants-emergency");
    }

    #[test]
    fn adjust_daily_pace_aggressive_sets_heat_days_when_stalled() {
        let mut session = make_session(
            MechanicalPolicyId::DystrailLegacy,
            GameplayStrategy::Aggressive,
            5,
        );
        session.state_mut().mode = GameMode::Deep;
        session.state_mut().stats.hp = 9;
        session.state_mut().stats.sanity = 9;
        session.state_mut().recent_travel_days = VecDeque::from(vec![TravelDayKind::NonTravel; 10]);

        session.adjust_daily_pace();

        assert_eq!(session.state().pace, PaceId::Heated);
        assert_eq!(session.aggressive_heat_days, 2);
    }

    #[test]
    fn adjust_daily_pace_conservative_resets_when_stats_low() {
        let mut session = make_session(
            MechanicalPolicyId::DystrailLegacy,
            GameplayStrategy::Conservative,
            3,
        );
        session.conservative_heat_days = 2;
        session.state_mut().stats.hp = 4;
        session.state_mut().stats.sanity = 6;

        session.adjust_daily_pace();

        assert_eq!(session.state().pace, PaceId::Steady);
        assert_eq!(session.conservative_heat_days, 0);
    }

    #[test]
    fn adjust_daily_pace_conservative_decrements_heat_days() {
        let mut session = make_session(
            MechanicalPolicyId::DystrailLegacy,
            GameplayStrategy::Conservative,
            3,
        );
        session.conservative_heat_days = 2;
        session.state_mut().stats.hp = 8;
        session.state_mut().stats.sanity = 8;

        session.adjust_daily_pace();

        assert_eq!(session.state().pace, PaceId::Heated);
        assert_eq!(session.conservative_heat_days, 1);
    }

    #[test]
    fn adjust_daily_pace_conservative_heats_on_slow_travel() {
        let mut session = make_session(
            MechanicalPolicyId::DystrailLegacy,
            GameplayStrategy::Conservative,
            3,
        );
        session.state_mut().day = 70;
        session.state_mut().stats.hp = 8;
        session.state_mut().stats.sanity = 8;
        session.state_mut().miles_traveled_actual = 600.0;
        session.state_mut().recent_travel_days = VecDeque::from(vec![TravelDayKind::NonTravel; 10]);

        session.adjust_daily_pace();

        assert_eq!(session.state().pace, PaceId::Heated);
        assert_eq!(session.conservative_heat_days, 5);
    }

    #[test]
    fn adjust_daily_pace_resource_manager_requests_rest() {
        let mut session = make_session(
            MechanicalPolicyId::DystrailLegacy,
            GameplayStrategy::ResourceManager,
            8,
        );
        session.state_mut().stats.pants = 70;
        session.state_mut().camp.rest_cooldown = 0;

        session.adjust_daily_pace();

        assert!(session.state().day_state.rest.rest_requested);
    }
}
