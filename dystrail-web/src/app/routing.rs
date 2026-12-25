#[cfg(any(target_arch = "wasm32", test))]
use crate::app::phase::Phase;
#[cfg(any(target_arch = "wasm32", test))]
use crate::router::Route;
#[cfg(target_arch = "wasm32")]
use yew::prelude::*;
#[cfg(target_arch = "wasm32")]
use yew_router::prelude::Navigator;

#[cfg(any(target_arch = "wasm32", test))]
fn next_route_for_phase(phase: Phase, current_route: Option<&Route>) -> Option<Route> {
    let new_route = Route::from_phase(&phase);
    if Some(&new_route) == current_route {
        None
    } else {
        Some(new_route)
    }
}

/// The route to push after a render. When only the URL changed (browser Back
/// or Forward) and the phase is about to follow it, nothing is pushed, so the
/// two sync effects cannot undo each other.
#[cfg(any(target_arch = "wasm32", test))]
fn route_to_push(
    phase: Phase,
    previous_phase: Option<Phase>,
    current_route: Option<&Route>,
) -> Option<Route> {
    let route_leads = previous_phase == Some(phase)
        && next_phase_for_route(phase, current_route.cloned()).is_some();
    if route_leads {
        None
    } else {
        next_route_for_phase(phase, current_route)
    }
}

#[cfg(any(target_arch = "wasm32", test))]
fn next_phase_for_route(current_phase: Phase, route: Option<Route>) -> Option<Phase> {
    let new_phase = route.and_then(|route| route.to_phase())?;
    if new_phase == current_phase {
        return None;
    }

    is_route_transition_allowed(current_phase, new_phase).then_some(new_phase)
}

#[cfg(any(target_arch = "wasm32", test))]
const fn is_route_transition_allowed(current: Phase, next: Phase) -> bool {
    match current {
        Phase::Menu => matches!(next, Phase::About | Phase::Settings | Phase::Persona),
        Phase::ModeSelect => matches!(next, Phase::Persona | Phase::Outfitting),
        // Stores, rivers, route choices, encounters and the boss open only when
        // the game says so, never from the URL.
        Phase::Travel => matches!(
            next,
            Phase::Inventory | Phase::PaceDiet | Phase::Map | Phase::Camp
        ),
        Phase::Inventory
        | Phase::PaceDiet
        | Phase::Map
        | Phase::Crossing
        | Phase::RoutePrompt
        | Phase::Camp
        | Phase::Encounter
        | Phase::Store => matches!(next, Phase::Travel),
        Phase::Boss => matches!(next, Phase::Result),
        Phase::Persona => matches!(next, Phase::ModeSelect),
        Phase::Outfitting => matches!(next, Phase::ModeSelect | Phase::Travel),
        Phase::Boot | Phase::About | Phase::Settings | Phase::Result => {
            matches!(next, Phase::Menu)
        }
    }
}

#[cfg(target_arch = "wasm32")]
#[hook]
pub fn use_sync_route_with_phase(
    phase: &UseStateHandle<Phase>,
    navigator: Option<Navigator>,
    active_route: Option<Route>,
) {
    let phase = phase.clone();
    let previous_phase = use_mut_ref(|| None::<Phase>);
    use_effect_with((phase, active_route), move |(phase, current_route)| {
        let previous = previous_phase.replace(Some(**phase));
        if let (Some(nav), Some(new_route)) = (
            navigator.as_ref(),
            route_to_push(**phase, previous, current_route.as_ref()),
        ) {
            nav.push(&new_route);
        }
    });
}

