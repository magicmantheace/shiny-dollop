//! AI civilization planning (design §6.5, §2 "AI civs re-plan").
//!
//! Each AI civilization re-plans once per month, on the settlement
//! boundary, through the *same* public command surface the player
//! (and the S1 scripted policy) uses — `dispatch_ship_for`,
//! `claim_system_for`, `build_ship_for`, and friends. There is no AI
//! back door: same costs, same ranges, same fog of war — every
//! decision rests only on what the civilization could know (its own
//! surveys, the public record of claims and disputes, the star
//! chart), though ships may be *ordered* to unsurveyed stars, as
//! surveyors always have been and wartime fleets now are — same
//! failure modes.
//! Planning is a pure function of campaign state — no wall clock, no
//! hidden randomness — so catch-up equivalence (§11.1) holds with AI
//! races active exactly as it did solo.
//!
//! The planner mirrors the S1 scripted policy's priorities, scoped
//! to one civilization and tinted by its personality: expansion
//! lowers the treasury reserve kept back before building colony
//! ships and claiming; aggression decides whether it contests
//! foreign claims it covets.
//!
//! S5 adds the war step (§6.4): an AI at war builds warships,
//! sails them at the enemy colonies it has itself surveyed — or,
//! when it has surveyed none (the seed-42 geometry: enemy
//! colonies just beyond survey reach), into the war zone around
//! the enemy claims it has surveyed, reconnaissance in force —
//! and invades through the same command the player uses;
//! exhaustion
//! sues it to the peace table; and declarations follow stated
//! gates — aggression, opinion, a grievance (or hatred deep
//! enough to need none), honour's demand for a grievance, and a
//! fog-honest strength comparison (only enemy ships at systems
//! the declarer has surveyed count).
//!
//! The 1.0-blockers pass adds the gate step (§5.3: build a
//! Keystone pair — Gate Builder first, gate at a developed
//! colony, a second gate far from the first, pairing when both
//! stand) and the terraform step (§3: the empire funds the
//! megaproject at a mature colony when it can pay), plus the
//! logistics repairs the seed-42 diagnosis called for: queued
//! construction counts toward fleet targets (no more one-month
//! burst fleets), colony ships and gate builders reposition
//! depot by depot toward work they cannot reach directly,
//! surveyors station at frontier colonies that offer prudent
//! hops, and — when the prudent survey frontier is exhausted
//! everywhere — a surveyor flies §5.2's deliberate one-way
//! leapfrog probe to the nearest unsurveyed system that still
//! has a hop-path home.

use crate::catalog::Galaxy;
use crate::race::Personality;
use crate::state::{
    Campaign, DealOutcome, PeaceTerms, Purpose, ShipKind, ShipState, Specialization, TreatyKind,
    CLAIM_COST_CREDITS, GATE_BUILD_ALLOYS, GATE_BUILD_CREDITS, GATE_BUILD_ELECTRONICS,
    GATE_MIN_DEVELOPMENT, PLAYER_CIV, TERRAFORM_CREDITS, TERRAFORM_EXOTICS,
    TERRAFORM_MIN_DEVELOPMENT,
};

/// Minimum habitability an AI will claim or colonize (design §6.2's
/// placement floor, reused as the expansion floor).
const MIN_CLAIM_HABITABILITY: f64 = 40.0;
/// Habitability at which a foreign-held system becomes worth a
/// dispute for an aggressive civilization.
const CONTEST_HABITABILITY: f64 = 55.0;
/// Alloys a colony keeps in reserve; builds start above this.
const ALLOY_BUILD_RESERVE: f64 = 90.0;
/// How many gates the planner pursues: a connected pair — the
/// Keystone pattern of §5.3 (two endpoints, one link). Recorded
/// in the handoff as the 1.0 pass's stated scope for AI gate
/// ambition; grander webs are the player's project.
const AI_GATE_TARGET: usize = 2;
/// Treasury kept back while funding a gate project (the gate
/// itself plus its Gate Builder).
const GATE_TREASURY_RESERVE: f64 = 2_000.0;
/// Treasury kept back while funding a terraforming project.
const TERRAFORM_TREASURY_RESERVE: f64 = 2_000.0;
/// Radius of the wartime reconnaissance zone around the enemy
/// claims a civilization has itself surveyed: far enough to
/// reach the border colonies behind the claim line (the seed-42
/// measurement: nearest enemy colonies ~41 ly from the nearest
/// friendly ones, disputes in the gap), small enough that a
/// fleet is striking at the war's frontier, not wandering the
/// galaxy.
const AI_WAR_ZONE_LY: f64 = 100.0;

/// Run one month of planning for civilization `civ_id`. Called from
/// the core's daily step on settlement days only.
pub fn plan_month(campaign: &mut Campaign, galaxy: &Galaxy, civ_id: u32) {
    let Some(civ) = campaign.civ(civ_id) else {
        return;
    };
    if !civ.is_ai() {
        return;
    }
    let personality = civ.personality.unwrap_or_default();
    let expansion = personality.expansion;

    refuel_own_ships(campaign, civ_id);
    assign_specializations(campaign, civ_id);
    build_ships(campaign, civ_id, expansion);
    claim_systems(campaign, civ_id, expansion);
    // S4 diplomacy runs before contesting: a pact signed this
    // month already binds this month's claims.
    diplomacy_step(campaign, galaxy, civ_id, personality);
    // S5 war: declarations, warship building, fleet movements,
    // invasions, and peace feelers — after diplomacy, so a
    // settlement reached this month is not declared over in the
    // same breath.
    war_step(campaign, galaxy, civ_id, personality);
    contest_claims(campaign, civ_id, personality.aggression);
    // 1.0-blockers pass: the megaproject steps (§5.3 gates, §3
    // terraforming) run after the month's ordinary business, so
    // a gate or a terraform start is funded from what is left.
    gate_step(campaign, galaxy, civ_id);
    terraform_step(campaign, civ_id);
    // One shared return-cost field for this month's dispatching,
    // keyed to the surveyor design's legs and tank.
    let surveyor_design = campaign
        .designs()
        .iter()
        .find(|d| d.kind == ShipKind::Surveyor)
        .cloned();
    let field = match surveyor_design {
        Some(design) => return_cost_field(
            campaign,
            galaxy,
            civ_id,
            design.range_ly(),
            design.fuel_per_ly,
            design.tank_capacity,
        ),
        None => Default::default(),
    };
    dispatch_idle_ships(campaign, galaxy, civ_id, &field);
}

/// Top up (or rescue) this civilization's ships sitting at its own
/// colonies. A stranded ship with fuel available resumes its orders
/// through the core's refuel path, exactly like a player's.
fn refuel_own_ships(campaign: &mut Campaign, civ_id: u32) {
    for ship_id in campaign.ships_of(civ_id) {
        let Some(ship) = campaign.ship(ship_id) else {
            continue;
        };
        let needs_fuel = match ship.state {
            ShipState::StrandedAtSystem { .. } => true,
            ShipState::AtSystem { .. } => {
                let tank = campaign
                    .design(ship.design_idx)
                    .map(|d| d.tank_capacity)
                    .unwrap_or(0.0);
                // 90%, not the scripted policy's 98%: the planner
                // runs monthly, and topping up the last trickle
                // every month floods the event log with refuels
                // (thousands over a long game) for no real gain —
                // the prudence check prices departures on the fuel
                // actually aboard either way.
                ship.fuel < tank * 0.9
            }
            _ => false,
        };
        if needs_fuel {
            // Errors (no colony here, empty stock) just mean "not
            // this month"; planning never propagates failures.
            let _ = campaign.refuel_ship_for(civ_id, ship_id);
        }
    }
}

/// Mirror of the scripted policy's specialization heuristic, scoped
/// to this civilization's mature colonies — extended by the 1.0
/// pass to §3's second pick: at development 7 a colony with a
/// primary takes the strongest remaining trait line (never a
/// duplicate of the primary; the core refuses those), falling
/// back to Agricultural, then Research.
fn assign_specializations(campaign: &mut Campaign, civ_id: u32) {
    for system in campaign.colonies_of(civ_id) {
        let Some(state) = campaign.system(system) else {
            continue;
        };
        let Some(colony) = &state.colony else {
            continue;
        };
        let Some(profile) = campaign.known_profile(civ_id, system) else {
            continue;
        };
        match colony.specialization {
            None => {
                if colony.development < 3 {
                    continue;
                }
                let spec = if profile.fuel_trait >= 1.1 {
                    Specialization::Refinery
                } else if profile.industry_trait >= 1.1 {
                    Specialization::Industrial
                } else {
                    Specialization::Agricultural
                };
                let _ = campaign.assign_specialization_for(civ_id, system, spec);
            }
            Some(primary) => {
                if colony.development < 7 || colony.second_specialization.is_some() {
                    continue;
                }
                let spec = if primary != Specialization::Refinery && profile.fuel_trait >= 1.1 {
                    Specialization::Refinery
                } else if primary != Specialization::Industrial && profile.industry_trait >= 1.1 {
                    Specialization::Industrial
                } else if primary != Specialization::Agricultural {
                    Specialization::Agricultural
                } else {
                    Specialization::Research
                };
                let _ = campaign.assign_specialization_for(civ_id, system, spec);
            }
        }
    }
}

