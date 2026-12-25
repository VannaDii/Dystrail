//! Real road routes laid over the Deluxe trail.
//!
//! The Deluxe trail stays the rules skeleton: 18 points, its mile markers, its rivers, stores
//! and shortcuts. Each role travels a real road, and each of the road's 18 places stands at
//! one Deluxe point, in road order.
use crate::mechanics::otdeluxe90s::OtDeluxeTrailPolicy;
use crate::{GameState, otdeluxe_trail};
use serde::Deserialize;
use std::sync::OnceLock;

/// The role whose road a party travels when it has none of its own.
const DEFAULT_ROLE: &str = "staffer";

/// A real place on a road, standing at one point of the Deluxe trail.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Place {
    pub name: String,
    pub state: String,
    /// Road miles from the start of the route.
    pub mile: u16,
    /// The river met here, where the Deluxe trail has a crossing.
    #[serde(default)]
    pub river: Option<String>,
}

/// One role's road from its start city to D.C.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct RoadRoute {
    /// The role that starts here.
    pub id: String,
    /// Road miles from the first place to the last.
    pub total_miles: f32,
    /// One place per Deluxe trail point, in road order.
    pub stops: Vec<Place>,
}

#[must_use]
pub fn routes() -> &'static [RoadRoute] {
    static ROUTES: OnceLock<Vec<RoadRoute>> = OnceLock::new();
    ROUTES.get_or_init(|| {
        serde_json::from_str(include_str!("../data/routes.json")).unwrap_or_default()
    })
}

/// The road a role travels.
#[must_use]
pub fn for_role(role: &str) -> Option<&'static RoadRoute> {
    routes().iter().find(|route| route.id == role)
}

/// The road this party travels: its role's, or the default role's.
#[must_use]
pub fn for_state(gs: &GameState) -> Option<&'static RoadRoute> {
    gs.persona_id
        .as_deref()
        .and_then(for_role)
        .or_else(|| for_role(DEFAULT_ROLE))
}

/// The place standing at a Deluxe trail point.
#[must_use]
pub fn place_at(gs: &GameState, node_index: u8) -> Option<&'static Place> {
    for_state(gs)?.stops.get(usize::from(node_index))
}

/// The place the party last reached.
#[must_use]
pub fn current_place(gs: &GameState) -> Option<&'static Place> {
    place_at(gs, gs.ot_deluxe.route.current_node_index)
}

/// The next place on the road, past any place a shortcut leaves out.
#[must_use]
pub fn next_place(gs: &GameState, trail: &OtDeluxeTrailPolicy) -> Option<&'static Place> {
    let route = &gs.ot_deluxe.route;
    let next = otdeluxe_trail::next_node_index(trail, route.variant, route.current_node_index)?;
    place_at(gs, next)
}