#[cfg(target_arch = "wasm32")]
#[hook]
pub fn use_sync_phase_with_route(phase: &UseStateHandle<Phase>, route: Option<Route>) {
    let phase = phase.clone();
    use_effect_with(route, move |route| {
        if let Some(new_phase) = next_phase_for_route(*phase, route.clone()) {
            phase.set(new_phase);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_route_for_phase_skips_when_unchanged() {
        let route = Route::from_phase(&Phase::Travel);
        assert!(next_route_for_phase(Phase::Travel, Some(&route)).is_none());
        assert_eq!(
            next_route_for_phase(Phase::Travel, None),
            Some(Route::Travel)
        );
    }

    /// Runs both sync effects the way renders do, until nothing changes. The
    /// phase effect runs only when the route changed, as its dependency says.
    fn settle(mut phase: Phase, mut previous: Option<Phase>, mut route: Route) -> (Phase, Route) {
        let mut route_seen = Route::from_phase(&previous.unwrap_or(phase));
        for _ in 0..8 {
            let pushed = route_to_push(phase, previous, Some(&route));
            let next_phase = (route != route_seen)
                .then(|| next_phase_for_route(phase, Some(route.clone())))
                .flatten();
            route_seen = route.clone();
            if pushed.is_none() && next_phase.is_none() {
                return (phase, route);
            }
            previous = Some(phase);
            route = pushed.unwrap_or(route);
            phase = next_phase.unwrap_or(phase);
        }
        panic!("route and phase never settled");
    }

    #[test]
    fn browser_back_settles_instead_of_bouncing_between_two_screens() {
        // Back from travel to the store that was just left: stay on travel.
        assert_eq!(
            settle(Phase::Travel, Some(Phase::Travel), Route::Store),
            (Phase::Travel, Route::Travel)
        );
        // Back from the map to travel: the map closes.
        assert_eq!(
            settle(Phase::Map, Some(Phase::Map), Route::Travel),
            (Phase::Travel, Route::Travel)
        );
        // Back at a river: return to travel, as the river's own Back does.
        assert_eq!(
            settle(Phase::Crossing, Some(Phase::Crossing), Route::Travel),
            (Phase::Travel, Route::Travel)
        );
        // Back at the first store cannot return to mode select.
        assert_eq!(
            settle(Phase::Store, Some(Phase::Store), Route::ModeSelect),
            (Phase::Store, Route::Store)
        );
        // The game opening the map still moves the URL.
        assert_eq!(
            settle(Phase::Map, Some(Phase::Travel), Route::Travel),
            (Phase::Map, Route::Map)
        );
    }

    #[test]
    fn next_phase_for_route_respects_boot_and_diffs() {
        assert!(next_phase_for_route(Phase::Boot, Some(Route::Travel)).is_none());
        assert!(next_phase_for_route(Phase::Menu, Some(Route::Menu)).is_none());
        assert!(next_phase_for_route(Phase::Menu, Some(Route::Boot)).is_none());
        assert!(next_phase_for_route(Phase::Menu, Some(Route::Travel)).is_none());
        assert_eq!(
            next_phase_for_route(Phase::Menu, Some(Route::Persona)),
            Some(Phase::Persona)
        );
        assert!(next_phase_for_route(Phase::Travel, Some(Route::Menu)).is_none());
    }

    #[test]
    fn route_transition_rules_cover_meta_and_setup() {
        assert!(is_route_transition_allowed(Phase::Boot, Phase::Menu));
        assert!(!is_route_transition_allowed(Phase::Boot, Phase::About));
        assert!(is_route_transition_allowed(Phase::Menu, Phase::Persona));
        assert!(!is_route_transition_allowed(Phase::Menu, Phase::Boot));
        assert!(!is_route_transition_allowed(Phase::Menu, Phase::Travel));
        assert!(is_route_transition_allowed(Phase::Settings, Phase::Menu));
        assert!(is_route_transition_allowed(
            Phase::ModeSelect,
            Phase::Outfitting
        ));
        assert!(is_route_transition_allowed(
            Phase::Outfitting,
            Phase::ModeSelect
        ));
        assert!(is_route_transition_allowed(
            Phase::Outfitting,
            Phase::Travel
        ));
        assert!(!is_route_transition_allowed(Phase::Persona, Phase::Menu));
    }

    #[test]
    fn route_transition_rules_cover_journey_and_terminal() {
        assert!(is_route_transition_allowed(Phase::Travel, Phase::Inventory));
        assert!(is_route_transition_allowed(Phase::Encounter, Phase::Travel));
        assert!(!is_route_transition_allowed(Phase::Camp, Phase::Menu));
        assert!(is_route_transition_allowed(Phase::Boss, Phase::Result));
        assert!(is_route_transition_allowed(Phase::Result, Phase::Menu));
        assert!(!is_route_transition_allowed(Phase::Result, Phase::Travel));
    }
}