/// Build surveyors up to a small working fleet (which grows
/// slightly as the civilization spreads — more colonies, more
/// frontier to cover), then colony ships while the treasury stays
/// above a personality-scaled reserve.
fn build_ships(campaign: &mut Campaign, civ_id: u32, expansion: f64) {
    let designs = campaign.designs().to_vec();
    let (surveyor_idx, colony_idx) = (0u32, 1u32);
    if designs.len() < 2 {
        return;
    }
    let reserve = 220.0 - 140.0 * expansion;
    let colony_count = campaign.colonies_of(civ_id).len();
    let surveyor_target = 2 + usize::from(colony_count >= 6) + usize::from(colony_count >= 12);
    for system in campaign.colonies_of(civ_id) {
        let Some(state) = campaign.system(system) else {
            continue;
        };
        let Some(colony) = &state.colony else {
            continue;
        };
        if !colony.construction_queue.is_empty()
            || colony.alloys_stock < ALLOY_BUILD_RESERVE + designs[0].alloys_cost()
        {
            continue;
        }
        // Fleet targets count hulls under construction as well
        // as hulls flying: the S5 planner counted only finished
        // ships, so in a single month every idle colony queued
        // the same "missing" colony ship — the seed-42 run ended
        // with sixteen colony ships parked at one civilization,
        // built in one burst and never wanted again.
        let surveyors = count_ships_and_queued(campaign, civ_id, &designs, ShipKind::Surveyor);
        let colony_ships = count_ships_and_queued(campaign, civ_id, &designs, ShipKind::Colony);
        let want = if surveyors < surveyor_target {
            Some(surveyor_idx)
        } else if colony_ships == 0
            && expansion_demand(campaign, civ_id)
            && campaign.credits_for(civ_id) >= designs[1].credits_cost() + reserve
        {
            Some(colony_idx)
        } else {
            None
        };
        if let Some(design_idx) = want {
            let _ = campaign.build_ship_for(civ_id, system, design_idx);
        }
    }
}

/// Ships of one kind belonging to a civilization, counting both
/// finished hulls and hulls still in construction queues — the
/// number a fleet target should be measured against.
fn count_ships_and_queued(
    campaign: &Campaign,
    civ_id: u32,
    designs: &[crate::state::ShipDesign],
    kind: ShipKind,
) -> usize {
    let flying = campaign
        .ships_of(civ_id)
        .iter()
        .filter(|id| {
            campaign
                .ship(**id)
                .map(|s| designs[s.design_idx as usize].kind == kind)
                .unwrap_or(false)
        })
        .count();
    let queued = campaign
        .colonies_of(civ_id)
        .into_iter()
        .filter_map(|system| campaign.system(system))
        .filter_map(|state| state.colony.as_ref())
        .flat_map(|colony| colony.construction_queue.iter())
        .filter(|project| designs[project.design_idx as usize].kind == kind)
        .count();
    flying + queued
}

/// Is there anywhere for a new colony ship to go? A surveyed,
/// habitable system that is either already claimed by this
/// civilization or still unclaimed (this month's claim step will
/// take it) and holds no colony yet. Building colony ships with
/// no expansion demand is how idle fleets pile up.
fn expansion_demand(campaign: &Campaign, civ_id: u32) -> bool {
    campaign.surveyed_systems_of(civ_id).into_iter().any(|system| {
        let Some(state) = campaign.system(system) else {
            return false;
        };
        if state.colony.is_some() {
            return false;
        }
        if let Some(holder) = state.claimed_by {
            if holder != civ_id {
                return false;
            }
        }
        campaign
            .known_profile(civ_id, system)
            .map(|p| p.habitability_percent >= MIN_CLAIM_HABITABILITY)
            .unwrap_or(false)
    })
}

/// Claim this civilization's best surveyed, unclaimed systems while
/// the treasury stays above the claim reserve.
fn claim_systems(campaign: &mut Campaign, civ_id: u32, expansion: f64) {
    let reserve = 160.0 - 100.0 * expansion;
    let mut candidates: Vec<(f64, u32)> = campaign
        .surveyed_systems_of(civ_id)
        .into_iter()
        .filter_map(|system| {
            let state = campaign.system(system)?;
            if state.claimed_by.is_some() || state.colony.is_some() {
                return None;
            }
            let profile = campaign.known_profile(civ_id, system)?;
            if profile.habitability_percent < MIN_CLAIM_HABITABILITY {
                return None;
            }
            Some((profile.habitability_percent, system))
        })
        .collect();
    // Best first; system id breaks habitability ties so the order is
    // total and deterministic.
    candidates.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    for (_, system) in candidates {
        if campaign.credits_for(civ_id) < CLAIM_COST_CREDITS + reserve {
            break;
        }
        let _ = campaign.claim_system_for(civ_id, system);
    }
}

/// An aggressive civilization contests at most one coveted foreign
/// claim per month: best surveyed system held by someone else, with
/// no dispute of its own already open. Colonized claims are
/// contestable too — the core's `contest_claim_for` never required
/// an empty system (§6.3 disputes are over the claim, and the
/// peace machinery cedes colonies as readily as bare claims); the
/// S3 planner skipped them, which was safe while claims lingered
/// uncolonized for years. Once colony ships learned to reach their
/// claims promptly (the 1.0-pass repositioning), uncolonized
/// foreign claims became rare moments and the grievance pipeline
/// that feeds §6.4 declarations dried up — the cluster galaxy's
/// measured Warriors–Raiders war stopped happening entirely.
fn contest_claims(campaign: &mut Campaign, civ_id: u32, aggression: f64) {
    if aggression < 0.55 {
        return;
    }
    let already: Vec<u32> = campaign
        .disputes()
        .iter()
        .filter(|d| d.challenger == civ_id)
        .map(|d| d.system)
        .collect();
    let mut candidates: Vec<(f64, u32)> = campaign
        .surveyed_systems_of(civ_id)
        .into_iter()
        .filter_map(|system| {
            let state = campaign.system(system)?;
            let holder = state.claimed_by?;
            if holder == civ_id || already.contains(&system) {
                return None;
            }
            let profile = campaign.known_profile(civ_id, system)?;
            if profile.habitability_percent < CONTEST_HABITABILITY {
                return None;
            }
            Some((profile.habitability_percent, system))
        })
        .collect();
    candidates.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    if let Some((_, system)) = candidates.first() {
        let _ = campaign.contest_claim_for(civ_id, *system);
    }
}

/// The return-cost field for one civilization: for every system
/// within useful reach, the fuel cost of the cheapest hop-by-hop
/// route back to one of its colonies (multi-source Dijkstra over
/// the star graph, each hop within `range_ly`, costs capped at
/// `cap_cost` — beyond a full tank, the exact number no longer
/// matters). Computed once per civilization per month and shared
/// by all its surveyors; a system missing from the map is treated
/// as "cannot come back", which for a surveyor means "do not go".
fn return_cost_field(
    campaign: &mut Campaign,
    galaxy: &Galaxy,
    civ_id: u32,
    range_ly: f64,
    fuel_per_ly: f64,
    cap_cost: f64,
) -> std::collections::BTreeMap<u32, f64> {
    use std::cmp::Reverse;
    use std::collections::{BTreeMap, BinaryHeap};

    // Queue entries are (cost bits, system); Reverse makes the
    // binary heap pop the cheapest first. The system id tie-break
    // keeps traversal order deterministic.
    let mut dist: BTreeMap<u32, f64> = BTreeMap::new();
    let mut heap: BinaryHeap<Reverse<(u64, u32)>> = BinaryHeap::new();
    for colony in campaign.colonies_of(civ_id) {
        dist.insert(colony, 0.0);
        heap.push(Reverse((0, colony)));
    }
    while let Some(Reverse((cost_bits, node))) = heap.pop() {
        let cost = f64::from_bits(cost_bits);
        if dist.get(&node).map(|d| cost > *d + 1e-12).unwrap_or(false) {
            continue;
        }
        if cost >= cap_cost {
            continue;
        }
        for (hop_ly, next) in campaign.neighbors_within(galaxy, node, range_ly) {
            let next_cost = cost + hop_ly * fuel_per_ly;
            if next_cost <= cap_cost
                && next_cost + 1e-12 < *dist.get(&next).unwrap_or(&f64::INFINITY)
            {
                dist.insert(next, next_cost);
                heap.push(Reverse((next_cost.to_bits(), next)));
            }
        }
    }
    dist
}

