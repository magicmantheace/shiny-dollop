//! 1.0-blockers pass tests: §3's second specialization, the
//! empire-wide exotics draw for terraforming, the Gate Web
//! victory held end-to-end, and the AI's organic gate building
//! and terraforming. (Organic war and the seed-42 stall fixes
//! are evidenced by the long campaign in docs/TEST_PLAN.md; the
//! cluster war test lives in s5.rs.)

use mwcs_pipeline::table::{PlanetRecord, StarRecord};
use mwcs_sim::race::HomeworldRules;
use mwcs_sim::{
    Campaign, EventKind, Galaxy, GameSetup, Purpose, ShipKind, SimError, Specialization,
    VictoryRule, PLAYER_CIV, TERRAFORM_DAYS,
};

fn star(id: u32, name: &str, pos: [f32; 3], spectral: u8) -> StarRecord {
    StarRecord {
        id,
        pos_ly: pos,
        absmag: 4.8,
        bv: 0.65,
        teff: 5200.0,
        mass: 1.0,
        spectral,
        flags: 0,
        planets: vec![PlanetRecord {
            name: format!("{name} b"),
            period_days: 365.0,
            semimajor_au: 1.0,
            radius_earth: 1.0,
            mass_earth: 1.0,
            eq_temp: 273.0,
            disc_year: 2024,
            method: 2,
            flags: 0b1111,
        }],
        name: name.into(),
    }
}

/// The S3/S4/S5 cluster: Sol plus a G/K/M grid, every point
/// within ~70 ly of Sol.
fn cluster_galaxy() -> Galaxy {
    let mut records = vec![star(0, "Sol", [0.0, 0.0, 0.0], 4)];
    let mut id = 1u32;
    for &x in &[-55.0f32, -28.0, 0.0, 28.0, 55.0] {
        for &y in &[-36.0f32, 0.0, 36.0] {
            for &z in &[-22.0f32, 22.0] {
                if x == 0.0 && y == 0.0 {
                    continue;
                }
                let spectral = [4u8, 5, 6][(id % 3) as usize];
                records.push(star(id, &format!("Star{id}"), [x, y, z], spectral));
                id += 1;
            }
        }
    }
    Galaxy::from_star_records(records)
}

/// A closed galaxy: Sol plus nine stars on a 45 ly ring. Every
/// star seats a homeworld and there is nowhere to expand to, so
/// the colonized total is fixed at ten forever (the s5.rs
/// hegemony test's galaxy, reused for the Gate Web hold).
fn ring_galaxy() -> Galaxy {
    let mut records = vec![star(0, "Sol", [0.0, 0.0, 0.0], 4)];
    for i in 1..=9u32 {
        let angle = (i as f32) * std::f32::consts::TAU / 9.0;
        records.push(star(
            i,
            &format!("Ring{i}"),
            [45.0 * angle.cos(), 45.0 * angle.sin(), 0.0],
            [4u8, 5, 6][(i % 3) as usize],
        ));
    }
    Galaxy::from_star_records(records)
}

fn setup(ai_count: usize) -> GameSetup {
    GameSetup {
        ai_count,
        home_rules: HomeworldRules {
            region_radius_ly: 500.0,
            min_spacing_ly: 20.0,
            ..HomeworldRules::default()
        },
        ..GameSetup::default()
    }
}

fn design_idx_of(sim: &Campaign, kind: ShipKind) -> u32 {
    (0..sim.designs().len() as u32)
        .find(|&i| sim.design(i).map(|d| d.kind) == Some(kind))
        .expect("design exists")
}

/// Build a fresh ship of `kind` for `civ` at `system`, waiting
/// out the build (the s5.rs helper, same convention).
fn build_ship_for_civ(
    sim: &mut Campaign,
    galaxy: &Galaxy,
    civ: u32,
    system: u32,
    kind: ShipKind,
) -> u32 {
    let design_idx = design_idx_of(sim, kind);
    let build_days = sim.design(design_idx).unwrap().build_days();
    let ships_before: Vec<u32> = sim.ships_of(civ);
    for _ in 0..24 {
        if sim.build_ship_for(civ, system, design_idx).is_ok() {
            break;
        }
        sim.advance(galaxy, 180);
    }
    sim.advance(galaxy, build_days as u64 + 10);
    sim.ships_of(civ)
        .into_iter()
        .filter(|id| !ships_before.contains(id))
        .find(|id| {
            sim.design(sim.ship(*id).unwrap().design_idx).map(|d| d.kind) == Some(kind)
        })
        .expect("ship was built")
}

