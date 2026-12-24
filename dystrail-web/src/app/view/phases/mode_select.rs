use crate::app::phase::Phase;
use crate::app::state::AppState;
#[cfg(any(test, target_arch = "wasm32"))]
use crate::game::data::EncounterData;
#[cfg(any(test, target_arch = "wasm32"))]
use crate::game::seed::{decode_to_seed, generate_code_from_entropy};
use crate::game::state::GameMode;
use crate::pages::mode_select::ModeSelectPage;
use yew::prelude::*;

#[cfg(target_arch = "wasm32")]
fn next_entropy() -> u64 {
    js_sys::Date::now().to_bits()
}

#[cfg(any(test, target_arch = "wasm32"))]
struct ModeSelectionOutcome {
    state: crate::game::GameState,
    seed: u64,
    code: AttrValue,
    phase: Phase,
}

#[cfg(any(test, target_arch = "wasm32"))]
fn build_mode_selection_outcome(
    pending_state: Option<crate::game::GameState>,
    data: &EncounterData,
    mode: GameMode,
    entropy: u64,
) -> Option<ModeSelectionOutcome> {
    let is_deep = matches!(mode, GameMode::Deep);
    let code = generate_code_from_entropy(is_deep, entropy);
    let (decoded_deep, seed) = decode_to_seed(&code)?;
    let base = pending_state.unwrap_or_default();
    let mut gs = base.with_seed(
        seed,
        if decoded_deep {
            GameMode::Deep
        } else {
            GameMode::Classic
        },
        data.clone(),
    );
    gs.begin_otdeluxe_run(crate::game::OtDeluxeOccupation::Banker);
    let phase = crate::app::phase::phase_for_state(&gs);
    Some(ModeSelectionOutcome {
        state: gs,
        seed,
        code: AttrValue::from(code),
        phase,
    })
}

pub fn render_mode_select(state: &AppState) -> Html {
    let on_back = {
        let phase = state.phase.clone();
        Callback::from(move |()| phase.set(Phase::Persona))
    };

    let on_continue = {
        let pending_handle = state.pending_state.clone();
        let data_handle = state.data.clone();
        let code_handle = state.code.clone();
        let run_seed_handle = state.run_seed.clone();
        let phase_handle = state.phase.clone();
        let session_handle = state.session.clone();
        let logs_handle = state.logs.clone();
        let endgame_cfg = (*state.endgame_config).clone();
        #[cfg(target_arch = "wasm32")]
        {
            Callback::from(move |mode: GameMode| {
                let entropy = next_entropy();
                if let Some(outcome) = build_mode_selection_outcome(
                    (*pending_handle).clone(),
                    &data_handle,
                    mode,
                    entropy,
                ) {
                    let mode_key = if outcome.state.mode.is_deep() {
                        "mode.deep"
                    } else {
                        "mode.classic"
                    };
                    let mode_label = crate::i18n::t(mode_key);
                    let mut vars = std::collections::BTreeMap::new();
                    vars.insert("mode", mode_label.as_str());
                    logs_handle.set(vec![crate::i18n::tr("log.run_begins", Some(&vars))]);
                    session_handle.set(Some(crate::app::phase::session_from_state(
                        outcome.state.clone(),
                        &endgame_cfg,
                    )));
                    pending_handle.set(Some(outcome.state));
                    run_seed_handle.set(outcome.seed);
                    code_handle.set(outcome.code);
                    phase_handle.set(outcome.phase);
                }
            })
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (
                pending_handle,
                data_handle,
                code_handle,
                run_seed_handle,
                phase_handle,
                session_handle,
                logs_handle,
                endgame_cfg,
            );
            Callback::from(|_mode: GameMode| {})
        }
    };

    html! { <ModeSelectPage {on_continue} {on_back} /> }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_run_starts_on_deluxe_rules_at_the_first_store() {
        let data = EncounterData::empty();
        for (mode, entropy) in [(GameMode::Classic, 7), (GameMode::Deep, 9)] {
            let outcome = build_mode_selection_outcome(
                Some(crate::game::GameState::default()),
                &data,
                mode,
                entropy,
            )
            .expect("selection should produce a seed");
            let state = &outcome.state;
            assert_eq!(state.mode, mode);
            assert_eq!(state.seed, outcome.seed);
            assert!(!outcome.code.is_empty());
            assert_eq!(
                state.mechanical_policy,
                crate::game::MechanicalPolicyId::OtDeluxe90s
            );
            assert_eq!(state.ot_deluxe.party.alive_count(), 5);
            assert_eq!(state.ot_deluxe.inventory.cash_cents, 160_000);
            assert_eq!(state.ot_deluxe.oxen.total(), 0);
            assert_eq!(state.ot_deluxe.inventory.food_lbs, 0);
            assert_eq!(state.ot_deluxe.store.pending_node, Some(0));
            assert_eq!(outcome.phase, Phase::Store);

            let session = crate::app::phase::session_from_state(
                state.clone(),
                &crate::game::EndgameTravelCfg::default_config(),
            );
            assert_eq!(
                session.state().mechanical_policy,
                crate::game::MechanicalPolicyId::OtDeluxe90s
            );
        }
    }
}