/// Distance from `system` to this civilization's nearest colony
/// (0 when the system itself holds one).
fn nearest_own_colony_distance(
    campaign: &Campaign,
    galaxy: &Galaxy,
    civ_id: u32,
    system: u32,
) -> Option<f64> {
    campaign
        .colonies_of(civ_id)
        .into_iter()
        .filter_map(|colony| galaxy.distance_ly(system, colony))
        .min_by(|a, b| a.total_cmp(b))
}

/// Send idle ships out: colony ships to this civilization's best
/// claimed-and-unsettled systems, surveyors to its nearest
/// unsurveyed systems. All targeting uses only what the civilization
/// itself knows.
fn dispatch_idle_ships(
    campaign: &mut Campaign,
    galaxy: &Galaxy,
    civ_id: u32,
    return_costs: &std::collections::BTreeMap<u32, f64>,
) {
    // Colony targets first. Score is habitability plus a frontier
    // bonus: a new colony is also a refuel depot, and colonies at
    // the edge of known space extend the surveyors' reach far more
    // than another world next door to home (§5.2's fuel logistics
    // make depot placement the expansion bottleneck).
    let mut targets: Vec<(f64, u32)> = campaign
        .surveyed_systems_of(civ_id)
        .into_iter()
        .filter_map(|system| {
            let state = campaign.system(system)?;
            if state.claimed_by != Some(civ_id) || state.colony.is_some() {
                return None;
            }
            let profile = campaign.known_profile(civ_id, system)?;
            if profile.habitability_percent < MIN_CLAIM_HABITABILITY {
                return None;
            }
            let frontier = nearest_own_colony_distance(campaign, galaxy, civ_id, system)
                .unwrap_or(0.0);
            Some((profile.habitability_percent + 0.3 * frontier, system))
        })
        .collect();
    targets.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut taken: Vec<u32> = Vec::new();

    for ship_id in campaign.ships_of(civ_id) {
        let Some(ship) = campaign.ship(ship_id) else {
            continue;
        };
        let ShipState::AtSystem { system: at } = ship.state else {
            continue;
        };
        let fuel_on_board = ship.fuel;
        let Some(design) = campaign.design(ship.design_idx).cloned() else {
            continue;
        };
        match design.kind {
            ShipKind::Colony => {
                // Best reachable target not already assigned this
                // month. Unreachable claims wait for a closer ship
                // or a forward colony rather than failing monthly.
                let target = targets
                    .iter()
                    .map(|(_, s)| *s)
                    .filter(|s| !taken.contains(s))
                    .find(|s| {
                        *s == at
                            || galaxy
                                .distance_ly(at, *s)
                                .map(|d| {
                                    d <= design.range_ly() + 1e-9
                                        && d * design.fuel_per_ly <= fuel_on_board + 1e-9
                                })
                                .unwrap_or(false)
                    });
                if let Some(target) = target {
                    let result = if target == at {
                        campaign
                            .found_colony_with_ship_for(civ_id, ship_id)
                            .map(|_| ())
                    } else {
                        campaign.dispatch_ship_for(
                            civ_id,
                            galaxy,
                            ship_id,
                            target,
                            Purpose::Colonize,
                        )
                    };
                    if result.is_ok() {
                        taken.push(target);
                    }
                } else if let Some((_, best)) = targets.iter().find(|(_, s)| !taken.contains(s)) {
                    // No claim is reachable from this colony: the
                    // ship repositions toward the best claim depot
                    // by depot (§5.2) instead of sitting idle
                    // — the S5 planner left fleets of colony
                    // ships parked at interior colonies while
                    // their claims waited one hop beyond them.
                    relocate_toward(
                        campaign,
                        galaxy,
                        civ_id,
                        ship_id,
                        *best,
                        &design,
                        fuel_on_board,
                    );
                }
            }
            ShipKind::Surveyor => {
                // Survey in place first if this system is unknown
                // to us (e.g. a fresh build at a frontier colony).
                if !campaign.surveyed_by(civ_id, at) {
                    let _ = campaign.begin_survey_for(civ_id, galaxy, ship_id);
                    continue;
                }
                // Prudent frontier hop (the S1 policy's rule, §5.2):
                // go only where the tanks also hold the trip back
                // to one of our colonies — costed as the shortest
                // hop-by-hop path home, not the straight line, so
                // sparse regions price their returns honestly.
                // Without it surveyors chain single legs outward
                // until they sit at a dry frontier system forever,
                // and expansion stalls a few hops from home.
                //
                // Among the prudent candidates the surveyor takes
                // the *deepest* — the one whose return path costs
                // most, i.e. the farthest reach of the frontier —
                // not the nearest. Nearest-first surveying fills
                // interior pockets while the frontier creeps, and
                // on the seed-42 table it left two empires'
                // surveyed regions 15 ly apart for decades
                // without either side's surveyors ever crossing
                // the last gap into claimed space (no contact, no
                // disputes, no wars). The colony step already
                // prefers the frontier (its 0.3 distance bonus);
                // the survey step now points the same way.
                //
                // One exception, learned from the S4 verify's
                // tight-spacing setup (AI homes 25–60 ly from
                // Sol): pure deepest-first systematically skips
                // the systems *adjacent to the surveyor* — their
                // return costs are the lowest — and those are
                // exactly the contact surface in a dense region;
                // nobody claimed the player's neighbourhood for
                // 60 years and first contact never happened. So
                // candidates within the local band (15 ly) are
                // filled nearest-first, and the deepest-first
                // rule governs only beyond the band.
                let near = campaign.neighbors_within(galaxy, at, design.range_ly());
                let prudent = |dist: &f64, id: &u32| {
                    if campaign.surveyed_by(civ_id, *id) {
                        return false;
                    }
                    let outbound = *dist * design.fuel_per_ly;
                    let return_cost =
                        return_costs.get(id).copied().unwrap_or(f64::INFINITY);
                    outbound + return_cost <= fuel_on_board + 1e-9
                };
                let target = near
                    .iter()
                    .filter(|(dist, id)| *dist <= 15.0 && prudent(dist, id))
                    .min_by(|(da, a), (db, b)| {
                        da.total_cmp(db).then(a.cmp(b))
                    })
                    .or_else(|| {
                        near.iter()
                            .filter(|(dist, id)| prudent(dist, id))
                            .max_by(|(da, a), (db, b)| {
                                let ra = return_costs.get(a).copied().unwrap_or(0.0);
                                let rb = return_costs.get(b).copied().unwrap_or(0.0);
                                ra.total_cmp(&rb).then(db.total_cmp(da)).then(b.cmp(a))
                            })
                    });
                if let Some((_, target)) = target {
                    let _ = campaign.dispatch_ship_for(
                        civ_id,
                        galaxy,
                        ship_id,
                        *target,
                        Purpose::Survey,
                    );
                    continue;
                }
                // No prudent hop from here. If we are standing at
                // one of our own colonies, two escapes remain
                // before idling: station at a frontier colony
                // that does offer a prudent hop, or — when no
                // colony anywhere offers one — fly the leapfrog
                // probe (below). A surveyor away from a colony
                // just walks home.
                let at_own_colony = campaign
                    .system(at)
                    .map(|s| s.colony.is_some() && s.claimed_by == Some(civ_id))
                    .unwrap_or(false);
                if at_own_colony {
                    // Frontier stationing: relocate (one checked
                    // leg) to the nearest other colony from which
                    // a prudent survey hop exists. The hop is
                    // priced on the fuel the ship can actually
                    // take on there — what is left in its tanks
                    // after the leg, plus that colony's current
                    // fuel stock, capped at the tank. The first
                    // 1.0-pass draft priced it on a full tank
                    // unconditionally, and two surveyors spent
                    // 300 years ping-ponging between two young
                    // frontier colonies whose fuel trickle they
                    // drank as fast as it was produced, each
                    // colony forever "offering" work neither
                    // could ever afford to fly to. The S5 planner
                    // never moved surveyors outward at all, so a
                    // surveyor built at the homeworld watched the
                    // frontier stall from the wrong side of the
                    // empire; stationing is the fix, priced
                    // honestly.
                    let mut station: Option<(f64, u32)> = None;
                    for colony in campaign.colonies_of(civ_id) {
                        if colony == at {
                            continue;
                        }
                        let leg = galaxy.distance_ly(at, colony).unwrap_or(f64::INFINITY);
                        if leg > design.range_ly() + 1e-9
                            || leg * design.fuel_per_ly > fuel_on_board + 1e-9
                        {
                            continue;
                        }
                        let stock_there = campaign
                            .system(colony)
                            .and_then(|s| s.colony.as_ref())
                            .map(|c| c.fuel_stock)
                            .unwrap_or(0.0);
                        let budget = (fuel_on_board - leg * design.fuel_per_ly + stock_there)
                            .min(design.tank_capacity);
                        let offers = campaign
                            .neighbors_within(galaxy, colony, design.range_ly())
                            .iter()
                            .any(|(dist, id)| {
                                if campaign.surveyed_by(civ_id, *id) {
                                    return false;
                                }
                                let outbound = *dist * design.fuel_per_ly;
                                let back = return_costs
                                    .get(id)
                                    .copied()
                                    .unwrap_or(f64::INFINITY);
                                outbound + back <= budget + 1e-9
                            });
                        if offers && station.map(|(d, _)| leg < d).unwrap_or(true) {
                            station = Some((leg, colony));
                        }
                    }
                    if let Some((_, colony)) = station {
                        let _ = campaign.dispatch_ship_for(
                            civ_id,
                            galaxy,
                            ship_id,
                            colony,
                            Purpose::Relocate,
                        );
                        continue;
                    }
                    // Refuel migration: if this colony cannot
                    // fill our tanks (its stock plus what we
                    // carry falls short of a working fill) and a
                    // richer colony is reachable, head for the
                    // fuel. A surveyor parked at a fuel-poor
                    // colony sipping its trickle is a surveyor
                    // lost; the same trickle, left alone, fills
                    // the next ship built or based there.
                    let stock_here = campaign
                        .system(at)
                        .and_then(|s| s.colony.as_ref())
                        .map(|c| c.fuel_stock)
                        .unwrap_or(0.0);
                    if stock_here + fuel_on_board < design.tank_capacity * 0.9 {
                        let mut depot: Option<(f64, u32)> = None;
                        for colony in campaign.colonies_of(civ_id) {
                            if colony == at {
                                continue;
                            }
                            let stock = campaign
                                .system(colony)
                                .and_then(|s| s.colony.as_ref())
                                .map(|c| c.fuel_stock)
                                .unwrap_or(0.0);
                            if stock < design.tank_capacity * 0.9 {
                                continue;
                            }
                            let d = galaxy.distance_ly(at, colony).unwrap_or(f64::INFINITY);
                            if depot.map(|(bd, _)| d < bd).unwrap_or(true) {
                                depot = Some((d, colony));
                            }
                        }
                        if let Some((_, colony)) = depot {
                            if relocate_toward(
                                campaign,
                                galaxy,
                                civ_id,
                                ship_id,
                                colony,
                                &design,
                                fuel_on_board,
                            ) {
                                continue;
                            }
                        }
                    }
                    // Leapfrog probe (§5.2's deliberate one-way
                    // order): when the prudent frontier is
                    // exhausted everywhere, survey the deepest
                    // unsurveyed system in range that still has
                    // a hop-path home in the return field. The
                    // ship may not be able to walk that whole
                    // path on what is left in its tanks — that is
                    // the documented risk of the doctrine, and
                    // the alternative on the seed-42 star table
                    // is a civilization surveying five systems in
                    // 300 years and stopping forever. If the
                    // system proves habitable it is claimed and
                    // colonized, and the probe refuels at the
                    // colony it opened the way to.
                    let leap = near
                        .iter()
                        .filter(|(_, id)| {
                            !campaign.surveyed_by(civ_id, *id) && return_costs.contains_key(id)
                        })
                        .max_by(|(da, a), (db, b)| {
                            let ra = return_costs.get(a).copied().unwrap_or(0.0);
                            let rb = return_costs.get(b).copied().unwrap_or(0.0);
                            ra.total_cmp(&rb).then(db.total_cmp(da)).then(b.cmp(a))
                        });
                    if let Some((_, target)) = leap {
                        let _ = campaign.dispatch_ship_for(
                            civ_id,
                            galaxy,
                            ship_id,
                            *target,
                            Purpose::Survey,
                        );
                        continue;
                    }
                }
                if !at_own_colony {
                    let home_leg = near
                        .iter()
                        .filter(|(dist, _)| *dist * design.fuel_per_ly <= fuel_on_board + 1e-9)
                        .min_by(|(_, a), (_, b)| {
                            let da = nearest_own_colony_distance(campaign, galaxy, civ_id, *a)
                                .unwrap_or(f64::INFINITY);
                            let db = nearest_own_colony_distance(campaign, galaxy, civ_id, *b)
                                .unwrap_or(f64::INFINITY);
                            da.total_cmp(&db)
                        });
                    if let Some((_, target)) = home_leg {
                        let _ = campaign.dispatch_ship_for(
                            civ_id,
                            galaxy,
                            ship_id,
                            *target,
                            Purpose::Relocate,
                        );
                    }
                }
            }
            // Warships are driven by the war step, gate builders
            // by the gate step; neither takes dispatch orders here.
            _ => {}
        }
    }
}