fn count_events_for(sim: &Campaign, kind: EventKind, civ: u32) -> usize {
    sim.events()
        .iter()
        .filter(|e| e.kind == kind && e.civ == Some(civ))
        .count()
}

fn colony_at(sim: &Campaign, system: u32) -> &mwcs_sim::state::Colony {
    sim.system(system)
        .and_then(|s| s.colony.as_ref())
        .expect("colony exists")
}

// ------------------------------------------------- second spec (§3)

#[test]
fn second_specialization_gates_duplicate_and_round_trip() {
    let galaxy = cluster_galaxy();
    let mut sim = Campaign::new_default(&galaxy, 0).expect("solo game");
    let home = sim.home_system();
    // Primary at development 3, as since S2.
    sim.assign_specialization(home, Specialization::Industrial)
        .expect("primary specialization");
    // The second pick is gated on development 7, with the gate
    // stated in the error.
    let err = sim
        .assign_specialization(home, Specialization::Research)
        .unwrap_err();
    assert!(
        matches!(err, SimError::DevelopmentTooLow { needed: 7, actual: 3 }),
        "{err}"
    );
    // Grow to development 7 (measured: ~5 years for a homeworld).
    let mut ready = false;
    for _ in 0..16 {
        sim.advance(&galaxy, 365);
        if colony_at(&sim, home).development >= 7 {
            ready = true;
            break;
        }
    }
    assert!(ready, "homeworld should reach development 7");
    // A duplicate of the primary is refused as its own error.
    let err = sim
        .assign_specialization(home, Specialization::Industrial)
        .unwrap_err();
    assert!(matches!(err, SimError::SpecializationDuplicate(s) if s == home), "{err}");
    // The second pick lands in its own slot and feeds its own
    // output line: research flows although the primary is
    // Industrial.
    sim.assign_specialization(home, Specialization::Research)
        .expect("second specialization");
    let colony = colony_at(&sim, home);
    assert_eq!(colony.specialization, Some(Specialization::Industrial));
    assert_eq!(colony.second_specialization, Some(Specialization::Research));
    assert!(
        sim.research_output_for(PLAYER_CIV) > 0.0,
        "research output should flow from the second slot"
    );
    // Both slots full: a third pick is the old refusal.
    let err = sim
        .assign_specialization(home, Specialization::Fortress)
        .unwrap_err();
    assert!(matches!(err, SimError::SpecializationAlreadySet(s) if s == home), "{err}");
    // Save format v5 carries the second slot through a round trip.
    let bytes = sim.save_bytes();
    let loaded = Campaign::load_bytes(&galaxy, &bytes).expect("load v5 save");
    let colony = colony_at(&loaded, home);
    assert_eq!(colony.specialization, Some(Specialization::Industrial));
    assert_eq!(colony.second_specialization, Some(Specialization::Research));
}

#[test]
fn second_specialization_effects_apply_in_settlement() {
    let galaxy = cluster_galaxy();
    let mut sim = Campaign::new_default(&galaxy, 0).expect("solo game");
    let home = sim.home_system();
    sim.assign_specialization(home, Specialization::Agricultural)
        .expect("primary specialization");
    let mut ready = false;
    for _ in 0..16 {
        sim.advance(&galaxy, 365);
        if colony_at(&sim, home).development >= 7 {
            ready = true;
            break;
        }
    }
    assert!(ready, "homeworld should reach development 7");
    // Normalize through one settlement, record the fortress-free
    // defence strength, then take Fortress as the second pick:
    // the next settlement must carry the +10 fortress term from
    // the second slot.
    sim.advance(&galaxy, 31);
    let before = colony_at(&sim, home).defence_strength;
    sim.assign_specialization(home, Specialization::Fortress)
        .expect("second specialization");
    sim.advance(&galaxy, 31);
    let after = colony_at(&sim, home).defence_strength;
    assert!(
        (after - before - 10.0).abs() < 0.01,
        "fortress in the second slot should add 10 defence: {before} -> {after}"
    );
}

// ------------------------------------------- terraform exotics pool