/// Road miles covered so far: the party's share of the trail, measured along its road.
#[must_use]
pub fn road_miles(gs: &GameState, trail: &OtDeluxeTrailPolicy) -> f32 {
    let trail_miles = f32::from(otdeluxe_trail::total_miles_for_variant(
        trail,
        gs.ot_deluxe.route.variant,
    ));
    let share = (gs.ot_deluxe.miles_traveled / trail_miles.max(1.0)).clamp(0.0, 1.0);
    for_state(gs).map_or(gs.ot_deluxe.miles_traveled, |route| {
        share * route.total_miles
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mechanics::otdeluxe90s::{OtDeluxe90sPolicy, OtDeluxeTrailVariant};
    use crate::otdeluxe_crossings::{node_index_for_river, river_for_index};

    const ROLES: [(&str, &str, &str); 5] = [
        ("journalist", "Seattle", "WA"),
        ("satirist", "Portland", "OR"),
        ("whistleblower", "San Francisco", "CA"),
        ("staffer", "Sacramento", "CA"),
        ("lobbyist", "Los Angeles", "CA"),
    ];

    #[test]
    fn each_role_has_a_road_of_one_place_per_trail_point() {
        let policy = OtDeluxe90sPolicy::default();
        assert_eq!(routes().len(), ROLES.len());
        for (role, origin, state) in ROLES {
            let route = for_role(role).unwrap_or_else(|| panic!("no road for {role}"));
            let stops = &route.stops;
            assert_eq!(stops.len(), 18, "{role}");
            assert_eq!(
                (stops[0].name.as_str(), stops[0].state.as_str()),
                (origin, state)
            );
            assert_eq!(stops[0].mile, 0, "{role}");
            assert_eq!(stops[17].name, "D.C.", "{role}");
            assert!(
                (f32::from(stops[17].mile) - route.total_miles).abs() < 1.0,
                "{role} ends at its last place"
            );
            assert!(
                stops.windows(2).all(|pair| pair[0].mile < pair[1].mile),
                "{role} is in road order"
            );
            // A river is named exactly where the Deluxe trail has a crossing or the last
            // choice between the river and the toll road.
            let river_points: Vec<usize> = (0..18).filter(|&i| stops[i].river.is_some()).collect();
            let mut expected: Vec<usize> = (0..4)
                .filter_map(river_for_index)
                .map(|river| usize::from(node_index_for_river(river)))
                .collect();
            expected.push(usize::from(otdeluxe_trail::DALLES_NODE_INDEX));
            assert_eq!(river_points, expected, "{role}");
            // Every store point is a town of its own, not a bare crossing.
            for node in policy.store.store_node_indices {
                assert!(
                    stops[usize::from(node)].river.is_none(),
                    "{role} point {node}"
                );
            }
        }
    }

    #[test]
    fn a_party_is_placed_on_its_own_road_and_shortcuts_skip_a_place() {
        let trail = OtDeluxe90sPolicy::default().trail;
        let mut gs = GameState {
            persona_id: Some(String::from("journalist")),
            ..GameState::default()
        };
        assert_eq!(current_place(&gs).map(|p| p.name.as_str()), Some("Seattle"));
        assert_eq!(
            next_place(&gs, &trail).map(|p| p.name.as_str()),
            Some("Spokane")
        );
        assert!(road_miles(&gs, &trail).abs() < 0.01);

        // At the first shortcut choice, the main road goes on to the next town.
        gs.ot_deluxe.route.current_node_index = otdeluxe_trail::SOUTH_PASS_NODE_INDEX;
        gs.ot_deluxe.miles_traveled = 989.0;
        assert_eq!(
            current_place(&gs).map(|p| p.name.as_str()),
            Some("La Crosse")
        );
        assert_eq!(
            next_place(&gs, &trail).map(|p| p.name.as_str()),
            Some("Madison")
        );
        let on_main_road = road_miles(&gs, &trail);
        // The shortcut leaves that town out, and the same ground is a larger share of a
        // shorter trail.
        gs.ot_deluxe.route.variant = OtDeluxeTrailVariant::SubletteCutoff;
        assert_eq!(
            next_place(&gs, &trail).map(|p| p.name.as_str()),
            Some("Chicago")
        );
        assert!(road_miles(&gs, &trail) > on_main_road);

        // The end of the trail is the end of the road, on either.
        gs.ot_deluxe.route.current_node_index = 17;
        gs.ot_deluxe.miles_traveled = 1989.0;
        assert_eq!(current_place(&gs).map(|p| p.name.as_str()), Some("D.C."));
        assert_eq!(next_place(&gs, &trail), None);
        let total = for_role("journalist").map_or(0.0, |route| route.total_miles);
        assert!((road_miles(&gs, &trail) - total).abs() < 0.01);

        // A saved game carries its role, so it is back on its own road when loaded.
        let saved = serde_json::to_string(&gs).unwrap_or_default();
        let loaded: GameState = serde_json::from_str(&saved).unwrap_or_default();
        assert_eq!(
            for_state(&loaded).map(|r| r.id.as_str()),
            Some("journalist")
        );
        assert_eq!(
            current_place(&loaded).map(|p| p.name.as_str()),
            Some("D.C.")
        );

        // A party with no role, or one that has no road, travels the default road.
        for persona in [None, Some(String::from("organizer"))] {
            let fallback = GameState {
                persona_id: persona,
                ..GameState::default()
            };
            assert_eq!(
                place_at(&fallback, 0).map(|p| p.name.as_str()),
                Some("Sacramento")
            );
        }
    }
}