/// S4 diplomacy (design §6.3): one month of treaty business for
/// this civilization, conducted entirely through the core's public
/// deal commands — the same stated-reasons evaluation the player
/// faces, with no AI back door. Personality drives the agenda:
/// honour decides whether treaties hold and whether embargoes are
/// beneath it, aggression whether embargoes and hard lines appeal,
/// trade affinity (inside the evaluation) what gets offered first.
///
/// Per contacted civilization, in order: embargo management
/// (lift when relations recover; declare against the hated when
/// aggressive and unbound), settlement of old disputes, treaty
/// breaking when a relation has rotted past saving, new treaty
/// proposals (one instrument per pair per month; at most one fresh
/// offer to the player per month), and trade-route opening under
/// an active trade agreement.
fn diplomacy_step(
    campaign: &mut Campaign,
    galaxy: &Galaxy,
    civ_id: u32,
    personality: Personality,
) {
    let contacted: Vec<u32> = campaign
        .civs()
        .iter()
        .map(|c| c.id)
        .filter(|&id| id != civ_id && campaign.has_contact(civ_id, id))
        .collect();
    let mut proposed_to_player = false;

    for other in contacted {
        if !campaign.diplomacy_open(civ_id, other) {
            continue;
        }
        let opinion = campaign.relation(galaxy, civ_id, other).opinion.total;

        // Embargoes: lift mine when the relation has recovered;
        // while either direction stands, no deals are weighed.
        if campaign.embargo_of(civ_id, other).is_some() {
            if opinion >= 0.0 {
                let _ = campaign.lift_embargo_for(civ_id, other);
            }
            continue;
        }
        if campaign.embargo_of(other, civ_id).is_some() {
            continue;
        }
        // Declare: only against a civ we genuinely dislike, only
        // when aggressive, and not while bound by treaties an
        // embargo would tangle (a trade agreement is the exception
        // — an embargo *is* its termination, breach and all).
        let bound = TreatyKind::ALL
            .iter()
            .any(|&k| k != TreatyKind::TradeAgreement && campaign.treaty_active(civ_id, other, k));
        if opinion <= -35.0 && personality.aggression >= 0.55 && personality.honour < 0.6 && !bound
        {
            let _ = campaign.declare_embargo_for(civ_id, other);
            continue;
        }

        // Settle disputes that have had half a year to cool: a
        // recognition settlement (no cessions, no credits) when
        // both sides' evaluations accept it. But a pair already
        // at the war-declaration opinion threshold in either
        // direction does not sign its grievance away: the S5
        // seed-42 run settled and re-contested the same claims
        // 226 times, so disputes never aged, the opinion age
        // term never accrued, and the grievance the war gates
        // ask for kept flickering out. Below that threshold the
        // dispute stays on the table and escalates honestly.
        let disputes = campaign.disputes_between(civ_id, other);
        let oldest_days = disputes
            .iter()
            .map(|d| campaign.day().saturating_sub(d.opened_day))
            .max()
            .unwrap_or(0);
        let their_opinion = campaign.relation(galaxy, other, civ_id).opinion.total;
        if !disputes.is_empty() && oldest_days >= 180 && opinion > -20.0 && their_opinion > -20.0
        {
            let terms = PeaceTerms::recognition_only();
            if campaign.evaluate_peace(galaxy, civ_id, other, &terms).accept {
                if other == PLAYER_CIV {
                    if !proposed_to_player
                        && matches!(
                            campaign.propose_peace_for(civ_id, galaxy, other, terms),
                            Ok(DealOutcome::Pending { .. })
                        )
                    {
                        proposed_to_player = true;
                    }
                } else {
                    let _ = campaign.propose_peace_for(civ_id, galaxy, other, terms);
                }
            }
        }

        // Break a treaty when the relation has rotted: faithless
        // civs walk away freely; honourable ones walk only from a
        // partner who broke faith first. The least-valued
        // instrument goes first; an alliance holds to −60.
        if opinion <= -45.0 {
            let they_breached_us = campaign
                .breaches()
                .iter()
                .any(|b| b.breaker == other && b.other == civ_id);
            if personality.honour < 0.5 || they_breached_us {
                for kind in [
                    TreatyKind::ResearchPact,
                    TreatyKind::GateAccess,
                    TreatyKind::NonAggressionPact,
                    TreatyKind::TradeAgreement,
                    TreatyKind::Alliance,
                ] {
                    if kind == TreatyKind::Alliance && opinion > -60.0 {
                        continue;
                    }
                    if campaign.treaty_active(civ_id, other, kind) {
                        let _ = campaign.break_treaty_for(civ_id, other, kind);
                        break;
                    }
                }
                continue;
            }
        }

        // New instruments, in a fixed order; the evaluation decides
        // what this civ actually wants, kind by kind.
        for kind in TreatyKind::ALL {
            if campaign.treaty_active(civ_id, other, kind) {
                continue;
            }
            if !campaign.evaluate_treaty(galaxy, civ_id, other, kind).accept {
                continue;
            }
            if other == PLAYER_CIV {
                if proposed_to_player {
                    continue;
                }
                if matches!(
                    campaign.propose_treaty_for(civ_id, galaxy, other, kind),
                    Ok(DealOutcome::Pending { .. })
                ) {
                    proposed_to_player = true;
                }
            } else {
                let _ = campaign.propose_treaty_for(civ_id, galaxy, other, kind);
            }
            break;
        }

        // Trade routes under an active agreement: keep up to two
        // running, best endpoints first (the core's one suggestion
        // rule serves AI and player alike).
        if campaign.treaty_active(civ_id, other, TreatyKind::TradeAgreement) {
            while campaign.routes_between(civ_id, other).len() < 2 {
                let Some((mine, theirs, _, _)) =
                    campaign.suggest_trade_route(galaxy, civ_id, other)
                else {
                    break;
                };
                let already = campaign
                    .routes_between(civ_id, other)
                    .iter()
                    .any(|r| {
                        (r.system_a == mine && r.system_b == theirs)
                            || (r.system_a == theirs && r.system_b == mine)
                    });
                if already {
                    break;
                }
                if campaign
                    .establish_trade_route_for(civ_id, galaxy, other, mine, theirs)
                    .is_err()
                {
                    break;
                }
            }
        }
    }
}