#[test]
fn terraform_draws_exotics_from_the_empire_pool() {
    let galaxy = cluster_galaxy();
    let mut sim = Campaign::new_default(&galaxy, 0).expect("solo game");
    let home = sim.home_system();
    // The premise of the blocker: a homeworld's own exotics
    // trait is 0.0, so its own stock can never pay the price.
    assert_eq!(colony_at(&sim, home).exotics_stock, 0.0);

    // Found a colony on the nearest exotics system (the measured
    // cluster target is ~51 ly out, habitability 98, trait 0.25),
    // driving ships by hand as the s5 long-game test does.
    let scout = build_ship_for_civ(&mut sim, &galaxy, PLAYER_CIV, home, ShipKind::Surveyor);
    let mut candidates: Vec<u32> = (1..galaxy.len() as u32).collect();
    candidates.sort_by_key(|&s| galaxy.distance_ly(0, s).map(|d| d as i64));
    let mut frontier: Option<u32> = None;
    for target in candidates {
        if sim.dispatch_ship(&galaxy, scout, target, Purpose::Survey).is_err() {
            continue;
        }
        for _ in 0..40 {
            sim.advance(&galaxy, 10);
            if sim.surveyed_by(PLAYER_CIV, target) {
                break;
            }
        }
        if let Some(profile) = sim.known_profile(PLAYER_CIV, target) {
            if profile.exotics_trait > 0.0 {
                frontier = Some(target);
                break;
            }
        }
    }
    let frontier = frontier.expect("an exotics system within survey reach");
    if sim.system(frontier).and_then(|s| s.claimed_by).is_none() {
        sim.claim_system(frontier).expect("claim the frontier");
    }
    let colony_ship = build_ship_for_civ(&mut sim, &galaxy, PLAYER_CIV, home, ShipKind::Colony);
    sim.dispatch_ship(&galaxy, colony_ship, frontier, Purpose::Colonize)
        .expect("dispatch colony ship");
    for _ in 0..200 {
        sim.advance(&galaxy, 10);
        if sim.system(frontier).and_then(|s| s.colony.as_ref()).is_some() {
            break;
        }
    }
    assert!(
        sim.system(frontier).and_then(|s| s.colony.as_ref()).is_some(),
        "frontier colony founded"
    );

    // Wait for the conditions to coincide: the homeworld at
    // development 7, the empire pool (frontier production only —
    // exotics accrue from founding since the 1.0 pass) holding
    // the 15 the megaproject costs, and the treasury holding
    // its 20,000.
    let mut ready = false;
    for _ in 0..60 {
        sim.advance(&galaxy, 365);
        if colony_at(&sim, home).development >= 7
            && sim.exotics_stock_for(PLAYER_CIV) >= 15.0
            && sim.credits() >= 20_000.0
        {
            ready = true;
            break;
        }
    }
    assert!(ready, "homeworld dev 7 with a 15-exotics empire pool");
    assert_eq!(
        colony_at(&sim, home).exotics_stock,
        0.0,
        "the host colony itself still holds no exotics — the pool is the payer"
    );
    let frontier_before = colony_at(&sim, frontier).exotics_stock;
    assert!(frontier_before >= 15.0);

    sim.start_terraform(home).expect("terraform the homeworld on the pool");
    assert_eq!(colony_at(&sim, home).terraform_days_remaining, TERRAFORM_DAYS);
    let frontier_after = colony_at(&sim, frontier).exotics_stock;
    assert!(
        (frontier_before - frontier_after - 15.0).abs() < 0.5,
        "the frontier stock paid the 15: {frontier_before} -> {frontier_after}"
    );

    // The project completes against the homeworld's baseline:
    // 95 + 25, capped at 100, baseline unmoved.
    sim.advance(&galaxy, TERRAFORM_DAYS as u64 + 40);
    assert_eq!(count_events_for(&sim, EventKind::TerraformCompleted, PLAYER_CIV), 1);
    let profile = sim.system(home).and_then(|s| s.profile.as_ref()).unwrap();
    let planet = &profile.planets[0];
    assert_eq!(planet.habitability_percent, 100.0);
    assert_eq!(planet.natural_habitability_percent, 95.0);
}

// ------------------------------------------------ Gate Web victory