/// S5 war planning (§6.4), one month for one civilization:
/// exhaustion sues for peace, live wars get fleets and invasions,
/// and new wars are declared only through the stated gates. Every
/// act goes through the core's public commands; failures (range,
/// fuel, cooldowns) simply mean "not this month".
fn war_step(campaign: &mut Campaign, galaxy: &Galaxy, civ_id: u32, personality: Personality) {
    let enemies: Vec<u32> = campaign
        .wars()
        .iter()
        .filter(|w| w.parties.0 == civ_id || w.parties.1 == civ_id)
        .map(|w| {
            if w.parties.0 == civ_id {
                w.parties.1
            } else {
                w.parties.0
            }
        })
        .collect();

    // Exhaustion sues: at 35 or beyond, offer recognition terms
    // (no cessions, no credits) in every war we fight — the
    // counterparty's own evaluation decides, exactly as it does
    // for the player's offers.
    if !enemies.is_empty() && campaign.war_exhaustion(civ_id) >= 35.0 {
        for &enemy in &enemies {
            let terms = PeaceTerms::recognition_only();
            if campaign.evaluate_peace(galaxy, civ_id, enemy, &terms).accept {
                let _ = campaign.propose_peace_for(civ_id, galaxy, enemy, terms);
            }
        }
    }

    if !enemies.is_empty() {
        build_warships(campaign, civ_id, enemies.len());
        conduct_war(campaign, galaxy, civ_id, &enemies);
    }

    // Declarations. The gates, all stated: real aggression, a
    // relation already cold, a grievance (an open dispute) or
    // hatred deep enough to need none, honour's insistence on a
    // grievance, and a strength comparison made only from what we
    // can see — enemy ships at systems we have surveyed.
    if personality.aggression < 0.6 {
        return;
    }
    let my_strength = fleet_strength(campaign, civ_id, None);
    let has_warship = campaign.ships_of(civ_id).iter().any(|id| {
        campaign
            .ship(*id)
            .map(|s| {
                matches!(
                    campaign.designs()[s.design_idx as usize].kind,
                    ShipKind::Frigate | ShipKind::Cruiser
                )
            })
            .unwrap_or(false)
    });
    // Peacetime fleets are built by the war step only once a war
    // exists; a civilization with no warship declares nothing —
    // except that it may still arm first: frigate construction in
    // peacetime is how a declaration becomes possible at all, so
    // an aggressive, aggrieved civilization builds toward one.
    let contacted: Vec<u32> = campaign
        .civs()
        .iter()
        .map(|c| c.id)
        .filter(|&id| id != civ_id && campaign.diplomacy_open(civ_id, id))
        .collect();
    for other in contacted {
        if campaign.at_war(civ_id, other) {
            continue;
        }
        // A civilization with no colonies has nothing to fight
        // over — war with it is a gesture, and the war would end
        // itself at the next settlement anyway.
        if campaign.colonies_of(other).is_empty() {
            continue;
        }
        let opinion = campaign.relation(galaxy, civ_id, other).opinion.total;
        if opinion > -20.0 {
            continue;
        }
        let has_dispute = !campaign.disputes_between(civ_id, other).is_empty();
        if !has_dispute && opinion > -45.0 {
            continue;
        }
        if personality.honour >= 0.7 && !has_dispute {
            continue;
        }
        if campaign.treaty_active(civ_id, other, TreatyKind::Alliance)
            && !(opinion <= -60.0 && personality.honour < 0.4)
        {
            continue;
        }
        if !has_warship {
            // Arm toward a declaration: queue one frigate at the
            // richest idle colony, then wait for next month.
            build_warships(campaign, civ_id, 1);
            continue;
        }
        let their_visible = fleet_strength(campaign, other, Some(civ_id));
        if their_visible > my_strength / 1.2 {
            continue;
        }
        // An empty sky is not a strength reading: when nothing
        // of theirs is visible the comparison above already
        // passed, and the declaration stands on the stated
        // gates — aggression, opinion, grievance, and a warship
        // of our own in being. The S5 planner additionally
        // demanded aggression ≥ 0.75 against an unseen fleet,
        // which is what kept seed 42's one qualifying pair (a
        // Warriors civilization at 0.70, opinion −39, dispute
        // open, frigate built, facing an unarmed neighbour)
        // from ever declaring in 300 years.
        let _ = campaign.declare_war_for(civ_id, other);
    }
}

/// Visible fleet strength: the sum of attack + defence over a
/// civilization's ships. With `observer` set, only ships sitting
/// at systems the observer has surveyed count — the fog-honest
/// form used for declarations. Without, the civilization's own
/// full strength (a civ always knows its own fleet).
fn fleet_strength(campaign: &Campaign, civ_id: u32, observer: Option<u32>) -> f64 {
    campaign
        .ships_of(civ_id)
        .iter()
        .filter_map(|id| campaign.ship(*id))
        .filter(|ship| match (observer, ship.state.current_system()) {
            (Some(obs), Some(system)) => campaign.surveyed_by(obs, system),
            (Some(_), None) => false,
            (None, _) => true,
        })
        .map(|ship| {
            let d = &campaign.designs()[ship.design_idx as usize];
            d.attack + d.defence
        })
        .sum()
}

/// Build warships while at war (or arming toward a declaration):
/// frigates up to a small fleet scaled by the number of wars,
/// then a cruiser when the treasury is deep. One build per idle
/// colony per month, richest-alloy colony first as in the S3
/// builder.
fn build_warships(campaign: &mut Campaign, civ_id: u32, war_count: usize) {
    let designs = campaign.designs().to_vec();
    let frigate_idx = designs.iter().position(|d| d.kind == ShipKind::Frigate);
    let cruiser_idx = designs.iter().position(|d| d.kind == ShipKind::Cruiser);
    let (Some(frigate_idx), Some(cruiser_idx)) = (frigate_idx, cruiser_idx) else {
        return;
    };
    let frigate_target = 1 + war_count;
    for system in campaign.colonies_of(civ_id) {
        let Some(state) = campaign.system(system) else {
            continue;
        };
        let Some(colony) = &state.colony else {
            continue;
        };
        if !colony.construction_queue.is_empty() {
            continue;
        }
        let frigates = count_ships_and_queued(campaign, civ_id, &designs, ShipKind::Frigate);
        let cruisers = count_ships_and_queued(campaign, civ_id, &designs, ShipKind::Cruiser);
        let want = if frigates < frigate_target {
            Some(frigate_idx)
        } else if cruisers < war_count
            && campaign.credits_for(civ_id) >= designs[cruiser_idx].credits_cost() + 500.0
        {
            Some(cruiser_idx)
        } else {
            None
        };
        if let Some(idx) = want {
            let _ = campaign.build_ship_for(civ_id, system, idx as u32);
        }
    }
}

/// Move a ship one checked leg toward `destination`: directly
/// when the leg is within range and fuel, otherwise via the own
/// colony within one leg that leaves the ship strictly closest
/// to the destination. Returns true when a dispatch was issued.
/// The monthly planner re-runs this, so a ship crosses the
/// empire depot by depot, refuelling at each colony it lands on
/// — §5.2's routed movement, executed one leg per plan.
fn relocate_toward(
    campaign: &mut Campaign,
    galaxy: &Galaxy,
    civ_id: u32,
    ship_id: u32,
    destination: u32,
    design: &crate::state::ShipDesign,
    fuel_on_board: f64,
) -> bool {
    let Some(ship) = campaign.ship(ship_id) else {
        return false;
    };
    let ShipState::AtSystem { system: at } = ship.state else {
        return false;
    };
    if at == destination {
        return false;
    }
    let direct = galaxy.distance_ly(at, destination).unwrap_or(f64::INFINITY);
    if direct <= design.range_ly() + 1e-9 && direct * design.fuel_per_ly <= fuel_on_board + 1e-9 {
        return campaign
            .dispatch_ship_for(civ_id, galaxy, ship_id, destination, Purpose::Relocate)
            .is_ok();
    }
    // Depot choice is geometric — the colony within one leg that
    // leaves the ship closest to the destination — with one
    // logistics override: a depot that cannot refuel the ship is
    // a trap, not a depot. Measured on seed 42: a fleet staged to
    // its nearest forward colony (fuel stock 0) and waited there
    // for years at a trickle of ~3 fuel a month while a sister
    // colony one hop away held thousands. Among depots that
    // leave the ship strictly closer, prefer the nearest one
    // holding at least a full tank for this design; if none can
    // fill the ship, geometry rules as before (moving and
    // waiting beats not moving).
    let mut best: Option<(f64, u32)> = None;
    let mut best_fuelled: Option<(f64, u32)> = None;
    for colony in campaign.colonies_of(civ_id) {
        if colony == at {
            continue;
        }
        let leg = galaxy.distance_ly(at, colony).unwrap_or(f64::INFINITY);
        if leg > design.range_ly() + 1e-9 || leg * design.fuel_per_ly > fuel_on_board + 1e-9 {
            continue;
        }
        let remaining = galaxy
            .distance_ly(colony, destination)
            .unwrap_or(f64::INFINITY);
        if remaining + 1e-9 >= direct {
            continue;
        }
        if best.map(|(br, _)| remaining < br).unwrap_or(true) {
            best = Some((remaining, colony));
        }
        let stock = campaign
            .system(colony)
            .and_then(|s| s.colony.as_ref())
            .map(|c| c.fuel_stock)
            .unwrap_or(0.0);
        if stock >= design.tank_capacity
            && best_fuelled.map(|(br, _)| remaining < br).unwrap_or(true)
        {
            best_fuelled = Some((remaining, colony));
        }
    }
    let best = best_fuelled.or(best);
    match best {
        Some((_, colony)) => campaign
            .dispatch_ship_for(civ_id, galaxy, ship_id, colony, Purpose::Relocate)
            .is_ok(),
        None => false,
    }
}