#[test]
fn gate_web_victory_reached_and_held_end_to_end() {
    let galaxy = ring_galaxy();
    let mut game_setup = setup(9);
    game_setup.victory = VictoryRule::GateWeb;
    let (mut sim, _) = Campaign::new_game(&galaxy, 0, &game_setup).expect("gate web game");
    let home = sim.home_system();
    assert_eq!(sim.total_colonized_count(), 10);

    // Grow Sol to gate readiness (the s5 gate test's loop).
    let mut ready = false;
    for _ in 0..40 {
        sim.advance(&galaxy, 90);
        let colony = colony_at(&sim, home);
        if colony.development >= 3 && colony.specialization.is_none() {
            let _ = sim.assign_specialization(home, Specialization::Industrial);
        }
        let colony = colony_at(&sim, home);
        if colony.development >= 6
            && colony.alloys_stock >= 300.0
            && colony.electronics_stock >= 40.0
        {
            ready = true;
            break;
        }
    }
    assert!(ready, "homeworld should reach gate readiness within a decade");
    let _builder = build_ship_for_civ(&mut sim, &galaxy, PLAYER_CIV, home, ShipKind::GateBuilder);
    let gate = sim.build_gate(home).expect("build gate");
    sim.advance(&galaxy, 1460 + 5);
    assert_eq!(sim.gate(gate).unwrap().build_days_remaining, 0);
    let completed_day = sim.day();

    // One gate on a 45 ly ring: every colonized system is within
    // 150 ly of it, so the web connects the whole galaxy.
    assert!(
        sim.gate_web_share(&galaxy, PLAYER_CIV) >= 0.6,
        "share {} should clear the 60% threshold",
        sim.gate_web_share(&galaxy, PLAYER_CIV)
    );
    // But the victory is a HOLD: nothing is recorded yet, and
    // nothing may be recorded before the 3,650 days run.
    assert_eq!(sim.victory_winner(), None);
    let mut held_to = completed_day;
    while held_to < completed_day + 3_600 {
        sim.advance(&galaxy, 30);
        held_to = sim.day();
        assert_eq!(
            sim.victory_winner(),
            None,
            "no victory before the hold completes (day {})",
            sim.day()
        );
    }
    // Within two monthly evaluations of the hold completing, the
    // victory lands — and it is the gate holder's.
    let mut winner_day = None;
    for _ in 0..6 {
        sim.advance(&galaxy, 30);
        if let Some((winner, day)) = sim.victory_winner() {
            assert_eq!(winner, PLAYER_CIV);
            winner_day = Some(day);
            break;
        }
    }
    let winner_day = winner_day.expect("gate web victory recorded after the hold");
    assert!(
        winner_day >= completed_day + 3_650 && winner_day <= completed_day + 3_650 + 62,
        "victory day {winner_day} vs gate completion {completed_day}"
    );
    assert_eq!(count_events_for(&sim, EventKind::VictoryAchieved, PLAYER_CIV), 1);
}

// ------------------------------------------------------ AI organic

#[test]
fn ai_civilization_builds_and_pairs_its_own_gates() {
    let galaxy = cluster_galaxy();
    let (mut sim, report) = Campaign::new_game(&galaxy, 0, &setup(1)).expect("game");
    let merchant = report.ai[0].civ_id;
    // The merchant's homeworld gate comes within its first
    // decades; the second gate waits on a frontier colony
    // reaching development 6 (~five centuries, the measured
    // frontier climb), and the pair links the month both stand.
    let mut paired = false;
    for _ in 0..700 {
        sim.advance(&galaxy, 365);
        let mine: Vec<_> = sim
            .gates()
            .iter()
            .filter(|g| sim.gate_controller(g) == Some(merchant))
            .collect();
        if mine.len() >= 2 && mine.iter().any(|g| g.partner.is_some()) {
            paired = true;
            break;
        }
    }
    assert!(
        paired,
        "the AI should build two gates and pair them; it holds {} gate(s) on day {}",
        sim.gates()
            .iter()
            .filter(|g| sim.gate_controller(g) == Some(merchant))
            .count(),
        sim.day()
    );
    assert!(count_events_for(&sim, EventKind::GateConstructionStarted, merchant) >= 2);
    assert!(count_events_for(&sim, EventKind::GatePaired, merchant) >= 1);
}

#[test]
fn ai_civilization_terraforms_organically() {
    let galaxy = cluster_galaxy();
    let (mut sim, report) = Campaign::new_game(&galaxy, 0, &setup(1)).expect("game");
    let merchant = report.ai[0].civ_id;
    // The merchant's homeworld is its only development-7 colony
    // for centuries; the empire pool fills from its exotics
    // colonies (production from founding since the 1.0 pass), and
    // the project itself runs thirty years.
    let mut completed = false;
    for _ in 0..250 {
        sim.advance(&galaxy, 365);
        if count_events_for(&sim, EventKind::TerraformCompleted, merchant) >= 1 {
            completed = true;
            break;
        }
    }
    assert!(
        completed,
        "the AI should complete a terraforming project; started: {}, day {}",
        count_events_for(&sim, EventKind::TerraformStarted, merchant),
        sim.day()
    );
    assert!(count_events_for(&sim, EventKind::TerraformStarted, merchant) >= 1);
}