/// Sail the fleet: every idle warship heads for the nearest enemy
/// colony its civilization has surveyed (checked orders — a ship
/// that cannot reach a target this month waits), and a warship
/// already over an enemy colony attempts the invasion the core
/// adjudicates (defending fleet gone, troops over garrison).
fn conduct_war(campaign: &mut Campaign, galaxy: &Galaxy, civ_id: u32, enemies: &[u32]) {
    // The fleet's own war record, from the campaign event log —
    // a civilization knows what its captains have reported since
    // the war began: where its ships have been (arrivals), and
    // where fighting or an occupation revealed an enemy colony
    // (battle reports). Stateless planning re-derives both from
    // the log every month.
    let war_start = campaign
        .wars()
        .iter()
        .filter(|w| {
            w.parties.0 == civ_id && enemies.contains(&w.parties.1)
                || w.parties.1 == civ_id && enemies.contains(&w.parties.0)
        })
        .map(|w| w.declared_day)
        .min()
        .unwrap_or(0);
    let mut visited: Vec<u32> = Vec::new();
    let mut battle_found: Vec<u32> = Vec::new();
    for event in campaign.events() {
        if event.day < war_start {
            continue;
        }
        let Some(system) = event.system else { continue };
        match event.kind {
            crate::state::EventKind::ShipArrived if event.civ == Some(civ_id) => {
                visited.push(system);
            }
            crate::state::EventKind::ShipDestroyed
            | crate::state::EventKind::OccupationStarted => {
                let involves = [event.civ, event.other_civ]
                    .iter()
                    .flatten()
                    .any(|c| *c == civ_id || enemies.contains(c));
                if involves {
                    battle_found.push(system);
                }
            }
            _ => {}
        }
    }
    // Enemy colonies we can actually see: fog of war binds the AI
    // exactly as it binds the player — plus the ones its own
    // fleets have found the hard way this war.
    let mut targets: Vec<u32> = Vec::new();
    for &enemy in enemies {
        for system in campaign.colonies_of(enemy) {
            if campaign.surveyed_by(civ_id, system) || battle_found.contains(&system) {
                targets.push(system);
            }
        }
    }
    let mut recon_mode = false;
    if targets.is_empty() {
        // Reconnaissance in force. On the real star table the
        // measured seed-42 war ran its whole course with each side
        // having surveyed ZERO of the other's colonies: the two
        // survey bubbles overlap and their claims touch (contact,
        // disputes, declarations all fire), but the nearest enemy
        // COLONIES sit ~41 ly from the nearest friendly ones —
        // just beyond the 37.5 ly prudent survey hop anchored on
        // own colonies, so no surveyor ever reveals one, and a
        // fleet bound to surveyed targets sails nowhere. What the
        // civilization does know is public: the star chart (every
        // star's position is astronomy, on the player's map from
        // day one) and the enemy claims on systems it has itself
        // surveyed — the dispute systems this war is about. So the
        // fleet strikes into the war zone around those systems,
        // star to unsurveyed star; whatever it finds there —
        // empty rock, a garrison, a fleet — the core adjudicates.
        // No hidden state picks the targets: candidates are simply
        // the unsurveyed stars near the known claims.
        let mut centers: Vec<u32> = campaign
            .surveyed_systems_of(civ_id)
            .into_iter()
            .filter(|system| {
                campaign
                    .system(*system)
                    .and_then(|s| s.claimed_by)
                    .map(|holder| enemies.contains(&holder))
                    .unwrap_or(false)
            })
            .collect();
        // The dispute record is public to both parties: the
        // holder of a contested claim knows the system it holds
        // even when it never surveyed the challenger's approach
        // (on seed 42 the holder's frigates sat home for years
        // because its surveyed-claims center set was empty while
        // the challenger's was not).
        for dispute in campaign.disputes() {
            let parties = [dispute.holder, dispute.challenger];
            if parties.contains(&civ_id)
                && parties.iter().any(|p| enemies.contains(p))
            {
                centers.push(dispute.system);
            }
        }
        centers.sort_unstable();
        centers.dedup();
        let mut zone: Vec<u32> = Vec::new();
        for center in centers {
            let Some(star) = galaxy.star(center) else {
                continue;
            };
            for (_, id) in galaxy.stars_within(star.pos_ly, AI_WAR_ZONE_LY) {
                if !campaign.surveyed_by(civ_id, id) {
                    zone.push(id);
                }
            }
        }
        zone.sort_unstable();
        zone.dedup();
        // Our own claims in the zone are not strike targets, and
        // neither are stars our own ships have already reported
        // empty this war — without the fleet's memory the search
        // ping-pongs between the two nearest empty stars forever
        // (a frigate's arrival does not survey, so the candidate
        // list alone never shrinks).
        zone.retain(|id| {
            !visited.contains(id)
                && campaign
                    .system(*id)
                    .and_then(|s| s.claimed_by)
                    .map(|holder| holder != civ_id)
                    .unwrap_or(true)
        });
        if zone.is_empty() {
            return;
        }
        targets = zone;
        recon_mode = true;
    }
    targets.sort_unstable();
    targets.dedup();
    // Fleet meetings need somebody home: with two or more
    // warships, the strongest one already standing at our colony
    // nearest the enemy holds station as the garrison fleet
    // instead of sailing out with the rest. An enemy sortie
    // against that colony then meets a fleet, not just the
    // colony's guns — the S5 doctrine sent every hull out and
    // opposing fleets passed each other in the night. A lone
    // warship still sorties: a fleet of one cannot both hold
    // and hunt, and hunting is what ends wars.
    let warships: Vec<u32> = campaign
        .ships_of(civ_id)
        .into_iter()
        .filter(|id| {
            campaign
                .ship(*id)
                .map(|s| {
                    matches!(
                        campaign.designs()[s.design_idx as usize].kind,
                        ShipKind::Frigate | ShipKind::Cruiser
                    )
                })
                .unwrap_or(false)
        })
        .collect();
    let mut garrison: Option<u32> = None;
    if warships.len() >= 2 {
        let post = campaign
            .colonies_of(civ_id)
            .into_iter()
            .min_by(|&x, &y| {
                let dx = targets
                    .iter()
                    .map(|t| galaxy.distance_ly(x, *t).unwrap_or(f64::INFINITY))
                    .fold(f64::INFINITY, f64::min);
                let dy = targets
                    .iter()
                    .map(|t| galaxy.distance_ly(y, *t).unwrap_or(f64::INFINITY))
                    .fold(f64::INFINITY, f64::min);
                dx.total_cmp(&dy).then(x.cmp(&y))
            });
        if let Some(post) = post {
            garrison = warships
                .iter()
                .copied()
                .filter(|id| {
                    matches!(
                        campaign.ship(*id).map(|s| &s.state),
                        Some(ShipState::AtSystem { system }) if *system == post
                    )
                })
                .max_by(|&x, &y| {
                    let sx = campaign.ship(x).map(|s| {
                        let d = &campaign.designs()[s.design_idx as usize];
                        d.attack + d.defence
                    });
                    let sy = campaign.ship(y).map(|s| {
                        let d = &campaign.designs()[s.design_idx as usize];
                        d.attack + d.defence
                    });
                    sx.unwrap_or(0.0)
                        .total_cmp(&sy.unwrap_or(0.0))
                        .then(y.cmp(&x))
                });
        }
    }
    for ship_id in campaign.ships_of(civ_id) {
        let Some(ship) = campaign.ship(ship_id) else {
            continue;
        };
        let ShipState::AtSystem { system: at } = ship.state else {
            continue;
        };
        let kind = campaign.designs()[ship.design_idx as usize].kind;
        if !matches!(kind, ShipKind::Frigate | ShipKind::Cruiser) {
            continue;
        }
        if Some(ship_id) == garrison {
            continue;
        }
        // Everything the staging helper needs, taken before the
        // mutable calls below end the borrow on `ship`.
        let design = campaign.designs()[ship.design_idx as usize].clone();
        let fuel_on_board = ship.fuel;
        if targets.contains(&at) {
            match campaign.invade_system_for(civ_id, at) {
                Ok(()) => continue,
                // A reconnaissance target that proves empty: push
                // on to the next star instead of besieging a rock.
                Err(crate::state::SimError::NoColony(_)) => {}
                // Defending fleet present, troops short, already
                // occupied — the fight or the blockade is here;
                // hold station and let the core's daily combat
                // and occupation clocks run.
                Err(_) => continue,
            }
        }
        let mut ordered = targets.clone();
        ordered.sort_by(|&x, &y| {
            let dx = galaxy.distance_ly(at, x).unwrap_or(f64::INFINITY);
            let dy = galaxy.distance_ly(at, y).unwrap_or(f64::INFINITY);
            dx.total_cmp(&dy).then(x.cmp(&y))
        });
        // Bingo fuel for reconnaissance hops, priced on the true
        // hop-by-hop return cost (the surveyors' return field,
        // computed for this ship's design): a hop into the zone
        // must leave enough in the tank to fly the cheapest
        // star-to-star route home from the target. Without the
        // reserve the fleet strands itself — measured on seed 42:
        // frigates parked at an empty star with 17 fuel for the
        // rest of the war. Staging through own colonies is exempt:
        // every depot leg ends at a refuelling colony.
        let return_field = if recon_mode {
            Some(return_cost_field(
                campaign,
                galaxy,
                civ_id,
                design.range_ly(),
                design.fuel_per_ly,
                design.tank_capacity,
            ))
        } else {
            None
        };
        let mut dispatched = false;
        for target in ordered {
            // Not the system we are standing at: a Relocate order
            // to the current system is a no-op success in the core,
            // and a reconnaissance ship that found this star empty
            // must push on, not re-dispatch to itself monthly.
            if target == at {
                continue;
            }
            if let Some(field) = &return_field {
                let leg = galaxy.distance_ly(at, target).unwrap_or(f64::INFINITY);
                let direct_possible = leg <= design.range_ly() + 1e-9
                    && leg * design.fuel_per_ly <= fuel_on_board + 1e-9;
                if direct_possible {
                    let home_cost = field.get(&target).copied().unwrap_or(f64::INFINITY);
                    if fuel_on_board - leg * design.fuel_per_ly < home_cost - 1e-9 {
                        continue;
                    }
                }
            }
            if campaign
                .dispatch_ship_for(civ_id, galaxy, ship_id, target, Purpose::Relocate)
                .is_ok()
            {
                dispatched = true;
                break;
            }
            // On the real star table the enemy's border colonies
            // sit far beyond one frigate leg, so a direct order
            // simply fails and the fleet never sails — the seed-42
            // wars of the first 1.0-pass build were declared,
            // settled on exhaustion, and re-declared for decades
            // without a single shot. Warships stage forward depot
            // by depot like every other hull (§5.2): one leg a
            // month toward the target, refuelling at our own
            // colonies on the way.
            if relocate_toward(campaign, galaxy, civ_id, ship_id, target, &design, fuel_on_board) {
                dispatched = true;
                break;
            }
        }
        if !dispatched && recon_mode && !campaign.colonies_of(civ_id).contains(&at) {
            // Nothing in the zone is reachable on a returnable
            // tank from here: head home — down the return field's
            // gradient, one star hop at a time (the direct leg to
            // a colony may exceed range even when a hop path
            // exists) — rather than sitting in empty space for
            // the rest of the war.
            let mut stepped = false;
            if let (Some(field), Some(&here_cost)) = (&return_field, return_field.as_ref().and_then(|f| f.get(&at))) {
                let mut best: Option<(f64, u32)> = None;
                for (hop_ly, next) in campaign.neighbors_within(galaxy, at, design.range_ly()) {
                    if hop_ly * design.fuel_per_ly > fuel_on_board + 1e-9 {
                        continue;
                    }
                    let next_cost = field.get(&next).copied().unwrap_or(f64::INFINITY);
                    if next_cost < here_cost - 1e-9
                        && best.map(|(bc, _)| next_cost < bc).unwrap_or(true)
                    {
                        best = Some((next_cost, next));
                    }
                }
                if let Some((_, next)) = best {
                    stepped = campaign
                        .dispatch_ship_for(civ_id, galaxy, ship_id, next, Purpose::Relocate)
                        .is_ok();
                }
            }
            if !stepped {
                if let Some(home) = campaign
                    .colonies_of(civ_id)
                    .into_iter()
                    .min_by(|&x, &y| {
                        let dx = galaxy.distance_ly(at, x).unwrap_or(f64::INFINITY);
                        let dy = galaxy.distance_ly(at, y).unwrap_or(f64::INFINITY);
                        dx.total_cmp(&dy).then(x.cmp(&y))
                    })
                {
                    let _ = campaign.dispatch_ship_for(
                        civ_id,
                        galaxy,
                        ship_id,
                        home,
                        Purpose::Relocate,
                    );
                }
            }
        }
    }
}

/// Gate planning (§5.3), one month for one civilization: pursue a
/// connected Keystone pair. Pairing comes first — two finished,
/// unpaired gates of ours link, the farthest pair first so the
/// web spans as wide as two endpoints allow; a paired gate stays
/// paired (relinking is not the planner's habit). Construction is
/// sequential: one gate at a time, a Gate Builder built at the
/// chosen site when none exists, an existing builder repositioned
/// depot by depot to the site, and the core's `build_gate_for`
/// making the final call on stocks and credits. The first gate
/// goes to the most developed colony; the second goes as far
/// from the first as the empire reaches.
fn gate_step(campaign: &mut Campaign, galaxy: &Galaxy, civ_id: u32) {
    let designs = campaign.designs().to_vec();
    let Some(builder_idx) = designs.iter().position(|d| d.kind == ShipKind::GateBuilder) else {
        return;
    };
    let my_gates: Vec<crate::state::Gate> = campaign
        .gates()
        .iter()
        .filter(|g| campaign.gate_controller(g) == Some(civ_id))
        .cloned()
        .collect();
    let unpaired: Vec<&crate::state::Gate> = my_gates
        .iter()
        .filter(|g| {
            g.build_days_remaining == 0
                && g.partner.is_none()
                && g.pending_partner.is_none()
                && g.relink_days_remaining == 0
        })
        .collect();
    if unpaired.len() >= 2 {
        let mut best: Option<(f64, u32, u32)> = None;
        for a in &unpaired {
            for b in &unpaired {
                if a.id < b.id {
                    let d = galaxy.distance_ly(a.system, b.system).unwrap_or(0.0);
                    if best.map(|(bd, _, _)| d > bd).unwrap_or(true) {
                        best = Some((d, a.id, b.id));
                    }
                }
            }
        }
        if let Some((_, a, b)) = best {
            let _ = campaign.pair_gates_for(civ_id, a, b);
        }
    }
    if my_gates.len() >= AI_GATE_TARGET {
        return;
    }
    // One construction at a time: a gate still rising means the
    // empire's megaproject budget is spoken for.
    if my_gates.iter().any(|g| g.build_days_remaining > 0) {
        return;
    }
    let gate_systems: Vec<u32> = my_gates.iter().map(|g| g.system).collect();
    let mut sites: Vec<(u8, f64, u32)> = campaign
        .colonies_of(civ_id)
        .into_iter()
        .filter_map(|system| {
            if gate_systems.contains(&system) {
                return None;
            }
            let state = campaign.system(system)?;
            let colony = state.colony.as_ref()?;
            if colony.development < GATE_MIN_DEVELOPMENT {
                return None;
            }
            if colony.occupied_by.map(|o| o != civ_id).unwrap_or(false) {
                return None;
            }
            Some((colony.development, colony.population_millions, system))
        })
        .collect();
    if sites.is_empty() {
        return;
    }
    let site = if let Some(first) = my_gates.first() {
        sites.sort_by(|a, b| {
            let da = galaxy.distance_ly(first.system, a.2).unwrap_or(0.0);
            let db = galaxy.distance_ly(first.system, b.2).unwrap_or(0.0);
            db.total_cmp(&da).then(b.0.cmp(&a.0)).then(a.2.cmp(&b.2))
        });
        sites[0].2
    } else {
        sites.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.total_cmp(&a.1)).then(a.2.cmp(&b.2)));
        sites[0].2
    };
    // A builder already ours goes to the site; the gate starts
    // when it stands there.
    let builder_ship = campaign.ships_of(civ_id).into_iter().find(|id| {
        campaign
            .ship(*id)
            .map(|s| designs[s.design_idx as usize].kind == ShipKind::GateBuilder)
            .unwrap_or(false)
    });
    if let Some(ship_id) = builder_ship {
        let Some(ship) = campaign.ship(ship_id) else {
            return;
        };
        match ship.state {
            ShipState::AtSystem { system: at } if at == site => {
                let _ = campaign.build_gate_for(civ_id, site);
            }
            ShipState::AtSystem { .. } => {
                let design = designs[ship.design_idx as usize].clone();
                relocate_toward(campaign, galaxy, civ_id, ship_id, site, &design, ship.fuel);
            }
            _ => {}
        }
        return;
    }
    let builder_queued = campaign
        .colonies_of(civ_id)
        .into_iter()
        .filter_map(|system| campaign.system(system))
        .filter_map(|state| state.colony.as_ref())
        .any(|colony| {
            colony
                .construction_queue
                .iter()
                .any(|p| designs[p.design_idx as usize].kind == ShipKind::GateBuilder)
        });
    if builder_queued {
        return;
    }
    // Start the project: the site must still be able to pay the
    // gate's material bill after the builder's own alloy cost,
    // and the treasury must cover both credit bills with the
    // reserve left standing.
    let Some(site_colony) = campaign.system(site).and_then(|s| s.colony.as_ref()) else {
        return;
    };
    let builder_design = &designs[builder_idx];
    if site_colony.construction_queue.is_empty()
        && site_colony.alloys_stock >= GATE_BUILD_ALLOYS + builder_design.alloys_cost()
        && site_colony.electronics_stock >= GATE_BUILD_ELECTRONICS
        && campaign.credits_for(civ_id)
            >= GATE_BUILD_CREDITS + builder_design.credits_cost() + GATE_TREASURY_RESERVE
    {
        let _ = campaign.build_ship_for(civ_id, site, builder_idx as u32);
    }
}

/// Terraforming (§3), one month for one civilization: when the
/// treasury and the empire's exotics pool can pay and no project
/// of ours is already running, start the megaproject at a mature
/// colony. The planner prefers real headroom — the lowest-
/// habitability candidate at or below 85 gains the most from the
/// +25 — and only when every candidate is already lush does it
/// polish the most developed one. (On the real star table that
/// fallback is the homeworld: the only development-7 colony an
/// empire has for its first centuries.)
fn terraform_step(campaign: &mut Campaign, civ_id: u32) {
    let busy = campaign
        .colonies_of(civ_id)
        .into_iter()
        .filter_map(|system| campaign.system(system))
        .filter_map(|state| state.colony.as_ref())
        .any(|colony| colony.terraform_days_remaining > 0);
    if busy {
        return;
    }
    if campaign.credits_for(civ_id) < TERRAFORM_CREDITS + TERRAFORM_TREASURY_RESERVE {
        return;
    }
    if campaign.exotics_stock_for(civ_id) + 1e-9 < TERRAFORM_EXOTICS {
        return;
    }
    let mut candidates: Vec<(f64, u8, u32)> = campaign
        .colonies_of(civ_id)
        .into_iter()
        .filter_map(|system| {
            let state = campaign.system(system)?;
            let colony = state.colony.as_ref()?;
            if colony.development < TERRAFORM_MIN_DEVELOPMENT {
                return None;
            }
            if colony.occupied_by.map(|o| o != civ_id).unwrap_or(false) {
                return None;
            }
            let profile = campaign.known_profile(civ_id, system)?;
            // No headroom, no project: a world already at the
            // habitability cap gains nothing from another thirty
            // years and 20,000 credits.
            if profile.habitability_percent >= 100.0 {
                return None;
            }
            Some((profile.habitability_percent, colony.development, system))
        })
        .collect();
    if candidates.is_empty() {
        return;
    }
    let site = if candidates.iter().any(|(hab, _, _)| *hab <= 85.0) {
        candidates.retain(|(hab, _, _)| *hab <= 85.0);
        candidates.sort_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)).then(a.2.cmp(&b.2)));
        candidates[0].2
    } else {
        candidates.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.total_cmp(&b.0)).then(a.2.cmp(&b.2)));
        candidates[0].2
    };
    let _ = campaign.start_terraform_for(civ_id, site);
}
